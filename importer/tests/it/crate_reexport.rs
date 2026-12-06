//! A crate re-exported wholesale (`pub use inner_api;`) is an
//! alias export. Its items are extracted only when selected, needed by a
//! selected signature, or named through the alias by Rawr, are named
//! through the alias only then, and are one definition either way.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::config::{Dependency, Environment};
use rawr_import::cargo::{Builder, Limits, Request};
use rawr_import::extract::Policy;
use rawr_import::process::Native;
use rawr_import_vocabulary::api::identity::Namespace;
use rawr_import_vocabulary::api::{ledger, model};

type Graph = rawr_import_model::api::Graph;

static TEST_ID: AtomicU64 = AtomicU64::new(1);

struct Project {
    root: PathBuf,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Project {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rawr-crate-reexport-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("the unique re-export project can be created");
        let root = fs::canonicalize(root).expect("the re-export project has a canonical root");
        Self { root }
    }
}

#[test]
fn a_wholesale_reexport_is_an_alias_export_that_is_not_walked() {
    let mut lane = crate::shared::lane();
    let project = Project::new();
    let graph = extract(&mut lane, &project, &[("outer", "outer-api")]);

    let alias = imported(&graph, "outer", &["inner_api"]).expect("the re-export is exported");
    assert!(matches!(
        definition(&graph, alias.target()).kind(),
        model::Kind::Module
    ));
    assert!(
        graph.exports().all(|outcome| {
            let path = key(outcome).path().collect::<Vec<_>>();
            !path.starts_with(&["inner_api", "nested"])
        }),
        "an unnamed module of the re-exported crate is not walked for extraction"
    );
    assert!(
        graph
            .definitions()
            .all(|definition| definition.display_path().last() != Some("Deeper")),
        "unnamed items of the re-exported crate are not extracted"
    );
    let deep = imported(&graph, "outer", &["inner_api", "Deep"])
        .expect("a type the selected signatures use is nameable through the alias");
    assert_eq!(
        definition(&graph, deep.target())
            .display_path()
            .collect::<Vec<_>>(),
        ["inner_api", "Deep"]
    );
    let leaf = imported(&graph, "outer", &["hop_api", "Leaf"])
        .expect("a re-export hop through a crate with no extracted items is named");
    assert_eq!(leaf.reexports().count(), 2);
}

#[test]
fn a_reexported_crate_selected_as_its_own_root_gives_one_definition() {
    let mut lane = crate::shared::lane();
    let project = Project::new();
    let graph = extract(
        &mut lane,
        &project,
        &[("outer", "outer-api"), ("inner", "inner-api")],
    );

    let direct = imported(&graph, "inner", &["Deep"]).expect("the selected crate is walked");
    let alias = imported(&graph, "outer", &["inner_api"]).expect("the re-export is exported");
    let inner_root = definition(&graph, alias.target());
    assert_eq!(inner_root.id().unit(), direct.target().unit());
    let deep = graph
        .definitions()
        .filter(|definition| {
            definition.display_path().last() == Some("Deep")
                && definition.id().namespace() == Namespace::Type
        })
        .collect::<Vec<_>>();
    assert_eq!(deep.len(), 1, "one definition for `Deep`");
    assert_eq!(deep[0].id(), direct.target());
    assert_eq!(
        deep[0].display_path().collect::<Vec<_>>(),
        ["Deep"],
        "the merged definition keeps its own crate's spelling"
    );
    assert!(imported(&graph, "inner", &["nested", "Deeper"]).is_some());
    let through_alias = imported(&graph, "outer", &["inner_api", "Deep"])
        .expect("the alias names the extracted definition");
    assert_eq!(through_alias.target(), direct.target());
}

#[test]
fn a_path_named_through_the_alias_selects_that_item() {
    let mut lane = crate::shared::lane();
    let demand: &[&[&str]] = &[&["outer", "inner_api", "nested", "deeper"]];
    let project = Project::new();
    let graph = extract_demanding(&mut lane, &project, &[("outer", "outer-api")], demand);
    let deeper = imported(&graph, "outer", &["inner_api", "nested", "deeper"])
        .expect("the demanded function is extracted and named through the alias");
    let function = definition(&graph, deeper.target());
    assert!(matches!(function.kind(), model::Kind::Function { .. }));
    assert_eq!(function.id().unit().crate_name(), "inner_api");
    assert!(
        imported(&graph, "outer", &["inner_api", "nested"]).is_some(),
        "the module on the demanded path is named"
    );
    assert!(
        imported(&graph, "outer", &["inner_api", "nested", "Deeper"]).is_some(),
        "the type its signature needs is named through the alias too"
    );

    // A request that demands anything extracts each crate from its own
    // demand, so the selected crate's own path is named too.
    let project = Project::new();
    let graph = extract_demanding(
        &mut lane,
        &project,
        &[("outer", "outer-api"), ("inner", "inner-api")],
        &[demand[0], &["inner", "nested", "deeper"]],
    );
    let through_alias = imported(&graph, "outer", &["inner_api", "nested", "deeper"])
        .expect("the demanded function is named through the alias");
    let direct = imported(&graph, "inner", &["nested", "deeper"])
        .expect("the selected crate names its own function");
    assert_eq!(through_alias.target(), direct.target());
    assert_eq!(
        graph
            .definitions()
            .filter(|definition| definition.display_path().last() == Some("deeper"))
            .count(),
        1,
        "one definition for `deeper`"
    );
}

/// A function whose output only another selected crate exports resolves
/// that type through the declaring crate's facade, as rustc resolves a path
/// into a dependency (D702), and the other facade still declares it.
#[test]
fn an_item_naming_another_facades_type_resolves_through_that_facade() {
    let mut lane = crate::shared::lane();
    let project = Project::new();
    let limits = Limits::standard();
    let graph = extract(
        &mut lane,
        &project,
        &[("split", "split-api"), ("leaf", "leaf-api")],
    );
    let contract = graph
        .classify(&rawr_import_model::classify::Policy::standard(), &limits)
        .expect("the split fixture classifies");
    let plan = rawr_import_model::surface::facade::Plan::encode(&contract)
        .and_then(|bytes| rawr_import_model::surface::facade::Plan::decode(&bytes))
        .expect("the split facade plan round-trips");
    let facade = |root: &str| {
        plan.facades()
            .find(|facade| facade.root() == root)
            .unwrap_or_else(|| panic!("`{root}` has a facade"))
    };
    let split = facade("split");
    let items = split.items().map(|item| item.path()).collect::<Vec<_>>();
    assert!(items.contains(&"own"), "{items:?}");
    assert!(items.contains(&"leaf"), "{items:?}");
    assert!(
        facade("leaf").types().any(|ty| ty.path() == "Leaf"),
        "the other crate still declares its own type"
    );
}

fn extract(
    lane: &mut rawr_import::cargo::Lane,
    project: &Project,
    dependencies: &[(&str, &str)],
) -> Graph {
    extract_demanding(lane, project, dependencies, &[])
}

fn extract_demanding(
    lane: &mut rawr_import::cargo::Lane,
    project: &Project,
    dependencies: &[(&str, &str)],
    demand: &[&[&str]],
) -> Graph {
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let mut request = request(project, &limits, dependencies);
    for path in demand {
        request = request.demand(
            path.iter().copied(),
            rawr_import_model::crate_demand::Level::Selected,
        );
    }
    let resolution = request
        .build()
        .expect("the re-export request seals")
        .resolve(lane, &native, &limits)
        .expect("the re-export fixture extraction seals");
    rawr_import::extract::from_resolution(resolution, lane, &native, &limits)
        .expect("the fixture compiler evidence canonicalizes")
        .into_value()
}

fn key(outcome: &ledger::Path) -> &rawr_import_vocabulary::api::identity::Export {
    match outcome {
        ledger::Path::Imported(export) => export.key(),
        ledger::Path::Excluded { key, .. } | ledger::Path::Rejected { key, .. } => key,
    }
}

fn imported<'a>(graph: &'a Graph, root: &str, path: &[&str]) -> Option<&'a ledger::Export> {
    graph.exports().find_map(|outcome| match outcome {
        ledger::Path::Imported(export)
            if export.key().root_alias() == root
                && export.key().path().eq(path.iter().copied()) =>
        {
            Some(export)
        }
        _ => None,
    })
}

fn definition<'a>(
    graph: &'a Graph,
    id: &rawr_import_vocabulary::api::identity::Definition,
) -> &'a model::Definition {
    graph
        .definitions()
        .find(|definition| definition.id() == id)
        .expect("an exported target has its definition")
}

fn request(project: &Project, limits: &Limits, dependencies: &[(&str, &str)]) -> Builder {
    rawr_location::env::isolate_for_tests();
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the test environment is sealable");
    let mut builder = Request::builder(
        &project.root,
        &project.root.join("target/rawr/cache"),
        limits,
    )
    .expect("the limits-bound request builder seals")
    .environment(environment)
    .policy(Policy::manifest().seal());
    for (alias, package) in dependencies {
        builder = builder.dependency(
            Dependency::path(alias, &fixture(package))
                .and_then(|dependency| dependency.package(package))
                .expect("the fixture selection is exact"),
        );
    }
    builder
}

fn fixture(name: &str) -> PathBuf {
    fs::canonicalize(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .expect("the immutable re-export fixture exists")
}
