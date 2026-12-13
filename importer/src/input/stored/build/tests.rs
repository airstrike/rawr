use std::fs;

use super::require;
use crate::cargo::config::env;
use crate::cargo::{unit, Limits};
use crate::input::proof::{Entry, Role};
use crate::input::stored::observe::slots::Slots;
use crate::input::stored::{Budget, Error, Recipe, Result};
use crate::input::{Allocation, Usage};
use crate::node;

mod fixture;

use fixture::Fixture;

const PRIOR: Usage = Usage {
    items: 7,
    bytes: 31,
};

fn acquire(
    fixture: &Fixture,
    recipes: &[Recipe],
    env: &env::Table,
    allocation: &mut Allocation,
    graph: &node::GraphBudget,
) -> Result<Slots<Entry>> {
    let mut entries = Slots::new();
    require(
        &mut recipes.iter(),
        &mut entries,
        &fixture.build,
        env,
        &fixture.metadata,
        Some(&fixture.home),
        &fixture.base,
        |_, _, _| Ok(()),
        &mut Budget::borrow(&Limits::standard(), allocation, graph),
    )?;
    Ok(entries)
}

fn observe(fixture: &Fixture, recipes: &[Recipe]) -> Result<Slots<Entry>> {
    acquire(
        fixture,
        recipes,
        &fixture.env,
        &mut Allocation::for_proof(PRIOR, &Limits::standard()),
        &node::GraphBudget::new(),
    )
}

fn canonical(entries: &[Entry]) -> serde_json::Value {
    let mut entries = entries.iter().collect::<Vec<_>>();
    entries.sort_unstable();
    entries.dedup();
    serde_json::to_value(entries).expect("entry comparison")
}

#[test]
fn actual_build_and_cold_recipes_cover_every_artifact_and_declared_script_entry() {
    let fixture = Fixture::open(false, false);
    let (recipes, expected) = fixture.cold();
    assert_eq!(fixture.build.build().evidence.artifacts.len(), 2);
    assert_eq!(fixture.build.build().evidence.scripts.len(), 2);
    assert_eq!(
        recipes
            .iter()
            .filter(|recipe| matches!(recipe, Recipe::DepInfo { .. }))
            .count(),
        2
    );
    assert_eq!(
        recipes
            .iter()
            .filter(|recipe| matches!(recipe, Recipe::SavedOutput { .. }))
            .count(),
        2
    );
    let observed = observe(&fixture, &recipes).expect("complete Build section");
    assert_eq!(observed.as_slice().len(), recipes.len());
    assert!(
        expected.len() < observed.as_slice().len(),
        "duplicate cold entries retain their recipe occurrences"
    );
    assert_eq!(canonical(observed.as_slice()), canonical(&expected));
    for key in [
        "DEP_SET",
        "DEP_EMPTY",
        "DEP_UNSET",
        "SET",
        "EMPTY",
        "MISSING",
    ] {
        assert!(observed.as_slice().iter().any(|entry| matches!(entry, Entry::Environment { key: actual, .. } if actual.as_ref() == key)), "covered environment {key}");
    }
    assert!(observed.as_slice().iter().any(|entry| matches!(
        entry,
        Entry::Missing {
            role: Role::DeclaredInput,
            ..
        }
    )));
}

#[test]
fn caller_prefix_cursor_and_buffer_are_preserved_without_searching_or_owning_copies() {
    let fixture = Fixture::open(false, false);
    let (mut recipes, expected) = fixture.cold();
    recipes.insert(
        0,
        Recipe::Fact {
            role: Role::Target,
            package_id: None,
            name: "target".into(),
            value: "fixture".into(),
        },
    );
    assert!(
        matches!(observe(&fixture, &recipes), Err(Error::Encoding(_))),
        "unconsumed prefix cannot be skipped"
    );
    let pointer = recipes.as_ptr();
    let mut cursor = recipes.iter();
    assert!(matches!(
        cursor.next(),
        Some(Recipe::Fact {
            role: Role::Target,
            ..
        })
    ));
    let limits = Limits::standard();
    let mut allocation = Allocation::for_proof(PRIOR, &limits);
    let graph = node::GraphBudget::new();
    let mut budget = Budget::borrow(&limits, &mut allocation, &graph);
    let mut entries = Slots::new();
    let prefix = Entry::Fact {
        role: Role::Target,
        package_id: None,
        name: "target".into(),
        value: "fixture".into(),
    };
    entries
        .push(prefix.clone(), &mut budget)
        .expect("caller prefix entry");
    require(
        &mut cursor,
        &mut entries,
        &fixture.build,
        &fixture.env,
        &fixture.metadata,
        Some(&fixture.home),
        &fixture.base,
        |_, _, _| Ok(()),
        &mut budget,
    )
    .expect("same cursor continues");
    assert!(cursor.as_slice().is_empty());
    assert_eq!(pointer, recipes.as_ptr());
    assert!(entries.as_slice()[0] == prefix);
    assert_eq!(canonical(&entries.as_slice()[1..]), canonical(&expected));
}

#[test]
fn omission_of_each_recipe_and_extra_or_reordered_records_reject() {
    let fixture = Fixture::open(false, false);
    let (mut recipes, _) = fixture.cold();
    for index in 0..recipes.len() {
        let removed = recipes.remove(index);
        assert!(
            observe(&fixture, &recipes).is_err(),
            "omitted recipe {index}"
        );
        recipes.insert(index, removed);
    }
    recipes.swap(0, 1);
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
    recipes.swap(0, 1);
    recipes.push(Recipe::SavedOutput {
        package_id: fixture.id.clone().into(),
        out_dir: fixture.build.build().evidence.scripts[0].out_dir.clone(),
    });
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding("stored Build recipes remain"))
    ));
}

#[test]
fn every_script_payload_and_optional_environment_value_is_compared() {
    let fixture = Fixture::open(false, false);
    for mode in 0..6 {
        let (mut recipes, _) = fixture.cold();
        let changed = recipes
            .iter_mut()
            .find(|recipe| match mode {
                0 | 1 => matches!(recipe, Recipe::Environment { .. }),
                2 => matches!(recipe, Recipe::Directive { .. }),
                3 => matches!(recipe, Recipe::BuildMessage { .. }),
                4 => matches!(recipe, Recipe::SavedOutput { .. }),
                5 => matches!(recipe, Recipe::Directory { .. }),
                _ => false,
            })
            .expect("covered recipe shape");
        match (mode, changed) {
            (0, Recipe::Environment { key, .. }) => *key = "DIFFERENT".into(),
            (1, Recipe::Environment { value, .. }) => {
                *value = match value {
                    Some(_) => None,
                    None => Some("".into()),
                }
            }
            (2, Recipe::Directive { index, .. }) => *index += 1,
            (3, Recipe::BuildMessage { name, .. }) => *name = "env:DIFFERENT".into(),
            (4, Recipe::SavedOutput { out_dir, .. }) => *out_dir = out_dir.join("."),
            (5, Recipe::Directory { role, .. }) => *role = Role::DeclaredInput,
            _ => unreachable!(),
        }
        assert!(
            matches!(observe(&fixture, &recipes), Err(Error::Encoding(_))),
            "changed payload {mode}"
        );
    }
}

#[test]
fn exact_header_owner_paths_and_ordered_out_directories_precede_native_work() {
    let fixture = Fixture::open(false, false);
    for mode in 0..5 {
        let (mut recipes, _) = fixture.cold();
        let Recipe::DepInfo {
            package_id,
            path,
            package_root,
            out_directories,
        } = &mut recipes[0]
        else {
            panic!("cold DepInfo header")
        };
        match mode {
            0 => *package_id = "other".into(),
            1 => *path = path.join("."),
            2 => *package_root = package_root.join("."),
            3 => out_directories.swap(0, 1),
            4 => *out_directories = Box::default(),
            _ => unreachable!(),
        }
        let graph = node::GraphBudget::new();
        let mut allocation = Allocation::for_proof(PRIOR, &Limits::standard());
        assert!(
            matches!(
                acquire(&fixture, &recipes, &fixture.env, &mut allocation, &graph),
                Err(Error::Encoding(_))
            ),
            "header association {mode}"
        );
        assert_eq!(allocation.usage(), PRIOR);
    }
}

#[test]
fn changed_inventory_or_structured_declarations_cannot_select_a_recipe_subset() {
    let mut fixture = Fixture::open(false, false);
    let (recipes, _) = fixture.cold();
    let artifacts = std::mem::take(&mut fixture.build.build.evidence.artifacts);
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
    fixture.build.build.evidence.artifacts = artifacts;
    fs::write(fixture.root.join("new.rs"), b"new source").expect("new source");
    let dep = &fixture.build.build().evidence.artifacts[0].dep_info;
    fs::write(dep, b"target: new.rs\n").expect("changed dependency membership");
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
    fs::write(dep, b"target: source\\ \xc3\xa9.rs second.rs\n# env-dep:DEP_SET=value=tail\n# env-dep:DEP_EMPTY=\n# env-dep:DEP_UNSET\n").expect("restore parsed dependency");
    let script = &fixture.build.build().evidence.scripts[0];
    fs::write(
        script
            .out_dir
            .parent()
            .expect("execution")
            .join("run/stdout"),
        b"cargo:rerun-if-changed=declared\ncargo:metadata=new\n",
    )
    .expect("changed saved output");
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
}

#[test]
fn content_drift_is_returned_for_the_callers_complete_entry_comparison() {
    let fixture = Fixture::open(false, false);
    let (recipes, expected) = fixture.cold();
    fs::write(fixture.root.join("second.rs"), b"pub fn altered() {}\n")
        .expect("changed source content");
    let observed =
        observe(&fixture, &recipes).expect("recipe coverage alone supplies no current proof");
    assert_ne!(canonical(observed.as_slice()), canonical(&expected));
}

#[test]
fn registry_fallback_is_required_once_per_package_before_each_scripts_outputs() {
    let fixture = Fixture::open(true, true);
    let (mut recipes, expected) = fixture.cold();
    assert_eq!(
        recipes
            .iter()
            .filter(|recipe| matches!(recipe, Recipe::Package(_)))
            .count(),
        1
    );
    let observed = observe(&fixture, &recipes).expect("Registry fallback section");
    assert_eq!(
        observed
            .as_slice()
            .iter()
            .filter(|entry| matches!(entry, Entry::Registry { .. }))
            .count(),
        1
    );
    assert_eq!(canonical(observed.as_slice()), canonical(&expected));
    let index = recipes
        .iter()
        .position(|recipe| matches!(recipe, Recipe::Package(_)))
        .expect("fallback recipe");
    recipes.remove(index);
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
}

#[test]
fn fallback_metadata_and_its_stored_recipe_must_match_build() {
    let mut fixture = Fixture::open(true, true);
    let (recipes, _) = fixture.cold();
    let original = fixture
        .metadata
        .package(&fixture.id)
        .expect("metadata package")
        .clone();
    fixture.metadata = unit::Metadata::fixture_packages([]);
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
    fixture.metadata = unit::Metadata::fixture_packages([unit::Package::fixture(
        &fixture.id,
        "package",
        "1.0.0",
        fixture.root.join("."),
        original.source().clone(),
    )]);
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Encoding(_))
    ));
    for source in [
        unit::PackageSource::Path {
            cargo_id: "path+file:///fixture".into(),
        },
        unit::PackageSource::Git {
            cargo_id: "git+https://fixture.invalid/repo".into(),
            oid: "0123456789012345678901234567890123456789".into(),
        },
    ] {
        fixture.metadata = unit::Metadata::fixture_packages([unit::Package::fixture(
            &fixture.id,
            "package",
            "1.0.0",
            fixture.root.clone(),
            source,
        )]);
        // The stored recipe is the registry's, not a package tree.
        assert!(matches!(
            observe(&fixture, &recipes),
            Err(Error::Encoding("stored fallback recipe differs"))
        ));
    }
}

#[test]
fn a_declared_variable_set_by_cargo_env_config_is_keyed_on_its_resolved_value() {
    let mut fixture = Fixture::open(false, false);
    fixture.env =
        env::Table::fixture(&[("MISSING", "configured", false), ("SET", "ignored", false)]);
    let (recipes, expected) = fixture.cold();
    let current = observe(&fixture, &recipes).expect("the same [env] replays");
    assert_eq!(canonical(current.as_slice()), canonical(&expected));
    let values = current
        .as_slice()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Environment { key, value, .. } => Some((key.as_ref(), value.as_deref())),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert!(values.contains(&("MISSING", Some("configured"))));
    assert!(values.contains(&("SET", Some("sealed"))));
    let changed = env::Table::fixture(&[("MISSING", "changed", false)]);
    assert!(matches!(
        acquire(
            &fixture,
            &recipes,
            &changed,
            &mut Allocation::for_proof(PRIOR, &Limits::standard()),
            &node::GraphBudget::new(),
        ),
        Err(Error::Encoding(_))
    ));
}

#[test]
fn saved_output_read_failure_precedes_its_header_comparison() {
    let fixture = Fixture::open(false, false);
    let (mut recipes, _) = fixture.cold();
    let Recipe::SavedOutput { package_id, .. } = recipes
        .iter_mut()
        .find(|recipe| matches!(recipe, Recipe::SavedOutput { .. }))
        .expect("saved-output header")
    else {
        unreachable!()
    };
    *package_id = "wrong stored owner".into();
    let output = fixture.build.build().evidence.scripts[0]
        .out_dir
        .parent()
        .expect("execution")
        .join("run/stdout");
    fs::write(output, b"unterminated").expect("incomplete saved output");
    assert!(matches!(
        observe(&fixture, &recipes),
        Err(Error::Observation(
            crate::input::stored::observe::Error::Policy("truncated-saved-output")
        ))
    ));
}

#[test]
fn original_nonzero_accounts_charge_storage_and_refusal_persists() {
    let fixture = Fixture::open(true, true);
    let (recipes, _) = fixture.cold();
    let standard = Limits::standard();
    let mut allocation = Allocation::for_proof(PRIOR, &standard);
    acquire(
        &fixture,
        &recipes,
        &fixture.env,
        &mut allocation,
        &node::GraphBudget::new(),
    )
    .expect("measure actual storage");
    let spent = allocation.usage();
    assert!(spent.items > PRIOR.items && spent.bytes > PRIOR.bytes);
    // A genuine failure latches the account persistently.
    allocation.refuse();
    assert!(matches!(
        acquire(
            &fixture,
            &recipes,
            &fixture.env,
            &mut allocation,
            &node::GraphBudget::new()
        ),
        Err(Error::Refused)
    ));
    assert_eq!(allocation.usage(), spent);
}

#[test]
fn cargo_home_is_required_only_for_registry_fallback() {
    for registry_fallback in [false, true] {
        let fixture = Fixture::open(registry_fallback, registry_fallback);
        let (recipes, expected) = fixture.cold();
        let limits = Limits::standard();
        let graph = node::GraphBudget::new();
        let mut allocation = Allocation::for_proof(PRIOR, &limits);
        let mut entries = Slots::new();
        let result = require(
            &mut recipes.iter(),
            &mut entries,
            &fixture.build,
            &fixture.env,
            &fixture.metadata,
            None,
            &fixture.base,
            |_, _, _| Ok(()),
            &mut Budget::borrow(&limits, &mut allocation, &graph),
        );
        if registry_fallback {
            assert!(matches!(
                result,
                Err(Error::Encoding("missing-cargo-home-authority"))
            ));
        } else {
            result.expect("declared script inputs do not require Cargo home");
            assert_eq!(canonical(entries.as_slice()), canonical(&expected));
        }
    }
}
