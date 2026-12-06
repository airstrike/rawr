use crate::p2;

use rawr_import_model::surface::{Origin, Snapshot};

#[test]
fn demand_is_snapshot_bound_but_surface_is_position_and_multiplicity_neutral() {
    let limits = rawr_import::cargo::Limits::standard();
    let contract = p2::contract();
    let identity = p2::outcome(contract, "facade_a", &["integer_only"])
        .identity()
        .to_identity();
    let first_snapshot = snapshot("/app/Cargo.toml", b"integer_only()", &limits);
    let second_snapshot = snapshot("/app/Cargo.toml", b"integer_only();", &limits);
    assert_ne!(first_snapshot, second_snapshot);

    let first_origin =
        Origin::checked("/app/main.rs", 0, 12).expect("the first use position is bounded");
    let moved_origin =
        Origin::checked("/app/main.rs", 1, 13).expect("the moved use position is bounded");
    let first = demand(
        contract,
        first_snapshot,
        identity.clone(),
        first_origin.clone(),
        false,
        &limits,
    );
    let duplicate = demand(
        contract,
        first_snapshot,
        identity.clone(),
        first_origin,
        true,
        &limits,
    );
    let moved = demand(
        contract,
        first_snapshot,
        identity.clone(),
        moved_origin.clone(),
        false,
        &limits,
    );
    let changed_body = demand(
        contract,
        second_snapshot,
        identity,
        moved_origin,
        false,
        &limits,
    );

    assert_eq!(first.entries().len(), 1);
    assert_eq!(duplicate.entries().len(), 1);
    assert_eq!(first.fingerprint(), duplicate.fingerprint());
    assert_eq!(first.canonical_bytes(), duplicate.canonical_bytes());
    assert_eq!(first.fingerprint(), moved.fingerprint());
    assert_ne!(first.canonical_bytes(), moved.canonical_bytes());
    assert_eq!(first.fingerprint(), changed_body.fingerprint());
    assert_ne!(moved.canonical_bytes(), changed_body.canonical_bytes());
}

#[test]
fn snapshot_identity_includes_the_exact_entry_target() {
    let limits = rawr_import::cargo::Limits::standard();
    assert_ne!(
        snapshot("/app/first.rs", b"same", &limits),
        snapshot("/app/second.rs", b"same", &limits)
    );
}

fn snapshot(entry: &str, body: &[u8], limits: &rawr_import::cargo::Limits) -> Snapshot {
    let mut builder = Snapshot::builder(limits);
    builder.entry(entry).expect("the entry target is bounded");
    builder
        .file("/app/main.rs", body)
        .expect("the exact path bytes and contents are bounded");
    builder.seal().expect("the nonempty snapshot seals")
}

fn demand(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    snapshot: Snapshot,
    identity: rawr_import_vocabulary::surface::identity::Identity,
    origin: Origin,
    duplicate: bool,
    limits: &rawr_import::cargo::Limits,
) -> rawr_import_model::Demand<rawr_import_model::Sealed, ()> {
    let mut compiler = contract
        .compiler((), snapshot, limits)
        .expect("the exact contract allocation transfers");
    compiler
        .require(contract.outcome(&identity).unwrap(), origin.clone())
        .expect("the exact use is demandable");
    if duplicate {
        compiler
            .require(contract.outcome(&identity).unwrap(), origin)
            .expect("the duplicate use remains bounded");
    }
    compiler.seal().expect("the symbolic demand seals")
}
