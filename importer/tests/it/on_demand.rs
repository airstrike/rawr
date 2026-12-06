//! A dependency Rawr names is extracted from the paths it
//! names, each with its closure (signatures, public fields, inherent and
//! trait impl tables), instead of from every public path.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::config::{Dependency, Environment};
use rawr_import::cargo::{Limits, Request};
use rawr_import::extract::Policy;
use rawr_import::process::Native;
use rawr_import_vocabulary::api::identity::Definition as Id;
use rawr_import_vocabulary::api::ledger::Lookup;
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
            "rawr-on-demand-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("the unique on-demand project can be created");
        let root = fs::canonicalize(root).expect("the on-demand project has a canonical root");
        Self { root }
    }
}

#[test]
fn a_named_type_extracts_only_its_closure() {
    let graph = button();

    let button = imported(graph, &["widget", "Button"]).expect("the named type is exported");
    let button = definition(graph, button.target());
    assert!(
        inherent_member(graph, button.id(), "new").is_some(),
        "the named type brings its inherent impl table"
    );
    assert!(
        implementations_of(graph, button.id()).any(|implementation| trait_named(
            graph,
            implementation,
            "Clone"
        )),
        "the named type brings its trait impl table"
    );
    assert!(
        named(graph, "Element"),
        "a `From` impl in the type's table brings its target's shape"
    );
    for unnamed in ["Slider", "Unnamed", "slider", "button"] {
        assert!(
            !named(graph, unnamed),
            "`{unnamed}` is not named, so it is not extracted"
        );
    }
    assert!(
        imported(graph, &["widget", "Unnamed"]).is_none(),
        "an unextracted item has no export"
    );
}

#[test]
fn a_new_demanded_item_is_extracted_and_demand_order_is_irrelevant() {
    let project = Project::new();
    let first = extract(&project, &[&["app", "widget", "Button"]]);
    assert!(imported(&first, &["widget", "slider"]).is_none());

    // A second prepare naming a new item through a glob re-export, plus a
    // typo, which extracts nothing and stays a missing item.
    let demand: &[&[&str]] = &[
        &["app", "widget", "Button"],
        &["app", "widget", "slider"],
        &["app", "widget", "Missing"],
    ];
    let forward = extract(&project, demand);
    assert!(
        forward.exports().any(|outcome| match outcome {
            ledger::Path::Imported(export) =>
                export.key().path().eq(["widget", "slider"])
                    && matches!(
                        definition(&forward, export.target()).kind(),
                        model::Kind::Function { .. }
                    ),
            _ => false,
        }),
        "the newly named function is extracted through the glob re-export"
    );
    assert!(
        imported(&forward, &["widget", "slider", "Slider"]).is_some()
            && imported(&forward, &["widget", "Slider"]).is_some(),
        "the type its signature returns is named through each public spelling"
    );
    assert!(imported(&forward, &["widget", "Missing"]).is_none());
    assert!(imported(&forward, &["widget", "Button"]).is_some());

    let reversed = demand.iter().rev().copied().collect::<Vec<_>>();
    let backward = extract(&project, &reversed);
    assert_eq!(
        forward.canonical_bytes(),
        backward.canonical_bytes(),
        "the extracted API is a function of the demand set, not its order"
    );
    let again = extract(&project, demand);
    assert_eq!(forward.canonical_bytes(), again.canonical_bytes());
}

#[test]
fn a_demanded_type_keeps_its_cross_crate_from_impls() {
    let project = Project::new();
    let graph = extract(&project, &[&["app", "Element"]]);

    let element = imported(&graph, &["Element"]).expect("the named type is exported");
    let element = definition(&graph, element.target()).id();
    let deep = graph
        .definitions()
        .find(|definition| {
            definition.display_path().last() == Some("Deep")
                && definition.id().unit().crate_name() == "inner_api"
        })
        .expect("the source type of the cross-crate `From` impl is extracted");
    let conversions = implementations_of(&graph, element)
        .filter(|implementation| trait_named(&graph, implementation, "From"))
        .collect::<Vec<_>>();
    assert_eq!(
        conversions.len(),
        2,
        "both `From` impls on the demanded type are present"
    );
    assert!(
        conversions
            .iter()
            .any(|implementation| match implementation.trait_ref() {
                model::Trait::Trait { arguments, .. } => arguments.iter().any(|argument| matches!(
                    argument,
                    model::Argument::Type(model::Type::Definition { id, .. }) if id == deep.id()
                )),
                model::Trait::Inherent => false,
            }),
        "`From<inner_api::Deep> for Element` is present"
    );
    assert!(
        imported(&graph, &["inner_api", "Deep"]).is_some(),
        "the foreign type is named through the wholesale re-export"
    );
}

/// A member a blanket implementation defines itself (`to_string` in std's
/// `impl<T: Display> ToString for T`) applies to the demanded type through
/// the trait's declaration, which every such application shares.
#[test]
fn a_blanket_implementation_member_applies_through_its_trait() {
    let project = Project::new();
    let graph = extract(&project, &[&["app", "Label", "to_string"]]);
    let label = imported(&graph, &["Label"]).expect("the named type is exported");
    let label = definition(&graph, label.target()).id();
    let to_string = implementations_of(&graph, label)
        .filter(|implementation| trait_named(&graph, implementation, "ToString"))
        .flat_map(model::Implementation::associated)
        .map(|id| definition(&graph, id))
        .find(|definition| definition.display_path().last() == Some("to_string"))
        .expect("the blanket ToString applies to Label with its to_string");
    assert!(
        matches!(to_string.owner(), model::Owner::Definition(_)),
        "the applied member is the trait's declaration"
    );
}

/// A demanded dependency publishes its complete name index (every
/// public path, extracted or not), and a glob demand selects every public
/// child of its module.
#[test]
fn the_name_index_covers_every_public_path_and_a_glob_selects_children() {
    let graph = button();
    let index = graph
        .name_index()
        .find(|index| index.root_alias() == "app")
        .expect("the demanded dependency has a name index");
    for present in [
        &["widget", "Unnamed"][..],
        &["widget", "Slider"],
        &["widget", "slider", "Slider"],
    ] {
        assert_eq!(index.lookup(present), Lookup::Present, "{present:?}");
    }
    assert_eq!(index.lookup(&["inner_api", "Deep"]), Lookup::ThroughCrate);
    assert_eq!(
        index.lookup(&["widget", "buton"]),
        Lookup::Missing {
            parent: "app::widget".into(),
            missing: "buton".into(),
            suggestion: Some("button".into()),
        }
    );

    let glob = extract(&Project::new(), &[&["app", "widget", "*"]]);
    for child in ["Button", "Unnamed", "button", "slider", "Slider"] {
        assert!(imported(&glob, &["widget", child]).is_some(), "{child}");
    }
}

/// A request that demands anything extracts each selected crate from its
/// own demand alone. With `app::Element` demanded, `leaf`, selected and never
/// named, gives no definition, where a request that demands nothing
/// extracts it whole. `inner`, selected and never named either, gives
/// `Deep` alone, which `Element`'s `From<inner_api::Deep>` reaches, and none
/// of the items no signature reaches.
#[test]
fn a_selected_crate_nothing_names_is_not_extracted() {
    let selected: &[(&str, &str)] = &[
        ("app", "demand-api"),
        ("inner", "inner-api"),
        ("leaf", "leaf-api"),
    ];
    let whole = extract_selecting(&Project::new(), selected, &[]);
    assert_eq!(
        extracted_crates(&whole),
        ["demand_api", "inner_api", "leaf_api"],
        "a request that demands nothing extracts every selected crate"
    );

    let graph = extract_selecting(&Project::new(), selected, &[&["app", "Element"]]);
    assert_eq!(
        extracted_crates(&graph),
        ["demand_api", "inner_api"],
        "the crate nothing names or reaches gives no definition"
    );
    assert!(
        graph.definitions().any(|definition| {
            definition.display_path().last() == Some("Deep")
                && definition.id().unit().crate_name() == "inner_api"
        }),
        "the type only a demanded impl's signature reaches is extracted"
    );
    for unreached in ["Leaf", "Deeper", "deeper"] {
        assert!(
            !named(&graph, unreached),
            "`{unreached}` is reached by no demanded signature"
        );
    }
}

/// The fixture crates that gave any definition, by crate name.
fn extracted_crates(graph: &Graph) -> Vec<&str> {
    let mut crates = graph
        .definitions()
        .map(|definition| definition.id().unit().crate_name())
        .filter(|name| name.ends_with("_api"))
        .collect::<Vec<_>>();
    crates.sort_unstable();
    crates.dedup();
    crates
}

fn named(graph: &Graph, name: &str) -> bool {
    graph
        .definitions()
        .any(|definition| definition.display_path().last() == Some(name))
}

fn implementations_of<'a>(
    graph: &'a Graph,
    id: &'a Id,
) -> impl Iterator<Item = &'a model::Implementation> {
    graph.implementations().filter(move |implementation| {
        matches!(implementation.self_type(), model::Type::Definition { id: target, .. } if target == id)
    })
}

fn inherent_member<'a>(
    graph: &'a Graph,
    owner: &'a Id,
    name: &str,
) -> Option<&'a model::Definition> {
    implementations_of(graph, owner)
        .filter(|implementation| matches!(implementation.trait_ref(), model::Trait::Inherent))
        .flat_map(model::Implementation::associated)
        .map(|id| definition(graph, id))
        .find(|definition| definition.display_path().last() == Some(name))
}

fn trait_named(graph: &Graph, implementation: &model::Implementation, name: &str) -> bool {
    match implementation.trait_ref() {
        model::Trait::Trait { id, .. } => graph.definitions().any(|definition| {
            definition.id() == id && definition.display_path().last() == Some(name)
        }),
        model::Trait::Inherent => false,
    }
}

fn imported<'a>(graph: &'a Graph, path: &[&str]) -> Option<&'a ledger::Export> {
    graph.exports().find_map(|outcome| match outcome {
        ledger::Path::Imported(export)
            if export.key().root_alias() == "app"
                && export.key().path().eq(path.iter().copied()) =>
        {
            Some(export)
        }
        _ => None,
    })
}

fn definition<'a>(graph: &'a Graph, id: &Id) -> &'a model::Definition {
    graph
        .definitions()
        .find(|definition| definition.id() == id)
        .expect("an exported target has its definition")
}

/// The fixture with only `widget::Button` demanded, extracted once per
/// test thread.
fn button() -> &'static Graph {
    // It holds read sets, whose validators stay on the thread that made
    // them, so each test thread makes its own, once.
    thread_local! {
        static GRAPH: &'static Graph = {
            let value = extract(&Project::new(), &[&["app", "widget", "Button"]]);
            Box::leak(Box::new(value))
        };
    }
    GRAPH.with(|value| *value)
}

fn extract(project: &Project, demand: &[&[&str]]) -> Graph {
    extract_selecting(project, &[("app", "demand-api")], demand)
}

/// Extract the fixture packages `selected` names by alias, for `demand`.
fn extract_selecting(project: &Project, selected: &[(&str, &str)], demand: &[&[&str]]) -> Graph {
    rawr_location::env::isolate_for_tests();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the test environment is sealable");
    let mut request = Request::builder(
        &project.root,
        &project.root.join("target/rawr/cache"),
        &limits,
    )
    .expect("the limits-bound request builder seals")
    .environment(environment)
    .policy(Policy::manifest().seal());
    for (alias, package) in selected {
        let fixture = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(package),
        )
        .expect("the immutable on-demand fixture exists");
        request = request.dependency(
            Dependency::path(alias, &fixture)
                .and_then(|dependency| dependency.package(package))
                .expect("the fixture selection is exact"),
        );
    }
    for path in demand {
        request = request.demand(
            path.iter().copied(),
            rawr_import_model::crate_demand::Level::Selected,
        );
    }
    let mut lane = crate::shared::lane();
    let resolution = request
        .build()
        .expect("the on-demand request seals")
        .resolve(&mut lane, &native, &limits)
        .expect("the on-demand fixture extraction seals");
    rawr_import::extract::from_resolution(resolution, &mut lane, &native, &limits)
        .expect("the fixture compiler evidence canonicalizes")
        .into_value()
}
