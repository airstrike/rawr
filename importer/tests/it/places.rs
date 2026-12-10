//! The conformance fixture's shape record (D1193.6): extracted and
//! classified, each struct's shape lists every field, public and private,
//! in declared order, each with its visibility (D1144.1, D1193.2).

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::Limits;
use rawr_import::process::Native;
use rawr_import_vocabulary::api::model;
use rawr_import_vocabulary::classify::representability::Representability;

static TEST_ID: AtomicU64 = AtomicU64::new(1);

/// Each field of a struct as a shape lists it: its name and whether it is
/// public.
type Shape = Vec<(String, bool)>;

fn fields(names: &[(&str, bool)]) -> Shape {
    names
        .iter()
        .map(|(name, public)| ((*name).to_owned(), *public))
        .collect()
}

#[test]
fn the_conformance_fixtures_shape_record_lists_every_field() {
    let root = std::env::temp_dir().join(format!(
        "rawr-places-{}-{}",
        std::process::id(),
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).expect("the unique places project can be created");
    let project =
        crate::p2::Project::new(fs::canonicalize(root).expect("the project is canonical"));
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let request = crate::p2::requested(project.root(), &limits, "places-api", &["places"]);
    let mut lane = crate::shared::lane();
    let graph = request
        .resolve(&mut lane, &native, &limits)
        .and_then(|resolution| {
            rawr_import::extract::from_resolution(resolution, &mut lane, &native, &limits)
        })
        .expect("the conformance fixture's evidence canonicalizes")
        .into_value();
    drop(lane);

    // The API model holds every field of every struct, the unsized ones
    // too, which classification refuses.
    let declared = |name: &str| -> Shape {
        let definition = graph
            .definitions()
            .find(|definition| definition.display_path().last() == Some(name))
            .unwrap_or_else(|| panic!("the fixture retains `{name}`"));
        let model::Kind::Struct { fields, .. } = definition.kind() else {
            panic!("`{name}` is a struct");
        };
        fields
            .fields()
            .iter()
            .map(|field| {
                (
                    field.name().to_owned(),
                    matches!(field.visibility(), model::Visibility::Public),
                )
            })
            .collect()
    };
    let expected = [
        (
            &["Concrete"][..],
            fields(&[
                ("count", true),
                ("status", false),
                ("name", true),
                ("label", false),
                ("boxed", true),
                ("hidden", false),
                ("marker", false),
                ("secret", false),
            ]),
        ),
        (
            &["Generic"],
            fields(&[
                ("items", true),
                ("first", false),
                ("boxed", false),
                ("marker", false),
            ]),
        ),
        (
            &["Shell"],
            fields(&[
                ("bus", false),
                ("window", false),
                ("status", true),
                ("seen", false),
                ("secret", false),
            ]),
        ),
        (
            &["Tagged"],
            fields(&[("0", true), ("1", false), ("2", false)]),
        ),
        (&["Packed"], fields(&[("tag", false), ("size", true)])),
        (
            &["nested", "Holder"],
            fields(&[("hidden", false), ("level", false)]),
        ),
    ];
    for (path, shape) in &expected {
        let name = path.last().expect("a path names its struct");
        assert_eq!(&declared(name), shape, "{name}");
    }
    assert_eq!(
        declared("Unsized"),
        fields(&[("len", false), ("data", true)])
    );
    assert_eq!(
        declared("Tail"),
        fields(&[("count", true), ("tail", false)])
    );

    // The classifier's shape record of each struct rawr holds lists the
    // same fields in the same order, each with its visibility and its
    // written type. Only the public ones are API fields (D1144.2).
    let contract = graph
        .classify(
            &rawr_import_model::classify::Policy::standard(),
            &Limits::standard(),
        )
        .expect("the conformance fixture classifies");
    for (path, shape) in &expected {
        let outcome = crate::p2::outcome(&contract, "places", path);
        let Representability::Struct(plan) = outcome.representability() else {
            panic!("`{path:?}` has a struct plan");
        };
        let listed = plan
            .shape()
            .iter()
            .map(|field| (field.name().to_owned(), field.public()))
            .collect::<Shape>();
        assert_eq!(&listed, shape, "{path:?}");
        assert!(
            plan.shape().iter().enumerate().all(
                |(index, field)| field.index() as usize == index && !field.written().is_empty()
            ),
            "{path:?}"
        );
        assert!(
            plan.fields()
                .iter()
                .all(|field| shape.contains(&(field.name().to_owned(), true))),
            "{path:?}"
        );
    }

    // The facade carries every field to the runtime's definitions (D1193.1):
    // each one rawr holds a value of among the struct's fields, with its
    // visibility and its family, in declared order, and each private one
    // it holds none of by name alone, which a program's E0616 names.
    let facade = rawr_import_model::surface::facade::Plan::encode(&contract)
        .and_then(|bytes| rawr_import_model::surface::facade::Plan::decode(&bytes))
        .expect("the conformance fixture's facade plan round-trips");
    let places = facade
        .facades()
        .find(|facade| facade.root() == "places")
        .expect("the fixture has a facade");
    let carried = |path: &str| {
        let ty = places
            .types()
            .find(|ty| ty.path() == path)
            .unwrap_or_else(|| panic!("the facade declares `{path}`"));
        let (_, _, fields, _) = ty
            .shape()
            .struct_parts()
            .unwrap_or_else(|| panic!("`{path}` is a struct"));
        let held = fields
            .iter()
            .map(|field| {
                (
                    field.name().to_owned(),
                    field.visibility().is_public(),
                    field.family(),
                )
            })
            .collect::<Vec<_>>();
        let withheld = ty
            .shape()
            .withheld()
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>();
        (held, withheld)
    };
    use rawr_import_model::surface::facade::Family;
    for (path, shape) in &expected {
        let (held, withheld) = carried(&path.join("::"));
        // Every field is carried, held or withheld, with its visibility, and
        // only a private one is withheld.
        let mut named = held
            .iter()
            .map(|(name, public, _)| (name.clone(), *public))
            .chain(withheld.iter().map(|name| (name.clone(), false)))
            .collect::<Vec<_>>();
        named.sort();
        let mut declared = shape.clone();
        declared.sort();
        // A public field rawr can't hold is the plan's `unsupported` alone.
        declared.retain(|(name, public)| !public || held.iter().any(|(held, ..)| held == name));
        assert_eq!(named, declared, "{path:?}");
        // The held fields keep their declared order.
        let order = held
            .iter()
            .map(|(name, ..)| shape.iter().position(|(declared, _)| declared == name))
            .collect::<Vec<_>>();
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{path:?}");
    }
    // A private reference to a sized crate value is held as its pointer,
    // whose referent is a place of its own (D1193.4); one to an unsized
    // referent is withheld (#2780).
    let (shell, withheld) = carried("Shell");
    let held = |name: &str| {
        shell
            .iter()
            .find(|(held, ..)| held == name)
            .map(|&(_, public, family)| (public, family))
    };
    assert_eq!(held("bus"), Some((false, Family::Mut)));
    assert_eq!(held("status"), Some((true, Family::Fixed)));
    assert!(withheld.contains(&"window".to_owned()), "{withheld:?}");
    let outcome = crate::p2::outcome(&contract, "places", &["Shell"]);
    let Representability::Struct(plan) = outcome.representability() else {
        panic!("`Shell` has a struct plan");
    };
    // Its tokens are named through its defining crate's segment (#2788).
    let declared = plan.declared();
    assert!(
        declared[0].starts_with(rawr_import_vocabulary::api::segment::CRATE_SEGMENT),
        "{declared:?}"
    );
    assert_eq!(&*declared[1], "Shell", "{declared:?}");
    let (concrete, withheld) = carried("Concrete");
    let family = |name: &str| {
        concrete
            .iter()
            .find(|(held, ..)| held == name)
            .map(|&(_, public, family)| (public, family))
    };
    assert_eq!(family("count"), Some((true, Family::Fixed)));
    assert_eq!(family("status"), Some((false, Family::Fixed)));
    assert_eq!(family("label"), Some((false, Family::Fixed)));
    // A private type no import names is withheld, by name.
    assert!(withheld.contains(&"secret".to_owned()), "{withheld:?}");
    for (name, family) in [("boxed", Family::Boxed), ("hidden", Family::Boxed)] {
        if let Some((_, held)) = concrete
            .iter()
            .map(|(held, _, family)| (held, *family))
            .find(|(held, _)| *held == name)
        {
            assert_eq!(held, family, "{name}");
        }
    }
}
