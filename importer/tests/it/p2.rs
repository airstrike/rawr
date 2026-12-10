#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::config::{Dependency, Environment};
use rawr_import::cargo::{Limits, Request};
use rawr_import::extract::Policy;
use rawr_import::process::Native;

static TEST_ID: AtomicU64 = AtomicU64::new(1);

pub struct Project(PathBuf);

impl Project {
    /// The project at `root`, a directory it removes when dropped.
    pub const fn new(root: PathBuf) -> Self {
        Self(root)
    }

    /// The project's root.
    pub fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The symbolic fixture's contract, extracted and classified once per
/// test thread; its raw graph is [`rawr_import_model::Contract::raw_graph`].
pub fn contract() -> &'static rawr_import_model::Contract<rawr_import_model::Classified> {
    // It holds read sets, whose validators stay on the thread that made
    // them, so each test thread makes its own, once.
    thread_local! {
        static CONTRACT: &'static rawr_import_model::Contract<rawr_import_model::Classified> = {
            let value = {
                graphs(1)
                    .pop()
                    .expect("one requested real P2 graph is returned")
                    .classify(
                        &rawr_import_model::classify::Policy::standard(),
                        &Limits::standard(),
                    )
                    .expect("the real P2 graph classifies")
            };
            Box::leak(Box::new(value))
        };
    }
    CONTRACT.with(|value| *value)
}

pub fn graphs(count: usize) -> Vec<rawr_import_model::api::Graph> {
    let root = std::env::temp_dir().join(format!(
        "rawr-p2-contract-{}-{}",
        std::process::id(),
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).expect("the unique P2 project can be created");
    let project = Project(fs::canonicalize(root).expect("the P2 project is canonical"));
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    (0..count)
        .map(|_| {
            let mut lane = crate::shared::lane();
            request(&project.0, &limits)
                .resolve(&mut lane, &native, &limits)
                .and_then(|resolution| {
                    rawr_import::extract::from_resolution(resolution, &mut lane, &native, &limits)
                })
                .expect("the real P2 facade evidence canonicalizes")
                .into_value()
        })
        .collect()
}

pub fn outcome<'a>(
    contract: &'a rawr_import_model::Contract<rawr_import_model::Classified>,
    root: &str,
    path: &[&str],
) -> rawr_import_model::classify::Outcome<'a> {
    contract
        .outcomes()
        .find(|outcome| {
            outcome.export().root_alias() == root
                && outcome.export().path().eq(path.iter().copied())
        })
        .unwrap_or_else(|| panic!("the real contract retains {root}::{path:?}"))
}

fn request(root: &Path, limits: &Limits) -> Request {
    requested(root, limits, "symbolic-api", &["facade_a", "facade_b"])
}

/// The request of a project that depends on the fixture `name` under each
/// of `aliases`.
pub fn requested(root: &Path, limits: &Limits, name: &str, aliases: &[&str]) -> Request {
    rawr_location::env::isolate_for_tests();
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the P2 environment is sealable");
    let fixture = fixture(name);
    let builder = Request::builder(root, &root.join("target/rawr/cache"), limits)
        .expect("the limits-bound request builder seals")
        .environment(environment)
        .policy(Policy::manifest().seal());
    let builder = aliases.iter().fold(builder, |builder, alias| {
        builder.dependency(
            Dependency::path(alias, &fixture)
                .and_then(|dependency| dependency.package(name))
                .expect("each alias is exact"),
        )
    });
    builder.build().expect("the P2 request seals")
}

fn fixture(name: &str) -> PathBuf {
    fs::canonicalize(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .expect("the immutable P2 fixture exists")
}
