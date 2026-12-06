use super::{Attempt, Axis, Native, Receipt, Refusal};
use crate::package::import::resident::Owner;
use crate::package::import::runner;
use rawr_import::runner::manifest::Carrier;
use rawr_runtime::{host, host::ImportAllocation as _, Engine};
use std::sync::{Arc, Barrier};

/// Versioned empty metadata fixture, never a live native admission.
pub(crate) fn carrier() -> Carrier {
    carrier_entries(&[])
}

fn carrier_entries(entries: &[([u8; 32], [u8; 32], u32)]) -> Carrier {
    Carrier::transform(&carrier_bytes(entries)).unwrap()
}

pub(crate) fn carrier_bytes(entries: &[([u8; 32], [u8; 32], u32)]) -> Vec<u8> {
    rawr_import::runner::manifest::carrier_fixture(entries)
}

#[test]
fn reconstructed_native_shares_the_latch_without_a_baseline_chain() {
    let native = Native::decode(&carrier_bytes(&[])).unwrap();
    let baseline = Arc::downgrade(&native.inner);
    let receipt = native.attempt().unwrap().finish();
    let owner = Owner::new(Engine::new(), native);
    let replacement = owner.native().reconstruct(&carrier_bytes(&[])).unwrap();
    drop(owner);
    // The live receipt keeps the original metadata; the replacement doesn't.
    assert!(baseline.upgrade().is_some());
    drop(receipt);
    assert!(baseline.upgrade().is_none());
    let replacement_baseline = Arc::downgrade(&replacement.inner);
    let owner = Owner::new(Engine::new(), replacement);
    let next = owner.native().reconstruct(&carrier_bytes(&[])).unwrap();
    drop(owner);
    assert!(replacement_baseline.upgrade().is_none());
    // A refusal in the newest compiler latches the whole chain's account.
    let mut attempt = next.attempt().unwrap();
    assert!(attempt.retain_checked(None, Some(1)).is_err());
    assert_eq!(next.first_refusal(), Some(Refusal { axis: Axis::Items }));
}

#[test]
fn reconstructed_native_preserves_decode_error() {
    let native = Native::transform(carrier());
    assert!(matches!(
        native.reconstruct(b"invalid manifest"),
        Err(runner::Error::Manifest(_))
    ));
    assert_eq!(native.first_refusal(), None);
}

#[test]
fn native_refusal_names_the_first_unrepresentable_axis() {
    let cases = [
        (None, None, Axis::Items),
        (None, Some(1), Axis::Items),
        (Some(usize::MAX), None, Axis::Bytes),
    ];
    for (items, bytes, axis) in cases {
        let native = Native::transform(carrier());
        let mut attempt = native.attempt().unwrap();
        assert!(matches!(
            attempt.retain_checked(items, bytes),
            Err(rawr_runtime::host::Error::Allocation)
        ));
        assert_eq!(native.first_refusal(), Some(Refusal { axis }));
    }
    // Any representable amount is accepted: nothing is counted against it.
    let native = Native::transform(carrier());
    let mut attempt = native.attempt().unwrap();
    for _ in 0..3 {
        attempt
            .retain_checked(Some(usize::MAX), Some(usize::MAX))
            .unwrap();
    }
    assert_eq!(native.first_refusal(), None);
}

#[test]
fn native_account_baseline_survives_native_until_last_receipt() {
    let native = Native::transform(carrier());
    let attempt = native.attempt().unwrap();
    let baseline = Arc::downgrade(&native.inner);
    let receipt = attempt.finish();
    assert_eq!(
        std::mem::size_of::<Receipt>(),
        std::mem::size_of::<Attempt>()
    );
    drop(native);
    assert!(baseline.upgrade().is_some());
    drop(receipt);
    assert!(baseline.upgrade().is_none());
}

#[test]
fn native_account_simultaneous_scopes_share_one_latch() {
    let native = Native::transform(carrier());
    let baseline = native.owners();
    let barrier = Barrier::new(3);
    std::thread::scope(|scope| {
        let spawn = |refuse: bool| {
            let (native, barrier) = (&native, &barrier);
            scope.spawn(move || {
                let attempt = native.attempt();
                barrier.wait();
                if refuse {
                    let mut attempt = attempt.unwrap();
                    assert!(attempt.retain_checked(Some(1), None).is_err());
                    barrier.wait();
                    true
                } else {
                    barrier.wait();
                    let mut attempt = attempt.unwrap();
                    attempt.retain_checked(Some(1), Some(1)).is_err()
                }
            })
        };
        let first = spawn(true);
        let second = spawn(false);
        barrier.wait();
        // Both scopes hold the one decoded baseline.
        assert_eq!(native.owners(), baseline + 2);
        barrier.wait();
        assert!(first.join().unwrap());
        assert!(second.join().unwrap(), "the latch refuses the other scope");
    });
    assert_eq!(native.owners(), baseline);
    assert_eq!(native.first_refusal(), Some(Refusal { axis: Axis::Bytes }));
}

fn plan() -> &'static [u8] {
    Box::leak(rawr_import::test_fixture::runner_native_facade_plan())
}

#[test]
fn retained_install_authenticates_structural_rows() {
    let carrier = carrier_entries(&[([31; 32], [32; 32], 0)]);
    let mut native = Native::transform(carrier);
    let mut engine = Engine::new();
    let definitions = runner::install_retained(&mut engine, plan(), &[], &mut native).unwrap();
    let row = host::structural::Row::new(
        "native",
        "",
        rawr_identity::Selector::StructConstructor(rawr_identity::Form::Unit).fingerprint(),
        [31; 32],
        [32; 32],
        0,
        host::structural::Kind::Constructor,
    );
    runner::admit_generated_structural_retained(&mut engine, &definitions, &[row], &mut native)
        .unwrap();
    let bindings =
        runner::authenticate_generated_structural_retained(&definitions, &[row], &mut native)
            .unwrap();
    assert_eq!(bindings.len(), 1);
}

fn runtime_fixture() -> (
    Owner,
    Box<[host::facade::Definition]>,
    host::structural::Row,
) {
    let carrier = carrier_entries(&[([31; 32], [32; 32], 0)]);
    let mut native = Native::transform(carrier);
    let mut engine = Engine::new();
    let definitions = runner::install_retained(&mut engine, plan(), &[], &mut native).unwrap();
    (
        Owner::new(engine, native),
        definitions,
        host::structural::Row::new(
            "native",
            "",
            rawr_identity::Selector::StructConstructor(rawr_identity::Form::Unit).fingerprint(),
            [31; 32],
            [32; 32],
            0,
            host::structural::Kind::Constructor,
        ),
    )
}

fn bind_runtime(
    scope: &runner::Runtime<'_>,
    definitions: &[host::facade::Definition],
) -> host::runtime::Registry {
    let mut registry = host::runtime::Registry::new();
    for definition in definitions {
        let mut builder = host::runtime::Builder::new(definition.clone());
        for adapter in scope
            .structural()
            .iter()
            .filter(|adapter| adapter.root() == definition.root())
        {
            builder
                .bind_imported_structural(adapter, |_, _| Ok(rawr_runtime::Dynamic::UNIT))
                .unwrap();
        }
        registry.install(builder.finish()).unwrap();
    }
    registry
}

/// A path through a module the plan holds at another path finds what that
/// path holds, as rustc resolves a path through `pub use wgpu;`: the type,
/// the function, the module's names for a glob, and each path of the type.
#[test]
fn a_path_through_a_reexported_module_finds_what_the_module_holds() {
    let mut engine = Engine::new();
    let plan = Box::leak(rawr_import::test_fixture::runner_reexported_facade_plan());
    runner::install(&mut engine, plan).unwrap();
    let registry = engine.host_registry();
    let Some(host::Entry::Type(source)) = registry.entry("native::wgpu::Source") else {
        panic!("`wgpu::Source` is the re-exported module's type");
    };
    assert_eq!(source.path(), "native::renderer::wgpu::Source");
    assert!(matches!(
        registry.entry("native::wgpu"),
        Some(host::Entry::Module)
    ));
    assert!(registry
        .item("native::__rawr_crate_wgpu_0123456789abcdef::produce")
        .is_some());
    assert_eq!(registry.children("native::wgpu"), ["Source", "produce"]);
    let owner = registry.type_owner("native::wgpu::Source").unwrap();
    let identity = source.identity().imported().unwrap();
    assert_eq!(
        registry
            .imported_type_paths(identity, owner)
            .unwrap()
            .collect::<Vec<_>>(),
        [
            "native::renderer::wgpu::Source",
            "native::wgpu::Source",
            "native::__rawr_crate_wgpu_0123456789abcdef::Source",
        ]
    );
    let mut functions = registry.functions_named("produce").collect::<Vec<_>>();
    functions.sort();
    assert_eq!(
        functions,
        [
            "native::__rawr_crate_wgpu_0123456789abcdef::produce",
            "native::renderer::wgpu::produce",
            "native::wgpu::produce",
        ]
    );
}

/// A generated runner installs the definitions in the order `install` gives
/// them. `native`'s `produce() -> Source` names `target`'s type, so `target`
/// comes first, as cargo builds a dependency before its user.
#[test]
fn installed_definitions_come_after_the_facades_whose_types_they_name() {
    let mut engine = Engine::new();
    let plan = Box::leak(rawr_import::test_fixture::runner_foreign_facade_plan());
    let definitions = runner::install(&mut engine, plan).unwrap();
    let mut registry = host::runtime::Registry::new();
    for definition in definitions.iter() {
        registry
            .install(host::runtime::Builder::new(definition.clone()).finish())
            .unwrap();
    }
}

#[test]
fn runtime_scope_binds_authenticated_rows_and_refuses_a_duplicate_binding() {
    let (owner, definitions, structural) = runtime_fixture();
    let mut live = runner::Runtime::begin(&owner).unwrap();
    live.authenticate_structural(&definitions, &[structural])
        .unwrap();
    let registry = bind_runtime(&live, &definitions);
    live.finish(registry).unwrap();

    let mut scope = runner::Runtime::begin(&owner).unwrap();
    scope
        .authenticate_structural(&definitions, &[structural])
        .unwrap();
    let source = definitions
        .iter()
        .find(|definition| definition.root() == "native")
        .unwrap();
    let mut builder = host::runtime::Builder::new(source.clone());
    let adapter = &scope.structural()[0];
    builder
        .bind_imported_structural(adapter, |_, _| Ok(rawr_runtime::Dynamic::UNIT))
        .unwrap();
    assert!(matches!(
        builder.bind_imported_structural(adapter, |_, _| Ok(rawr_runtime::Dynamic::UNIT)),
        Err(host::runtime::Error::DuplicateStructuralBinding { .. })
    ));
}

#[test]
fn native_account_runtime_cannot_finish_incomplete_authentication() {
    let owner = Owner::new(Engine::new(), Native::transform(carrier()));
    let native = owner.native();
    let before = native.owners();
    let scope = runner::Runtime::begin(&owner).unwrap();
    assert!(scope.finish(host::runtime::Registry::new()).is_err());
    assert_eq!(native.owners(), before);
}

#[test]
fn structural_row_outside_the_manifest_panics() {
    let (owner, definitions, structural) = runtime_fixture();
    let mut attempt = owner.native().attempt().unwrap();
    // A row the empty carrier lacks is a rawr bug, so it panics.
    let missing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ =
            runner::authenticate_structural(&definitions, &carrier(), &[structural], &mut attempt);
    }))
    .expect_err("a structural row outside the manifest panics");
    assert_eq!(
        missing.downcast_ref::<&str>(),
        Some(&"each structural adapter is in the runner's manifest")
    );
}

/// A checked-arithmetic refusal is terminal for the shared account. A
/// later charge on any scope, a fresh attempt and a reconstruction sharing
/// the account are all refused, and the first cause stays; cleanup (dropping
/// scopes) still releases the decoded metadata.
#[test]
fn arithmetic_refusal_suppresses_every_later_admission_and_keeps_the_first_cause() {
    let native = Native::transform(carrier());
    let baseline = native.owners();
    let mut first = native.attempt().unwrap();
    let mut second = native.attempt().unwrap();
    assert_eq!(native.first_refusal(), None);
    // A genuine cause: the producer could not represent the item amount.
    assert!(matches!(
        first.retain_checked(None, Some(1)),
        Err(rawr_runtime::host::Error::Allocation)
    ));
    let cause = Refusal { axis: Axis::Items };
    assert_eq!(native.first_refusal(), Some(cause));
    // Representable charges are refused on both scopes.
    for attempt in [&mut first, &mut second] {
        assert!(matches!(
            attempt.retain_checked(Some(1), Some(1)),
            Err(rawr_runtime::host::Error::Allocation)
        ));
    }
    // A later arithmetic failure on another axis does not replace the cause.
    assert!(matches!(
        second.retain_checked(Some(0), None),
        Err(rawr_runtime::host::Error::Allocation)
    ));
    // A fresh attempt and a reconstruction sharing the account are refused.
    assert!(matches!(
        native.attempt(),
        Err(rawr_import::surface::Error::Allocation)
    ));
    assert!(matches!(
        native.reconstruct(&carrier_bytes(&[])),
        Err(runner::Error::Surface(
            rawr_import::surface::Error::Allocation
        ))
    ));
    assert_eq!(native.first_refusal(), Some(cause), "the first cause stays");
    // Cleanup only: dropping the scopes still releases the metadata they held.
    drop(first);
    drop(second);
    assert_eq!(native.owners(), baseline);
    assert_eq!(native.first_refusal(), Some(cause));
}

#[test]
fn native_account_runtime_scope_types_only_arithmetic_refusal() {
    let owner = Owner::new(Engine::new(), Native::transform(carrier()));
    let native = owner.native();
    let before = native.owners();
    let scope = runner::Runtime::begin(&owner).unwrap();
    assert_eq!(native.owners(), before + 1);
    drop(scope);
    assert_eq!(native.owners(), before);

    // Once a producer's arithmetic refuses, a runtime scope is refused, typed.
    let mut attempt = native.attempt().unwrap();
    assert!(attempt.retain_checked(Some(1), None).is_err());
    drop(attempt);
    assert!(matches!(
        runner::Runtime::begin(&owner),
        Err(host::runtime::Error::ImportedAllocation)
    ));
    assert_eq!(native.owners(), before);
    assert_eq!(native.first_refusal(), Some(Refusal { axis: Axis::Bytes }));
}

/// A limit the importer's contract allocation refuses reaches the runtime
/// with its axis and amounts and the importer's text, and the lowering gets
/// the importer's limit back.
#[test]
fn a_refused_limit_keeps_its_axis_and_amounts_through_the_runtime() {
    let limit = || rawr_import::surface::Error::Limit {
        resource: "P2 cumulative retained items",
        limit: 7,
        actual: usize::MAX,
    };
    let refused = super::refusal(limit());
    assert_eq!(
        refused,
        host::Error::Limit {
            resource: "P2 cumulative retained items",
            limit: 7,
            actual: usize::MAX,
        }
    );
    assert_eq!(refused.to_string(), limit().to_string());
    assert!(matches!(
        crate::resolve::imported_refusal(refused),
        rawr_import::surface::Error::Limit {
            resource: "P2 cumulative retained items",
            limit: 7,
            actual: usize::MAX,
        }
    ));
}

/// A registry's held facades are of one runner image: a facade of a second
/// image is refused rather than held beside them.
#[test]
fn a_facade_of_a_second_image_is_refused() {
    let mut engine = Engine::new();
    runner::install(&mut engine, plan()).unwrap();
    let other = Box::leak(rawr_import::test_fixture::runner_reexported_facade_plan());
    let Err(runner::Error::Registration { source, .. }) = runner::install(&mut engine, other)
    else {
        panic!("a second image's facade is refused");
    };
    assert!(matches!(
        *source,
        runner::Error::Host(host::Error::ForeignImage { .. })
    ));
}
