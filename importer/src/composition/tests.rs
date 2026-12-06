use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use rawr_import_model::profile;
use rawr_import_model::profile::Definition as _;

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) struct Root(pub(super) PathBuf);
impl Root {
    pub(super) fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rawr-composition-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("fixture directory");
        fs::create_dir(path.join("cargo-home")).expect("fixture Cargo home");
        Self(fs::canonicalize(path).expect("canonical fixture directory"))
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Api;
impl crate::node::Value for Api {
    const KIND: crate::node::Kind = crate::node::Kind::Api;
    // The current API schema: an action with another is one an older rawr
    // wrote, which the store evicts (#630).
    const SCHEMA: u32 = crate::api::schema::SCHEMA;
    fn encode(&self) -> Result<Box<[u8]>, crate::node::Error> {
        Ok(Box::from(&b"composition-api"[..]))
    }
    fn decode(bytes: &[u8]) -> Result<Self, crate::node::Error> {
        if bytes == b"composition-api" {
            Ok(Self)
        } else {
            Err(crate::node::Error::Codec("fixture API changed"))
        }
    }
}

pub(super) struct Checked;
impl profile::Checked for Checked {
    fn profile_fingerprint(&self) -> [u8; 32] {
        [0x63; 32]
    }
    fn profile_payload(&self) -> &[u8] {
        b"checked-payload"
    }
}

struct Definition(Arc<AtomicUsize>);
impl profile::Definition<Checked> for Definition {
    fn identity(&self) -> profile::Identity {
        profile::Identity::new("rawr.composition.fixture")
    }
    fn version(&self) -> profile::Version {
        profile::Version::new(1)
    }
    fn classify(
        &self,
        _: &rawr_import_model::api::Graph,
        _: &mut profile::contract::Builder<'_>,
    ) -> Result<(), profile::Error> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn demand(
        &self,
        _: &profile::Contract,
        _: &Checked,
        _: &mut profile::demand::Builder<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }
    fn generate(
        &self,
        _: &profile::Demand,
        _: &mut profile::demand::Generator<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }
}
impl profile::trusted::Operations for &Definition {
    fn classify(
        &self,
        graph: &rawr_import_model::api::Graph,
        output: &mut profile::contract::Builder<'_>,
    ) -> Result<(), profile::Error> {
        let _ = (graph, output);
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn demand(
        &self,
        _: profile::trusted::Contract<'_>,
        _: profile::trusted::Checked<'_>,
        _: &mut profile::demand::Builder<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }
    fn generate(
        &self,
        _: profile::trusted::Demand<'_>,
        _: &mut profile::demand::Generator<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }
}

pub(super) fn graph(
    root: &Path,
    calls: &Arc<AtomicUsize>,
    limits: &crate::cargo::Limits,
) -> crate::api::fresh::Fresh {
    graph_with_change(
        root,
        calls,
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
        limits,
    )
}

pub(super) fn graph_with_change(
    root: &Path,
    calls: &Arc<AtomicUsize>,
    changed: Arc<std::sync::atomic::AtomicBool>,
    limits: &crate::cargo::Limits,
) -> crate::api::fresh::Fresh {
    let cargo_home = root.join("cargo-home");
    let context = crate::context::Context::capture(
        root,
        crate::cargo::config::Environment::from_pairs([(
            "CARGO_HOME",
            cargo_home.to_str().expect("Unicode Cargo home"),
        )])
        .expect("environment"),
        "aarch64-apple-darwin",
        limits,
    )
    .expect("context");
    let store = context.open_store().expect("store");
    let recipe = context
        .discover::<Api>(b"composition-api")
        .expect("API recipe");
    let calls = Arc::clone(calls);
    let api = crate::node::Evaluator::new(&store, &crate::metrics::Current)
        .discover(
            &recipe,
            move |_| {
                calls.fetch_add(1, Ordering::Relaxed);
                if changed.load(Ordering::Relaxed) {
                    Ok(Box::from(&b"changed-api-input"[..]))
                } else {
                    Ok(Box::from(&b"owned-api-input"[..]))
                }
            },
            || Ok(Api),
        )
        .expect("API discovery");
    let retained =
        crate::node::read_set::Retention::from_validated(&api, None).expect("API retention");
    let chain = crate::node::Chain::validated_retained(context, &api, retained)
        .expect("retained API chain");
    crate::api::fresh::Fresh::fixture(rawr_import_model::test_fixture::graph(), Some(chain))
}

pub(super) fn snapshot(limits: &crate::cargo::Limits) -> rawr_import_model::surface::Snapshot {
    let mut builder = rawr_import_model::surface::Snapshot::builder(limits);
    builder.entry("/fixture/Cargo.toml").expect("entry");
    builder.file("/fixture/main.rs", b"Pair").expect("source");
    builder.seal().expect("snapshot")
}

pub(super) fn demand(
    contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    source: rawr_import_model::surface::Snapshot,
    limits: &crate::cargo::Limits,
) -> rawr_import_model::Demand<rawr_import_model::Sealed, ()> {
    let identity = contract
        .outcomes()
        .find(|outcome| outcome.representability().is_demandable())
        .expect("demandable outcome")
        .identity()
        .to_identity();
    let mut compiler = contract.compiler((), source, limits).expect("compiler");
    compiler
        .require(
            contract.outcome(&identity).unwrap(),
            rawr_import_model::surface::Origin::checked("/fixture/main.rs", 0, 4).expect("origin"),
        )
        .expect("require");
    compiler.seal().expect("demand")
}

#[test]
fn connected_prefix_reuses_warm_receipts_without_mutable_union_or_source_work() {
    // Every dependency-consistent seeded prefix, including cold and all-hit.
    // Facade-present/generic-absent requires selective eviction and is separate.
    for (has_profile, has_generic, has_facade) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (false, true, true),
        (true, true, true),
    ] {
        let root = Root::new();
        let limits = crate::cargo::Limits::standard();
        let witnesses = Arc::new(AtomicUsize::new(0));
        let profile_calls = Arc::new(AtomicUsize::new(0));
        let definition = Definition(Arc::clone(&profile_calls));
        let policy = rawr_import_model::classify::Policy::standard();
        let seed = graph(&root.0, &witnesses, &limits);
        if has_profile {
            crate::profile::cached::classify(&definition, &seed).expect("seed profile");
        }
        if has_generic {
            let contract = seed
                .classify_evaluated(&policy, &limits)
                .expect("seed generic");
            if has_facade {
                crate::surface::facade::cached::Cached::encode(contract.value())
                    .expect("seed facade");
            }
        } else {
            drop(seed);
        }
        let adapter = profile::trusted::Adapter::trusted(
            &definition,
            definition.identity(),
            definition.version(),
            false,
        );
        let source = snapshot(&limits);
        let source_calls = AtomicUsize::new(0);
        let cold = super::evaluate(
            graph(&root.0, &witnesses, &limits),
            &adapter,
            &policy,
            source,
            &limits,
            |contract, _, _| {
                source_calls.fetch_add(1, Ordering::Relaxed);
                Ok::<_, ()>((demand(contract, source, &limits), Checked))
            },
        )
        .expect("connected initial prefix");
        assert_eq!(
            profile_calls.load(Ordering::Relaxed),
            1,
            "profile computed once across seed and composition"
        );
        assert_eq!(source_calls.load(Ordering::Relaxed), 1);
        let fresh = graph(&root.0, &witnesses, &limits);
        witnesses.store(0, Ordering::Relaxed);
        let warm = super::evaluate(
            fresh,
            &adapter,
            &policy,
            source,
            &limits,
            |contract, _, _| {
                source_calls.fetch_add(1, Ordering::Relaxed);
                Ok::<_, ()>((demand(contract, source, &limits), Checked))
            },
        )
        .expect("connected fresh warm prefix");
        assert_eq!(
            witnesses.load(Ordering::Relaxed),
            0,
            "warm prefix adds no mutable ancestor union"
        );
        assert_eq!(profile_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            source_calls.load(Ordering::Relaxed),
            1,
            "warm checked hit does not compile source"
        );
        assert_eq!(
            cold.contract.value().value().fingerprint(),
            warm.contract.value().value().fingerprint()
        );
        assert_eq!(
            cold.profile.value().rules_digest(),
            warm.profile.value().rules_digest()
        );
        assert_eq!(
            cold.checked.checked_fingerprint(),
            warm.checked.checked_fingerprint()
        );
        assert_eq!(
            cold.checked.checked_payload(),
            warm.checked.checked_payload()
        );
        warm.checked
            .replay_demand((), warm.contract.value().value(), source, &limits)
            .expect("warm symbolic demand replays");
        let mut edit = rawr_import_model::surface::Snapshot::builder(&limits);
        edit.entry("/fixture/Cargo.toml").expect("edited entry");
        edit.file("/fixture/main.rs", b"Pair // edited")
            .expect("edited source");
        let edited_source = edit.seal().expect("edited snapshot");
        let fresh = graph(&root.0, &witnesses, &limits);
        witnesses.store(0, Ordering::Relaxed);
        let edited = super::evaluate(
            fresh,
            &adapter,
            &policy,
            edited_source,
            &limits,
            |contract, _, _| {
                source_calls.fetch_add(1, Ordering::Relaxed);
                Ok::<_, ()>((demand(contract, edited_source, &limits), Checked))
            },
        )
        .expect("Rawr-only edit prefix");
        assert_eq!(
            profile_calls.load(Ordering::Relaxed),
            1,
            "Rawr edit retains profile classification"
        );
        assert_eq!(
            source_calls.load(Ordering::Relaxed),
            2,
            "Rawr edit runs checked source once"
        );
        assert!(
            witnesses.load(Ordering::Relaxed) > 0,
            "actual source miss preserves mutable parent validation"
        );
        assert_eq!(
            edited.contract.value().value().fingerprint(),
            warm.contract.value().value().fingerprint()
        );
        assert_eq!(
            edited.profile.value().rules_digest(),
            warm.profile.value().rules_digest()
        );
        edited
            .checked
            .replay_demand((), edited.contract.value().value(), edited_source, &limits)
            .expect("edited symbolic demand replays");
    }
}
