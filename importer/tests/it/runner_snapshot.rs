use crate::p3;

#[test]
fn admitted_generation_compiles_and_evaluates_the_exact_snapshot() {
    let project = rawr_import::store::TestProject::new("rawr-runner-snapshot");
    let root = project.path().to_path_buf();
    let cache = rawr_import::cache::Writer::new(&root).expect("the cache binds");
    let process = rawr_import::process::Owner::new(&root).expect("the process owner binds");
    let mut supervisor = rawr_import::supervisor::Owner::new();

    let (request, snapshot) = p3::compiled_request_at(&root, b"let answer = 40 + 2; answer");
    let generated = request
        .generate(rawr_import::bridge::generate::generator())
        .expect("the compiling runner generates");
    let mut lane = crate::shared::lane();
    let built = generated
        .build(&mut lane, &cache)
        .expect("the compiling runner builds");
    drop(lane);
    let admitted = built
        .bootstrap(&mut supervisor, snapshot, &process)
        .expect("the exact snapshot compiles and evaluates before admission");
    admitted.shutdown().expect("the admitted runner reaps");

    let (request, snapshot) = p3::compiled_request_at(&root, b"throw \"evaluated snapshot\"");
    let generated = request
        .generate(rawr_import::bridge::generate::generator())
        .expect("the rejecting runner generates");
    let mut lane = crate::shared::lane();
    let built = generated
        .build(&mut lane, &cache)
        .expect("the identical compiling runner is cached");
    drop(lane);
    assert!(built
        .bootstrap(&mut supervisor, snapshot, &process)
        .is_err());
}
