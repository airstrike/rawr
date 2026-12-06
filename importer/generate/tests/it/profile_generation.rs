use crate::p5;

#[test]
fn demanded_profile_projection_is_rooted_in_generated_runner_source() {
    let mut lane = crate::shared::lane();
    let project = p5::Project::new("profile-generation");
    let mut supervisor = rawr_import_model::supervisor::Owner::new();
    let revision = supervisor.revision().expect("the first revision exists");
    let (manifest, _snapshot) = p5::generated(
        &mut lane,
        &project,
        p5::Mode::Success,
        None,
        b"profile generation",
        revision,
    );
    let source = manifest
        .files()
        .find(|file| file.path() == "src/rawr_runner.rs")
        .expect("the generated runner source exists");
    let source = std::str::from_utf8(source.bytes()).expect("generated Rust is UTF-8");
    assert!(source.contains("mod __rawr_profile"));
    assert!(source.contains("let _anchor = clock::Clock"));
    assert!(source.contains("profile.message(&payload[72..])"));
}
