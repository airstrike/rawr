use crate::p3;

use rawr_import::process::value::Value;

#[test]
fn admitted_runner_invokes_an_exact_compiled_adapter_and_rejects_wrong_arity() {
    let project = rawr_import::store::TestProject::new("rawr-runner-invoke");
    let root = project.path().to_path_buf();
    let generated = p3::generated_at(&root);
    let entry = generated
        .generated_manifest()
        .entries()
        .find(|entry| entry.arguments() == 0)
        .copied()
        .expect("the symbolic fixture has a zero-argument adapter");
    let cache = rawr_import::cache::Writer::new(&root).expect("the cache binds");
    let mut lane = crate::shared::lane();
    let built = generated
        .build(&mut lane, &cache)
        .expect("the invocation runner builds");
    drop(lane);

    let process = rawr_import::process::Owner::new(&root).expect("the process owner binds");
    let mut supervisor = rawr_import_model::supervisor::Owner::new();
    let mut candidate = built
        .bootstrap(&mut supervisor, p3::snapshot_transport(), &process)
        .expect("the invocation runner admits");

    let output = candidate
        .invoke(entry, Box::default())
        .expect("the exact compiled adapter executes");
    // Which zero-argument adapter comes first follows the manifest's
    // identities, which move with the graph's encoding: any of the
    // fixture's zero-argument functions' outputs is an exact invocation.
    assert!(
        matches!(
            output,
            Value::Unit | Value::I64(_) | Value::Handle(_) | Value::Option(_)
        ),
        "{output:?}"
    );
    assert!(matches!(
        candidate.invoke(entry, Box::from([Value::Unit])),
        Err(rawr_import::process::RunnerError::Invocation(
            rawr_import::process::invoke::Error::Cardinality {
                expected: 0,
                actual: 1
            }
        ))
    ));

    candidate.shutdown().expect("the runner reaps");
}
