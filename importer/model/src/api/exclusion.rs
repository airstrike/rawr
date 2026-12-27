//! A configuration's policy exclusions, each resolved to the bindings its
//! path reaches (D1208.2). The overlay belongs to the configuration that
//! wrote the policy: no stored record holds it.

use std::collections::HashMap;

use rawr_import_vocabulary::api::{ledger, model};

/// Why a policy excludes a path, and where the policy says so.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Exclusion {
    reason: Box<str>,
    span: model::Span,
}

/// An exclusion whose path no binding answers: D142's structured outcome,
/// kept beside the overlay where an exact path would otherwise drop it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unresolved {
    root_alias: Box<str>,
    path: Box<[Box<str>]>,
    exclusion: Exclusion,
}

/// Each binding a configuration's exclusions reach, by its position among
/// the graph's bindings, and each exclusion that reaches none.
#[derive(Debug, Default)]
pub struct Exclusions {
    excluded: Box<[(u32, Exclusion)]>,
    unresolved: Box<[Unresolved]>,
}

/// One policy exclusion: a path below a root alias.
pub struct Request<'a> {
    pub root_alias: &'a str,
    pub path: &'a [Box<str>],
    pub exclusion: Exclusion,
}

impl Exclusion {
    #[must_use]
    pub const fn new(reason: Box<str>, span: model::Span) -> Self {
        Self { reason, span }
    }

    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The policy declaration's position.
    #[must_use]
    pub const fn span(&self) -> &model::Span {
        &self.span
    }
}

impl Unresolved {
    #[must_use]
    pub fn root_alias(&self) -> &str {
        &self.root_alias
    }

    pub fn path(&self) -> impl ExactSizeIterator<Item = &str> {
        self.path.iter().map(AsRef::as_ref)
    }

    #[must_use]
    pub const fn exclusion(&self) -> &Exclusion {
        &self.exclusion
    }
}

impl Exclusions {
    /// Resolve each of `requests` through `roots` and `bindings`, as rustc
    /// resolves a path: from a root of its alias, through each module a
    /// binding opens, to the bindings its last segment names in every
    /// namespace. A passage names nothing and an anonymous import binds no
    /// name, so neither is excluded.
    #[must_use]
    pub fn resolve<'a>(
        roots: &[ledger::Root],
        bindings: &[ledger::Binding],
        requests: impl IntoIterator<Item = Request<'a>>,
    ) -> Self {
        let mut children = HashMap::<(&str, &str), Vec<usize>>::new();
        for (index, binding) in bindings.iter().enumerate() {
            children
                .entry((binding.module().def_path_hash(), binding.name()))
                .or_default()
                .push(index);
        }
        let mut excluded = Vec::new();
        let mut unresolved = Vec::new();
        for request in requests {
            let starts = roots
                .iter()
                .filter(|root| root.root_alias() == request.root_alias)
                .filter_map(|root| {
                    let below = root.path().len();
                    let rest = request.path.get(below..)?;
                    root.path()
                        .eq(request.path[..below].iter().map(AsRef::as_ref))
                        .then(|| (root.module().def_path_hash(), rest))
                });
            let mut reached = Vec::<usize>::new();
            for (module, rest) in starts {
                let Some((last, through)) = rest.split_last() else {
                    continue;
                };
                let mut modules: Vec<&str> = vec![module];
                for segment in through {
                    modules = modules
                        .iter()
                        .flat_map(|module| {
                            children.get(&(*module, &**segment)).into_iter().flatten()
                        })
                        .filter_map(|index| bindings[*index].opens())
                        .map(|opened| opened.def_path_hash())
                        .collect();
                }
                for module in modules {
                    reached.extend(
                        children
                            .get(&(module, &**last))
                            .into_iter()
                            .flatten()
                            .filter(|index| {
                                !bindings[**index].passage() && !bindings[**index].anonymous()
                            }),
                    );
                }
            }
            if reached.is_empty() {
                unresolved.push(Unresolved {
                    root_alias: request.root_alias.into(),
                    path: request.path.into(),
                    exclusion: request.exclusion,
                });
                continue;
            }
            for index in reached {
                let Ok(index) = u32::try_from(index) else {
                    continue;
                };
                excluded.push((index, request.exclusion.clone()));
            }
        }
        // Of two exclusions of one binding, the first policy entry is it.
        excluded.sort_by_key(|(index, _)| *index);
        excluded.dedup_by_key(|(index, _)| *index);
        Self {
            excluded: excluded.into_boxed_slice(),
            unresolved: unresolved.into_boxed_slice(),
        }
    }

    /// The overlay of a fixture, which names each excluded binding by its
    /// position.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn of(mut excluded: Vec<(u32, Exclusion)>) -> Self {
        excluded.sort_by_key(|(index, _)| *index);
        Self {
            excluded: excluded.into_boxed_slice(),
            unresolved: Box::default(),
        }
    }

    /// The exclusion of the binding at `binding` among the graph's.
    #[must_use]
    pub fn get(&self, binding: usize) -> Option<&Exclusion> {
        let binding = u32::try_from(binding).ok()?;
        self.excluded
            .binary_search_by_key(&binding, |(index, _)| *index)
            .ok()
            .map(|found| &self.excluded[found].1)
    }

    /// Each exclusion whose path no binding answers.
    #[must_use]
    pub fn unresolved(&self) -> &[Unresolved] {
        &self.unresolved
    }
}

#[cfg(test)]
mod tests {
    use rawr_import_vocabulary::api::{identity, ledger, model};

    use super::{Exclusion, Exclusions, Request};

    fn module(hash: &str) -> identity::Definition {
        super::super::fixture::definition(hash.to_owned())
    }

    fn span() -> model::Span {
        model::Span::new("fixture/src/lib.rs".into(), 0, 1, 1, 0, 1, 1)
    }

    fn binding(
        parent: &str,
        name: &str,
        namespace: identity::Namespace,
        opens: Option<&str>,
    ) -> ledger::Binding {
        let target = opens.map_or_else(|| module(&format!("{parent}::{name}")), module);
        ledger::Binding::new(
            module(parent),
            name.into(),
            namespace,
            ledger::Bound::Definition(target),
            ledger::Edge {
                opens: opens.map(module),
                ..ledger::Edge::default()
            },
            span(),
        )
    }

    /// An exclusion reaches the bindings its last segment names in every
    /// namespace, through the module a binding opens; one no binding
    /// answers is kept unresolved.
    #[test]
    fn an_exclusion_resolves_to_each_binding_its_path_names() {
        let mut bindings = vec![
            binding("root", "widget", identity::Namespace::Type, Some("w")),
            binding("w", "Text", identity::Namespace::Type, None),
            binding("w", "Text", identity::Namespace::Value, None),
            binding("w", "Other", identity::Namespace::Type, None),
        ];
        bindings.sort_unstable();
        let roots = [ledger::Root::new(
            "dep".into(),
            0,
            Box::default(),
            module("root"),
        )];
        let path = [Box::<str>::from("widget"), Box::from("Text")];
        let missing = [Box::<str>::from("widget"), Box::from("Gone")];
        let request = |path| Request {
            root_alias: "dep",
            path,
            exclusion: Exclusion::new("policy".into(), span()),
        };
        let overlay = Exclusions::resolve(
            &roots,
            &bindings,
            [request(&path[..]), request(&missing[..])],
        );
        let excluded = (0..bindings.len())
            .filter(|index| overlay.get(*index).is_some())
            .map(|index| (bindings[index].name(), bindings[index].namespace()))
            .collect::<Vec<_>>();
        assert_eq!(
            excluded,
            [
                ("Text", identity::Namespace::Type),
                ("Text", identity::Namespace::Value)
            ]
        );
        assert_eq!(overlay.unresolved().len(), 1);
        assert!(overlay.unresolved()[0].path().eq(["widget", "Gone"]));
    }
}
