use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::config::{Dependency, Environment};
use rawr_import::cargo::{Limits, Request};
use rawr_import::extract::Policy;
use rawr_import::process::Native;
use rawr_import_vocabulary::api::identity::Authority;
use rawr_import_vocabulary::api::{ledger, model};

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
            "rawr-reachability-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("the unique reachability project can be created");
        let root = fs::canonicalize(root).expect("the reachability project has a canonical root");
        Self { root }
    }

    fn cache(&self) -> PathBuf {
        self.root.join("target/rawr/cache")
    }
}

#[test]
fn reexports_keep_alias_evidence_while_sysroot_support_stays_leaf_only() {
    let mut lane = crate::shared::lane();
    let project = Project::new();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let resolution = request(&project, &limits)
        .resolve(&mut lane, &native, &limits)
        .expect("the one-pass fixture extraction seals");
    let compiler_commit = resolution.toolchain().rustc_commit().to_owned();
    let selected_target = resolution.target().to_owned();
    let graph = rawr_import::extract::from_resolution(resolution, &mut lane, &native, &limits)
        .expect("the fixture compiler evidence canonicalizes");
    let graph = graph.into_value();

    let point = imported(&graph, "geometry", &["Point"]);
    let point_aliases = point.aliases().collect::<Vec<_>>();
    assert_eq!(point_aliases.len(), 1);
    assert_eq!(
        point_aliases[0].from().collect::<Vec<_>>(),
        ["shapes", "Point"]
    );
    assert_eq!(point_aliases[0].to().collect::<Vec<_>>(), ["Point"]);
    assert!(graph
        .exports()
        .all(|outcome| outcome.key().path().collect::<Vec<_>>() != ["shapes"]));

    let product = imported(&graph, "catalog", &["Product"]);
    let product_aliases = product.aliases().collect::<Vec<_>>();
    assert_eq!(product_aliases.len(), 1);
    assert_eq!(
        product_aliases[0].from().collect::<Vec<_>>(),
        ["inventory", "Product"]
    );
    assert_eq!(product_aliases[0].to().collect::<Vec<_>>(), ["Product"]);
    let inventory_product = imported(&graph, "catalog", &["inventory", "Product"]);
    assert_eq!(product.target(), inventory_product.target());

    assert!(graph.exports().all(|outcome| matches!(
        outcome.key().namespace().as_str(),
        "type" | "value" | "macro"
    )));
    assert!(graph.exports().all(|outcome| match outcome {
        ledger::Path::Imported(export) => {
            matches!(export.target().unit().authority(), Authority::Cargo(_))
        }
        ledger::Path::Excluded { .. } | ledger::Path::Rejected { .. } => true,
    }));

    let availability = graph
        .definitions()
        .find(|definition| definition.display_path().last() == Some("Availability"))
        .expect("catalog availability definition is retained");
    let model::Kind::Enum { variants, .. } = availability.kind() else {
        panic!("catalog availability remains an enum");
    };
    assert_eq!(variants.len(), 3);
    assert_eq!(variants[0].field_set().form(), model::FieldForm::Unit);
    assert_eq!(variants[1].field_set().form(), model::FieldForm::Tuple);
    assert_eq!(variants[2].field_set().form(), model::FieldForm::Record);
    assert!(variants
        .iter()
        .all(|variant| variant.field_set().public_complete()));

    let sysroot_definitions = graph
        .definitions()
        .filter(|definition| matches!(definition.id().unit().authority(), Authority::Sysroot(_)))
        .collect::<Vec<_>>();
    assert!(sysroot_definitions.iter().any(|definition| {
        definition.display_path().last() == Some("String")
            && matches!(definition.kind(), model::Kind::Sysroot { .. })
    }));
    assert!(sysroot_definitions.iter().any(|definition| {
        definition.display_path().last() == Some("Option")
            && matches!(definition.kind(), model::Kind::Sysroot { .. })
    }));
    assert!(sysroot_definitions
        .iter()
        .all(|definition| matches!(definition.kind(), model::Kind::Sysroot { .. })));

    let mut support = BTreeSet::new();
    let mut sysroot_support = BTreeSet::new();
    for outcome in graph.support() {
        let (id, provenance, role) = match outcome {
            ledger::Support::Complete {
                id,
                provenance,
                role,
            }
            | ledger::Support::Rejected {
                id,
                provenance,
                role,
                ..
            } => (id, provenance, role),
        };
        assert!(
            support.insert((id.clone(), provenance.clone(), role)),
            "every support identity/provenance/role edge has one outcome"
        );
        if let Authority::Sysroot(authority) = id.unit().authority() {
            assert_eq!(authority.compiler_commit(), compiler_commit.as_str());
            assert_eq!(authority.selected_target(), selected_target.as_str());
            assert_eq!(authority.stable_crate_id().len(), 16);
            assert!(authority
                .stable_crate_id()
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
            sysroot_support.insert(authority.crate_name().to_owned());
        }
    }
    assert!(sysroot_support.contains("alloc"));
    assert!(sysroot_support.contains("core"));
    assert!(graph.implementations().count() >= 2);
    // The fixtures' own implementations keep their members. The sysroot's
    // are support, leaves with none.
    let sysroot_owned =
        |implementation: &rawr_import_vocabulary::api::model::Implementation| match implementation
            .self_type()
        {
            model::Type::Definition { id, .. } => {
                matches!(id.unit().authority(), Authority::Sysroot(_))
            }
            model::Type::Parameter { owner, .. } => {
                matches!(owner.unit().authority(), Authority::Sysroot(_))
            }
            _ => false,
        };
    assert!(graph
        .implementations()
        .filter(|implementation| !sysroot_owned(implementation))
        .all(|implementation| implementation.associated().len() >= 2));
    assert!(graph
        .implementations()
        .filter(|implementation| sysroot_owned(implementation))
        .all(|implementation| implementation.associated().len() == 0));
}

fn imported<'a>(
    graph: &'a rawr_import_model::api::Graph,
    root: &str,
    expected_path: &[&str],
) -> &'a ledger::Export {
    graph
        .exports()
        .find_map(|outcome| match outcome {
            ledger::Path::Imported(export)
                if export.key().root_alias() == root
                    && export.key().path().eq(expected_path.iter().copied()) =>
            {
                Some(export)
            }
            ledger::Path::Imported(_)
            | ledger::Path::Excluded { .. }
            | ledger::Path::Rejected { .. } => None,
        })
        .unwrap_or_else(|| panic!("missing imported path {root}::{expected_path:?}"))
}

fn request(project: &Project, limits: &Limits) -> rawr_import::cargo::Request {
    rawr_location::env::isolate_for_tests();
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the test environment is sealable");
    Request::builder(&project.root, &project.cache(), limits)
        .expect("the limits-bound request builder seals")
        .environment(environment)
        .policy(Policy::manifest().seal())
        .dependency(
            Dependency::path("geometry", &fixture("geometry-api"))
                .and_then(|dependency| dependency.package("geometry-api"))
                .expect("the geometry fixture selection is exact"),
        )
        .dependency(
            Dependency::path("catalog", &fixture("catalog-api"))
                .and_then(|dependency| dependency.package("catalog-api"))
                .expect("the catalog fixture selection is exact"),
        )
        .build()
        .expect("the reachability request seals")
}

fn fixture(name: &str) -> PathBuf {
    fs::canonicalize(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .expect("the immutable reachability fixture exists")
}
