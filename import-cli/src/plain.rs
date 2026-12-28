//! The profile of a program no host serves: its runner links the `rawr`
//! crate and the program's own dependencies, and nothing else. It resolves
//! in the importer's plain universe, and the runner starts the program by
//! calling its `main`.

use rawr_import::cargo::config::Environment;
use rawr_import_model::crate_demand::{Demanded, Level};
use rawr_import_model::profile;
use rawr_import_model::profile::{contract, demand, trusted};

/// Profile operations that select nothing: no evidence, demand or source.
struct Operations;

impl trusted::Operations for Operations {
    fn classify(
        &self,
        _graph: &rawr_import_model::api::Graph,
        _output: &mut contract::Builder<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }

    fn demand(
        &self,
        _contract: trusted::Contract<'_>,
        _checked: trusted::Checked<'_>,
        _output: &mut demand::Builder<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }

    fn generate(
        &self,
        _demand: trusted::Demand<'_>,
        _output: &mut demand::Generator<'_>,
    ) -> Result<(), profile::Error> {
        Ok(())
    }
}

/// The checked program a plain profile binds: the fingerprint of the
/// contract the program was checked against.
struct Checked([u8; 32]);

impl profile::Checked for Checked {
    fn profile_fingerprint(&self) -> [u8; 32] {
        self.0
    }

    fn profile_payload(&self) -> &[u8] {
        &self.0
    }
}

const IDENTITY: &str = "rawr.plain";
const VERSION: u32 = 1;

/// How many rounds this process's checks ran: each reads the dependencies'
/// API once and checks the program against it.
static ROUNDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many rounds this process's checks ran.
pub(crate) fn rounds() -> usize {
    ROUNDS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The plain profile, under [`profile_identity`].
fn adapter(
    facts: Option<&[u8; 32]>,
    instances: &rawr_import_model::record::Record,
) -> trusted::Adapter<Operations> {
    let identity = profile_identity(facts, instances, rawr_package::import::BUILD);
    trusted::Adapter::trusted(
        Operations,
        profile::Identity::new(&identity),
        profile::Version::new(VERSION),
        false,
    )
    .semantic_api()
}

/// The plain profile's identity, which keys each check it caches. A
/// program whose imported calls were proved from intrinsic facts (D650) is
/// checked under those facts too: the union's identity joins the
/// profile's, so a check cached under other facts is never replayed for
/// it. So does `build`, the build of rawr that checks it: another build's
/// lowering may make other native uses, as a generic body's `into()` of a
/// crate's type uses its target's `from` once rawr runs the blanket
/// `Into`, so its check is never replayed either, and no runner it chose
/// starts short of one of this build's uses.
fn profile_identity(
    facts: Option<&[u8; 32]>,
    instances: &rawr_import_model::record::Record,
    build: &str,
) -> String {
    let mut identity = match facts {
        Some(facts) => {
            let hex = facts
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            format!("{IDENTITY}.facts.{hex}")
        }
        None => IDENTITY.to_owned(),
    };
    identity.push_str(".build.");
    identity.push_str(build);
    // A check compiles each instance native code calls a marked generic at
    // (D869): one cached for other instances is never replayed.
    if !instances.instances().is_empty() {
        let key = instances
            .instances()
            .iter()
            .map(|instance| format!("{}\0{}", instance.path, instance.name))
            .collect::<Vec<_>>()
            .join("\n");
        identity.push_str(".instances.");
        identity.push_str(&rawr_package::instances::digest(&key));
    }
    identity
}

/// The profile that adds nothing to the runner, for a program built as
/// `build`: `cargo build` builds it, or `cargo test` (#1653).
#[derive(Clone, Copy, Debug)]
pub struct Plain {
    build: rawr_cli::base::Build,
}

impl Plain {
    /// The profile of a program built as `cargo build` builds it.
    pub const PROGRAM: Self = Self {
        build: rawr_cli::base::Build::Program,
    };

    /// The profile of a program built for its tests, as `cargo test`
    /// builds it: its runner runs them in place of its `main`.
    pub const TEST: Self = Self {
        build: rawr_cli::base::Build::Test,
    };
}

impl crate::Profile for Plain {
    fn build(&self) -> rawr_cli::base::Build {
        self.build
    }

    fn detached(&self) -> Box<dyn crate::Profile + Send> {
        Box::new(Self { build: self.build })
    }

    fn prepare(
        &self,
        target: &rawr_resolve::project::Target,
        mut graph: Option<rawr_package::Graph>,
        revision: rawr_import_model::supervisor::Revision,
        scope: &rawr_import::supervisor::snapshot::attempt::Scope,
        cargo: &mut rawr_import::cargo::Lane,
        mut kept: Option<&mut crate::Kept>,
    ) -> Result<crate::Prepared, crate::Error> {
        crate::again_while_stale(|| {
            prepare(
                self.build,
                target,
                graph.take(),
                revision,
                scope,
                cargo,
                kept.as_deref_mut(),
            )
        })
    }
}

/// Demand every Rust path a failure missed, at `level`. A member missed
/// on a crate type is demanded alone: the lowering's method lookup asks
/// for what else it lacks, as the type's `deref`, and a name no trait in
/// scope declares is E0599, which asks for nothing (D1190).
fn demand_more(
    error: &rawr_package::Error,
    request_demand: &[Demanded],
    level: Level,
    crate_demand: &mut Vec<Demanded>,
    graph: &rawr_package::Graph,
) {
    // Every miss of the failed pass, its own first (#662). A member called
    // on a type that was missed too asks the crate's compiler which trait
    // gives it: only worth asking when another member already makes the
    // next round probe, since the type alone replays the tables it has.
    let misses = error.rust_misses();
    // A type demanded already that the pass still misses is no new type:
    // its member is what the next round can give.
    let missed_type = |owner: &str| {
        misses.iter().any(|(path, ..)| *path == owner)
            && !request_demand.iter().any(|known| *known.path == *owner)
    };
    let probing = misses
        .iter()
        .any(|(_, _, owner)| owner.is_some_and(|owner| !missed_type(owner)));
    for &(path, through_alias, owner) in &misses {
        if owner.is_some_and(missed_type) && !probing {
            continue;
        }
        crate_demand.extend(
            crate::demandable(path, through_alias, request_demand, level, graph)
                .map(|path| Demanded::new(path, level)),
        );
    }
    rawr_import_model::crate_demand::join(crate_demand);
}

/// Keep with the configuration each path of `demand` that `known`, the
/// demand before a check of the prepared bindings missed it, lacked, in
/// `file` ([`rawr_package::Graph::rust_prepared_demand_file`]): what a
/// prepared item's binding names is a function of the crates' API, so
/// every later start with the configuration demands it at once (D1156.4).
fn keep_prepared_demand(file: Option<&std::path::Path>, known: &[Demanded], demand: &[Demanded]) {
    let Some(file) = file else {
        return;
    };
    let fresh = demand
        .iter()
        .filter(|path| !rawr_import_model::crate_demand::covers(known, path))
        .cloned()
        .collect::<Vec<_>>();
    if fresh.is_empty() {
        return;
    }
    let mut kept = rawr_import::crate_demand::load_file(file);
    kept.extend(fresh);
    rawr_import::crate_demand::store_file(file, &kept);
}

/// Record that a program's check depends on proved applications.
fn mark(applied: &std::path::Path) {
    if applied.is_file() {
        return;
    }
    if let Some(parent) = applied.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(applied, b"");
}

/// Why an imported call has no application.
enum Proof {
    /// Rust rejects the call, finds it ambiguous, or the closed rules
    /// cannot decide it.
    Rejected(String),
    /// Acquiring or joining the facts failed.
    Failed(crate::Error),
}

/// The dependency closure's intrinsic entries this preparation proves
/// with, and the aliases the program declares their crates by.
struct Facts {
    entries: Vec<rawr_import::applicability::inventory::Entry>,
    aliases: Vec<(Box<str>, Box<str>)>,
}

/// Each closure crate's entry from the project's inventory store, under the
/// key its native input witness sets before any nightly build. A crate
/// whose entry is absent or stale is acquired on the nightly, and its entry
/// published when the nightly saw the inputs the project's build sees.
fn acquire(
    graph: &rawr_package::Graph,
    cargo: &mut rawr_import::cargo::Lane,
    limits: &rawr_import::cargo::Limits,
    input: &[u8; 32],
    settlement: &mut rawr_import::bindings::Settlement,
    copies: &mut rawr_package::Copies,
) -> Result<Facts, crate::Error> {
    use crate::Error;
    use rawr_import::applicability::{inventory, store};
    use std::path::PathBuf;
    rawr_import::progress::phase("indexing crate items");
    // A crate whose whole closure comes from registries and git commits has
    // a machine-wide key, so its entry lives in rawr's home (D608.4). Any
    // other crate is keyed by its native input witness, the project's view
    // of it, so its entry stays with the project, as its build does, in
    // this rawr's protocol's format there.
    let rawr = copies.rawr_directory_here(graph.entry_package().root());
    let local = rawr_import::bindings::format::project(
        &rawr,
        rawr_import::bindings::format::Kept::Inventories,
    );
    // The entries a union of these exact API inputs was made of: read back
    // with no Cargo or nightly process (D609.6).
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let union = local.join(format!("union-{}.json", hex(input)));
    if let Ok(bytes) = std::fs::read(&union)
        && let Ok((aliases, listed)) =
            serde_json::from_slice::<(Vec<(Box<str>, Box<str>)>, Vec<([u8; 32], PathBuf)>)>(&bytes)
    {
        let entries = listed
            .iter()
            .map(|(key, directory)| store::read(directory, key).map(store::Held::into_entry))
            .collect::<Option<Vec<_>>>();
        if let Some(entries) = entries {
            return Ok(Facts { entries, aliases });
        }
    }
    let mut request = |closure: &[rawr_import::cargo::config::Dependency]| {
        let environment = Environment::capture().map_err(Error::other)?;
        let layout = graph
            .rust_layout(rawr_package::rust::Scope::Declared, copies)
            .map_err(|error| Error::rust(graph, error))?
            .ok_or_else(|| Error::other("the crate has no Rust dependency"))?;
        crate::request::inventory(&layout, environment, closure, limits)
            .map_err(|error| Error::rust(graph, error))
    };
    let probe = request(&[])?;
    let native = probe.pinned_native(limits).map_err(Error::other)?;
    let closure = probe
        .closure(cargo, &native, limits)
        .map_err(Error::cache)?;
    // What the project's last build gave its build scripts, against which
    // an entry whose closure runs one is shared (#403).
    let project = store::Scripts::project(&rawr);
    // Each unit: its entry's key and store, and the witness its capture must
    // agree with before it is published. A unit whose shared closure runs a
    // build script reads rawr's home unless the project's last build gave
    // other outputs than its entry was captured with, and this run's build
    // checks it (`settlement`). Otherwise its entry is the project's, and
    // goes to the home once the build gives the outputs the nightly did.
    let mut promote = std::collections::BTreeMap::new();
    let mut keys = std::collections::BTreeMap::new();
    let mut entries = Vec::new();
    let mut missing = std::collections::BTreeSet::new();
    let mut complete = true;
    for (name, unit, witness) in &closure.units {
        let scripts = closure.scripts.get(unit);
        let (key, directory, shared) = match closure.shared.get(unit) {
            Some(shared) if scripts.is_none() => {
                (store::shared_key(name, shared), closure.home.clone(), true)
            }
            Some(shared) => {
                let packages = scripts.cloned().unwrap_or_default();
                let key = store::shared_key(name, shared);
                if let Some(held) = store::read(&closure.home, &key)
                    && project
                        .as_ref()
                        .is_none_or(|project| held.entry().scripts_agree(&packages, project))
                {
                    settlement.inventory_read(&rawr, &closure.home, &key, &packages, held.entry());
                    keys.insert(unit.clone(), (key, *witness, closure.home.clone(), true));
                    entries.push(held.into_entry());
                    continue;
                }
                promote.insert(unit.clone(), (key, packages));
                (store::key(name, witness), local.clone(), false)
            }
            None => (store::key(name, witness), local.clone(), false),
        };
        match store::read(&directory, &key) {
            Some(held) if shared || held.entry().native().1 == witness => {
                entries.push(held.into_entry());
            }
            _ => {
                missing.insert(key);
            }
        }
        keys.insert(unit.clone(), (key, *witness, directory, shared));
    }
    if !missing.is_empty() {
        let request = request(&closure.dependencies)?;
        let acquired =
            inventory::Acquired::capture(request, cargo, &native, limits).map_err(Error::cache)?;
        entries = acquired.entries(|unit| keys.get(unit).map(|(key, ..)| *key));
        for entry in &entries {
            let (unit, witness) = entry.native();
            // `entries` keyed every entry from `keys`.
            let (_, expected, directory, _) = &keys[unit];
            // The nightly saw the inputs the project's build sees, or the
            // entry stays local to this run.
            let agrees = expected == witness;
            complete &= agrees;
            if missing.contains(entry.key()) && agrees {
                complete &= store::publish(directory, entry).is_ok();
            }
        }
    }
    // A project's entry whose build scripts give this run's build what they
    // gave the nightly goes to rawr's home, for any project whose build
    // agrees, once that build has run.
    for entry in &entries {
        if let Some((key, packages)) = promote.get(entry.native().0)
            && store::read(&closure.home, key).is_none()
        {
            settlement.inventory(&rawr, &closure.home, key, &local, packages, entry);
        }
    }
    if complete {
        let listed = entries
            .iter()
            .filter_map(|entry| {
                let (_, _, directory, _) = keys.get(entry.native().0)?;
                Some((*entry.key(), directory.clone()))
            })
            .collect::<Vec<_>>();
        if listed.len() == entries.len()
            && let Ok(bytes) = serde_json::to_vec(&(&closure.aliases, listed))
        {
            let _ = std::fs::create_dir_all(&local);
            let staging = local.join(format!(".union-{}.{}", hex(input), std::process::id()));
            if std::fs::write(&staging, bytes).is_ok() {
                let _ = std::fs::rename(&staging, &union);
            }
        }
    }
    Ok(Facts {
        entries,
        aliases: closure.aliases,
    })
}

/// Prove one imported call from the dependency closure's intrinsic facts
/// and keep its application. No compiler runs here.
fn prove(
    graph: &rawr_package::Graph,
    facts: &Facts,
    call: &rawr_import_vocabulary::surface::application::Call,
    applications: &mut Vec<rawr_import_vocabulary::surface::application::Application>,
) -> Result<(), Proof> {
    use crate::Error;
    rawr_import::progress::phase("checking crate calls");
    let catalog = rawr_import::applicability::Catalog::stored(&facts.entries, &facts.aliases)
        .map_err(Error::other)
        .map_err(Proof::Failed)?;
    let application = catalog
        .prove_call(call, &graph.rust_edition())
        .map_err(|rejection| Proof::Rejected(rejection.to_string()))?;
    if applications.iter().any(
        |known: &rawr_import_vocabulary::surface::application::Application| {
            known.call().key() == call.key()
        },
    ) {
        return Err(Proof::Failed(Error::other(
            "the check rejected an imported call it was already given",
        )));
    }
    applications.push(application);
    Ok(())
}

/// Expand through rustc each crate derive `error` asks for, keeping each
/// expansion where loading the program reads it beside its item (#593).
/// `basis` is what the run's own resolution built, when it built one.
/// `false` when each is kept already, so loading again can't help.
fn expand(
    graph: &rawr_package::Graph,
    error: &rawr_package::Error,
    basis: Given,
    cargo: &mut rawr_import::cargo::Lane,
    limits: &rawr_import::cargo::Limits,
) -> Result<bool, crate::Error> {
    use rawr_import_vocabulary::expand;
    let project = graph.entry_package().root();
    let pending = error
        .rust_expansions()
        .into_iter()
        .filter(|item| {
            item.derives.iter().any(|(written, resolved)| {
                let kept =
                    std::fs::read_to_string(expand::source_path(project, &item.path, written));
                kept.ok()
                    .as_deref()
                    .and_then(|text| expand::kept(text, &item.text))
                    != Some(expand::Kept::Current(resolved.as_str()))
            })
        })
        .collect::<Vec<_>>();
    if pending.is_empty() {
        return Ok(false);
    }
    keep_expansions(graph, &pending, basis, cargo, limits)?;
    Ok(true)
}

/// Expand again each item of `graph` whose kept expansion is of its text
/// before an edit (#1040), against the basis the last expansion kept, so the
/// edit's expansion changes its source in place. `false` when there is none,
/// or no basis is kept: preparing the program expands it then.
pub fn refresh_expansions(
    graph: &rawr_package::Graph,
    cargo: &mut rawr_import::cargo::Lane,
) -> Result<bool, crate::Error> {
    let stale = graph.stale_expansions();
    if stale.is_empty() {
        return Ok(false);
    }
    let directory = rawr_import_vocabulary::expand::directory(graph.entry_package().root());
    let Some(basis) = rawr_import_vocabulary::expand::Basis::kept(&directory) else {
        return Ok(false);
    };
    keep_expansions(
        graph,
        stale,
        Given::built(basis),
        cargo,
        &graph.rust_limits(),
    )?;
    Ok(true)
}

/// rustc's expansion of each of `items`, in one driver run, kept as its
/// source beside its item, against [`expansion_basis`].
fn keep_expansions(
    graph: &rawr_package::Graph,
    items: &[rawr_import_vocabulary::expand::Item],
    basis: Given,
    cargo: &mut rawr_import::cargo::Lane,
    limits: &rawr_import::cargo::Limits,
) -> Result<(), crate::Error> {
    use crate::Error;
    use rawr_import_vocabulary::expand;
    let project = graph.entry_package().root();
    let directory = expand::directory(project);
    let roots = items
        .iter()
        .flat_map(|item| &item.derives)
        .map(|(_, resolved)| resolved.split("::").next().unwrap_or_default())
        .collect::<Vec<_>>();
    let (basis, native) = expansion_basis(graph, basis, &roots, cargo, limits)?;
    let edition = graph.rust_edition();
    let expanded =
        rawr_import::expand::launch::items(items, &basis, &edition, &directory, &native, limits)
            .map_err(Error::other)?;
    for (item, expanded) in items.iter().zip(&expanded) {
        expand::keep_sources(project, item, &basis, expanded).map_err(Error::other)?;
    }
    Ok(())
}

/// Expand through rustc, in one driver run, every call of a crate's
/// function-like macro `error` asks for, keeping each expansion where
/// loading the program reads it in the call's place (#1125, #2151).
/// `basis` is what the run's own resolution built, when it built one.
/// `false` when each call's expansion is kept already, so checking again
/// can't help.
fn expand_calls(
    graph: &rawr_package::Graph,
    error: &rawr_package::Error,
    basis: Given,
    cargo: &mut rawr_import::cargo::Lane,
    limits: &rawr_import::cargo::Limits,
) -> Result<bool, crate::Error> {
    use rawr_import_vocabulary::expand::call;
    let project = graph.entry_package().root();
    let pending = error
        .rust_macro_calls()
        .into_iter()
        .filter(|called| {
            let kept = std::fs::read_to_string(called.source_path(project));
            kept.ok().as_deref().and_then(call::kept).is_none()
        })
        .collect::<Vec<_>>();
    if pending.is_empty() {
        return Ok(false);
    }
    keep_calls(graph, &pending, basis, cargo, limits)?;
    Ok(true)
}

/// rustc's expansion of each of `calls`, in one driver run, kept where
/// loading the program reads it in the call's place, against
/// [`expansion_basis`].
fn keep_calls(
    graph: &rawr_package::Graph,
    calls: &[rawr_import_vocabulary::expand::call::Call],
    basis: Given,
    cargo: &mut rawr_import::cargo::Lane,
    limits: &rawr_import::cargo::Limits,
) -> Result<(), crate::Error> {
    let roots = calls
        .iter()
        .map(|called| called.path.split("::").next().unwrap_or_default())
        .collect::<Vec<_>>();
    let (basis, native) = expansion_basis(graph, basis, &roots, cargo, limits)?;
    rawr_import::expand::launch::calls(
        calls,
        graph.entry_package().root(),
        &basis,
        &graph.rust_edition(),
        &native,
        limits,
    )
    .map_err(crate::Error::other)
}

/// What a round gives the expansions it asks for: the basis its own build
/// kept, or, when shared bindings answered it, what builds that
/// resolution's harness again once an expansion needs it.
#[derive(Clone, Default)]
struct Given {
    basis: Option<rawr_import_vocabulary::expand::Basis>,
    shared: Option<rawr_import::cargo::Expander>,
}

impl Given {
    fn built(basis: rawr_import_vocabulary::expand::Basis) -> Self {
        Self {
            basis: Some(basis),
            shared: None,
        }
    }
}

/// What rustc's expansions for `graph` run against, with the pinned
/// toolchain that runs them: `basis`'s own, else its shared resolution's,
/// else the one the last expansion kept, each while it names every crate in
/// `roots`, else a resolution's of its own. It is kept for the next
/// expansion.
fn expansion_basis(
    graph: &rawr_package::Graph,
    basis: Given,
    roots: &[&str],
    cargo: &mut rawr_import::cargo::Lane,
    limits: &rawr_import::cargo::Limits,
) -> Result<
    (
        rawr_import_vocabulary::expand::Basis,
        rawr_import::process::Native,
    ),
    crate::Error,
> {
    use crate::Error;
    use rawr_import_vocabulary::expand;
    let directory = expand::directory(graph.entry_package().root());
    let environment = Environment::capture().map_err(Error::other)?;
    let layout = graph
        .rust_layout(
            rawr_package::rust::Scope::Declared,
            &mut rawr_package::Copies::default(),
        )
        .map_err(|error| Error::rust(graph, error))?
        .ok_or_else(|| Error::other("cannot expand a macro in a crate with no Rust dependency"))?;
    let request = crate::request::inventory(&layout, environment, &[], limits)
        .map_err(|error| Error::rust(graph, error))?;
    let native = request.pinned_native(limits).map_err(Error::other)?;
    let names_roots = |basis: &expand::Basis| roots.iter().all(|root| basis.names(root));
    let Given { basis, shared } = basis;
    let shared = || {
        let built = shared?.basis();
        if let Err(error) = &built
            && rawr_import::progress::verbose()
        {
            eprintln!(
                "rawr-import: the shared resolution's harness gave no expansion basis: {error}"
            );
        }
        built.ok()
    };
    let basis = match basis
        .filter(names_roots)
        .or_else(|| shared().filter(names_roots))
        .or_else(|| expand::Basis::kept(&directory).filter(names_roots))
    {
        Some(basis) => basis,
        None => rawr_import::expand::launch::capture(request, cargo, &native, limits)
            .map_err(Error::other)?,
    };
    basis.keep(&directory).map_err(Error::other)?;
    Ok((basis, native))
}

/// Whether a preparation resolves the API its project's last runner was
/// resolved for, which it takes while that runner covers it (#1743).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Resolve {
    /// The last runner's paths with the program's own, when the program
    /// names none it didn't.
    Last,
    /// The program's own paths.
    Own,
}

/// Whether a failed check says native code opened a struct by its fields,
/// as rustc says of one it holds by its handle (D961): a field it lacks or
/// can't see (E0609, E0616), a literal or a pattern of fields it lacks or
/// can't see (E0026, E0063, E0451, E0560).
fn opens_a_handle(failure: &str) -> bool {
    ["E0026", "E0063", "E0451", "E0560", "E0609", "E0616"]
        .iter()
        .any(|code| failure.contains(&format!("error[{code}]")))
}

/// Resolve, extract, check and seal a program's runner with no host profile.
fn prepare(
    build: rawr_cli::base::Build,
    target: &rawr_resolve::project::Target,
    graph: Option<rawr_package::Graph>,
    revision: rawr_import_model::supervisor::Revision,
    scope: &rawr_import::supervisor::snapshot::attempt::Scope,
    cargo: &mut rawr_import::cargo::Lane,
    kept: Option<&mut crate::Kept>,
) -> Result<crate::Prepared, crate::Error> {
    prepare_resolving(
        build,
        target,
        graph,
        revision,
        scope,
        Resolve::Last,
        cargo,
        kept,
    )
}

/// What the rounds of a preparation with no owner keep for each other.
/// A check's rounds read one API again and again: refused prepared items
/// and recorded instances change the program, rarely its API. Made fresh
/// each round, the API graph was built from the store, the facades
/// installed and every unit resolved again, about 80 s of a 230 s round
/// in a large workspace, and no unit resolution was ever reused (#2904).
#[derive(Default)]
struct Held {
    /// The API graph the last round read, and its classification.
    api: rawr_import::api::retained::Kept,
    /// The compiler that checks the program.
    checker: Option<rawr_runtime::Engine>,
    /// The registry its last check installed the facades in, and each
    /// unit's resolution.
    checked: rawr_package::import::Kept,
    /// What each resolution leaves for the next.
    memos: rawr_import::cargo::resolution::Memos,
    /// What the last round made of its program, which a round that loads
    /// the same program takes rather than making it again.
    program: Option<Program>,
    /// What the last seed's scans found in each source's text, which a
    /// round that loads another program takes for each source of the same
    /// text.
    scans: rawr_package::rust::Scans,
}

/// What a round makes of the program it loaded before it plans: its source
/// graph, the snapshot of it with its digest and transport, and the paths
/// its sources name. A refusal, a recorded instance or a new expansion's
/// basis may load the program again, unchanged: about 8 s of each round in
/// a large workspace went to making these again (#2904).
struct Program {
    limits: rawr_import_vocabulary::limits::Limits,
    /// The snapshot, which keeps the source graph it was taken of: a round
    /// whose load is of it takes this program ([`Program::is_of`]), and
    /// each check compares its own load with it in place.
    snapshot: rawr_package::reload::source::Snapshot,
    expected: rawr_import_model::surface::Snapshot,
    transport: rawr_import_model::supervisor::snapshot::Bytes,
    seed: Vec<Demanded>,
}

impl Program {
    /// Make what a round needs of `graph` for `limits`.
    fn of(
        graph: &rawr_package::Graph,
        limits: rawr_import_vocabulary::limits::Limits,
        scans: &mut rawr_package::rust::Scans,
    ) -> Result<Self, crate::Error> {
        let source = std::sync::Arc::new(rawr_package::reload::source::Graph::from_package(graph));
        // Each round's check takes a clone, which shares the files.
        let snapshot = rawr_package::reload::source::Snapshot::of(source);
        let expected = snapshot.imported(&limits).map_err(crate::Error::other)?;
        let transport = snapshot
            .imported_transport(expected, &limits)
            .map_err(crate::Error::other)?;
        Ok(Self {
            limits,
            snapshot,
            expected,
            transport,
            seed: graph.rust_demand_seed_scanned(scans),
        })
    }

    /// Whether `graph`, loaded for `limits`, is the program this was made
    /// of: the same sources with the same texts, the same records carried
    /// and the same expansions' basis.
    fn is_of(
        &self,
        graph: &rawr_package::Graph,
        limits: rawr_import_vocabulary::limits::Limits,
    ) -> bool {
        self.limits == limits && self.snapshot.is_of(graph)
    }
}

/// What one round of a preparation ends with: its runner's request, or
/// the round to prepare again from the program loaded again.
enum Round {
    Prepared(Box<crate::Prepared>),
    /// Prepare again, resolving the API this says.
    Again(Resolve),
}

/// [`prepare`], resolving the API `resolve` says, round after round.
///
/// Each round ends before the next starts: a round's program is dropped
/// first, so a start's rounds hold one round's at a time, not each
/// round's until the last returns. With no owner, the rounds share one
/// [`Held`]: the API graph, the compiler with its installed facades and
/// unit resolutions, the classification and the resolution's memos, as an
/// owner's saves share them. Each is replaced, not added to, when a round
/// reads another API.
#[allow(
    clippy::too_many_arguments,
    reason = "a preparation's target, attempt and owner's loans, with what it resolves"
)]
fn prepare_resolving(
    build: rawr_cli::base::Build,
    target: &rawr_resolve::project::Target,
    mut graph: Option<rawr_package::Graph>,
    revision: rawr_import_model::supervisor::Revision,
    scope: &rawr_import::supervisor::snapshot::attempt::Scope,
    mut resolve: Resolve,
    cargo: &mut rawr_import::cargo::Lane,
    mut kept: Option<&mut crate::Kept>,
) -> Result<crate::Prepared, crate::Error> {
    // The paths the last round resolved the API for, which the next round
    // resolves again while its program names no path they don't cover.
    let mut carried = Vec::new();
    // The tables each round extracted or read, settled once the runner
    // builds: a table an earlier round extracted is read from where it was
    // staged by the rounds after it, and only the round that extracted it
    // can publish it to rawr's home (D609.4).
    let mut settlement = rawr_import::bindings::Settlement::default();
    // What each round leaves the next when no owner keeps it: a round
    // after a refusal or a recorded instance checks against the same API.
    let mut held = Held::default();
    loop {
        let round = prepare_round(
            build,
            target,
            graph.take(),
            revision,
            scope,
            resolve,
            cargo,
            kept.as_deref_mut(),
            &mut held,
            &mut carried,
            &mut settlement,
        )?;
        match round {
            Round::Prepared(prepared) => return Ok(*prepared),
            Round::Again(next) => resolve = next,
        }
    }
}

/// The paths the last round resolved the API for, `carried`, which a
/// round that resolves `resolve` for its program's `seed` and remembered
/// `demand` resolves again: none for the program's own paths, nor when
/// the program names a path they don't cover. A round after one that
/// refused prepared items names fewer paths, those the refused bindings
/// wrote (D1120.4): resolving the last round's again reads the API that
/// round read, where its own paths would probe, read and classify an API
/// a few paths smaller, at each refusal of a cold start.
fn carried_paths(
    mut carried: Vec<Demanded>,
    resolve: Resolve,
    seed: &[Demanded],
    demand: &[Demanded],
) -> Vec<Demanded> {
    let covered = |paths: &[Demanded]| {
        paths
            .iter()
            .all(|path| rawr_import_model::crate_demand::covers(&carried, path))
    };
    if resolve == Resolve::Own || !(covered(seed) && covered(demand)) {
        carried.clear();
    }
    carried
}

/// Says, when verbose, why the start's check runs again: each repeat
/// names its cause in the log (D1156.1, D1156.4).
fn again(reason: impl std::fmt::Display) {
    if rawr_import::progress::verbose() {
        rawr_import::progress::print(format!("rawr: the check runs again: {reason}"));
    }
}

thread_local! {
    /// The parse cells this thread's plain preparations load the program
    /// through, one for each directory, remembering each parse: a round
    /// reads a source an earlier round, or the load before the first,
    /// read from memory rather than from its cell (#1618).
    static CELLS: std::cell::RefCell<Vec<std::rc::Rc<rawr_package::Cells>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Keep `cells`, which the program was first loaded through, for the
/// rounds that load it again through their directory.
pub(crate) fn offer_cells(cells: rawr_package::Cells) {
    CELLS.with_borrow_mut(|kept| {
        kept.retain(|held| held.directory() != cells.directory());
        kept.push(std::rc::Rc::new(cells));
    });
}

/// The parse cells in `directory` this thread's rounds share, remembering
/// each parse.
fn round_cells(directory: std::path::PathBuf) -> std::rc::Rc<rawr_package::Cells> {
    CELLS.with_borrow_mut(|kept| {
        if let Some(held) = kept.iter().find(|held| held.directory() == directory) {
            return std::rc::Rc::clone(held);
        }
        let cells = std::rc::Rc::new(rawr_package::Cells::new(directory).remember());
        kept.push(std::rc::Rc::clone(&cells));
        cells
    })
}

/// One round of [`prepare_resolving`].
#[allow(
    clippy::too_many_arguments,
    reason = "a preparation's target, attempt and owner's loans, with what it resolves"
)]
fn prepare_round(
    build: rawr_cli::base::Build,
    target: &rawr_resolve::project::Target,
    graph: Option<rawr_package::Graph>,
    revision: rawr_import_model::supervisor::Revision,
    scope: &rawr_import::supervisor::snapshot::attempt::Scope,
    resolve: Resolve,
    cargo: &mut rawr_import::cargo::Lane,
    mut kept: Option<&mut crate::Kept>,
    held: &mut Held,
    carried: &mut Vec<Demanded>,
    settlement: &mut rawr_import::bindings::Settlement,
) -> Result<Round, crate::Error> {
    use crate::Error;
    // A round begins where it loads the program, so the load's time is
    // this round's, named as it is.
    rawr_import::progress::begin_round();
    crate::superseded::phase("loading the program")?;
    // The program's parses, read from its cells and remembered: each round's
    // check loads the program again, and a demand changes none of its
    // sources, so no round parses or reads one an earlier round read
    // already (#1618). An owner's cells outlast the preparation, and the
    // program a save loaded through them before it prepared is this
    // preparation's (#1849).
    let cells = match kept.as_deref_mut() {
        Some(kept) => kept.cells(build.cells(target)),
        None => round_cells(build.cells(target)),
    };
    let loaded = kept
        .as_deref_mut()
        .and_then(|kept| kept.take_loaded(&cells));
    let graph = graph.or(loaded);
    // What Cargo answers the load and each round's check, the owner's when
    // one prepares.
    let mut own_answers = rawr_resolve::project::cargo::Answers::new();
    let mut graph = match graph {
        Some(graph) => graph,
        None => {
            let answers = match kept.as_deref_mut() {
                Some(kept) => kept.cargo(),
                None => &mut own_answers,
            };
            rawr_package::Graph::load_with_cells(&build.parser(), target, &cells, answers)
                .map_err(Error::Rawr)?
        }
    };
    // The shadow crate's files as they were last written, the owner's when
    // one prepares: a round writes and reads only those it changes.
    let mut own_copies = rawr_package::Copies::default();
    let project = graph.entry_package().root().to_path_buf();
    // The Rawr directory, resolved once for the owner: each record below
    // is read from it.
    let rawr = match kept.as_deref_mut() {
        Some(kept) => kept.copies(),
        None => &mut own_copies,
    }
    .rawr_directory_here(&project);
    graph.keep_rawr_directory(rawr.clone());
    // The crate functions the program calls that its check would run from
    // source, decided from their signatures: the program is loaded again
    // with their modules from source, so no check finds them by failing
    // (D1156.4).
    if graph.rust_from_source_by_signature(rawr_import::bindings::format::crate_indexes_here) {
        if rawr_import::progress::verbose() {
            rawr_import::progress::print(
                "rawr: the program calls crate functions that run from source; it is loaded \
                 again with their modules, before any check"
                    .to_owned(),
            );
        }
        return Ok(Round::Again(resolve));
    }
    crate::superseded::phase("collecting imports")?;
    let limits = graph.rust_limits();
    // The last round's, when this round loaded the same program; else made
    // of this one, after the last round's is let go.
    let program = match held.program.take() {
        Some(program) if program.is_of(&graph, limits) => program,
        stale => {
            drop(stale);
            Program::of(&graph, limits, &mut held.scans)?
        }
    };
    let program = &*held.program.insert(program);
    let snapshot = &program.snapshot;
    let expected = program.expected;
    let seed = &program.seed;
    // After an install, the instances the last build's check recorded are
    // this check's first guess, which its build confirms or corrects, so
    // the install costs no second build (D869).
    rawr_package::instances::adopt_in(&rawr).map_err(Error::other)?;
    // A program that used proved applications last time keys its check by
    // the identity of every input its API was read from: its dependencies'
    // facts change only with them, so no facts are read for a warm run.
    let applied = rawr_import::bindings::format::project(
        &rawr,
        rawr_import::bindings::format::Kept::Inventories,
    )
    .join("applied");
    let mut inventory = None;
    let mut keyed;
    let mut current_adapter = None;
    let policy = rawr_import_model::classify::Policy::standard();
    let mut crate_demand = rawr_import::crate_demand::load_in(&rawr);
    // What the configuration's prepared bindings demanded past the seed in
    // any project's start, which this one demands from its first round
    // (D1156.4).
    let prepared_demand = graph.rust_prepared_demand_file();
    if let Some(file) = &prepared_demand {
        crate_demand.extend(rawr_import::crate_demand::load_file(file));
        rawr_import_model::crate_demand::join(&mut crate_demand);
    }
    let mut remembered = !crate_demand.is_empty();
    if let Some(out) = std::env::var_os("RAWR_DEMAND_OUT") {
        let text = seed
            .iter()
            .map(|path| rawr_import_model::crate_demand::line(path) + "\n")
            .collect::<String>();
        let _ = std::fs::write(out, text);
    }
    // The last runner, when this program names no path its API wasn't
    // resolved for: its API is resolved again, and its runner kept while
    // it covers the program's native items (#1743).
    // The runner the session runs on, which a save's check asks whether
    // it holds each crate generic use (D1120.2). A start runs on none, so
    // what it runs depends on the program alone, never on the last runner
    // another start built.
    let running = kept.as_deref().and_then(crate::Kept::runner);
    let mut last = crate::runner_demand::load_in(&rawr).filter(|last| {
        resolve == Resolve::Last && last.resolves(seed) && last.resolves(&crate_demand)
    });
    // The last round's paths, while this round's program names none they
    // don't cover.
    let mut carrying = carried_paths(std::mem::take(carried), resolve, seed, &crate_demand);
    // With no round before and no last runner, the paths the last start of
    // this same program resolved beyond its own, so this one reads the API
    // that one did and its keys find what that one kept.
    if resolve == Resolve::Last && last.is_none() && carrying.is_empty() {
        let own = crate::runner_demand::own(&crate_demand, seed);
        carrying = crate::resolved_beyond::load(&rawr, &own);
    }
    // Proof-backed applications of imported calls whose candidate depends
    // on the call's receiver and lexical scope (D650), proved from the
    // dependencies' intrinsic facts, acquired once.
    let mut applications = Vec::new();
    // Whether the check ran again for a new record of native instances.
    let mut instances_retried = false;
    // Whether it ran again for the bodies of marked functions native code
    // names that rawr's copy was written without.
    let mut called_retried = false;
    // Whether it ran again with each marked type's real layout, after a
    // check of a copy that held one by its handle failed (D961).
    let mut layout_retried = false;
    // What the last check recorded of native code's uses.
    let mut uses;
    // The paths the last round resolved the crates' API for.
    let mut resolved = Vec::new();
    // Why the call a check stopped at has no application, when the check
    // tried to prove it in place.
    let mut unproved = None;
    // A cache entry that goes stale while this run uses it is `Error::Stale`,
    // and `Plain::prepare` starts the run again, whose lookup rebuilds it.
    // Whether the round the top of this one began is the loop's first.
    let mut first = true;
    let (demand, profile_contract, cached, native) = loop {
        ROUNDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !std::mem::take(&mut first) {
            rawr_import::progress::begin_round();
        }
        crate::superseded::phase("planning imports")?;
        let mut request_demand = crate_demand.clone();
        request_demand.extend(seed.iter().cloned());
        if let Some(last) = &last {
            request_demand.extend(last.paths().iter().cloned());
        }
        request_demand.extend(carrying.iter().cloned());
        // The record a retry stored names types of its own (D869).
        if instances_retried {
            request_demand.extend(graph.rust_demand_seed());
        }
        rawr_import_model::crate_demand::join(&mut request_demand);
        resolved.clone_from(&request_demand);
        carried.clone_from(&request_demand);
        let environment = Environment::capture().map_err(Error::other)?;
        let universe = rawr_import::cargo::universe::Catalog::plain().map_err(Error::other)?;
        let copies = match kept.as_deref_mut() {
            Some(kept) => kept.copies(),
            None => &mut own_copies,
        };
        let request = graph
            .rust_layout(rawr_package::rust::Scope::Runner, copies)
            .map_err(crate::request::Error::Layout)
            .and_then(|layout| {
                layout
                    .map(|layout| {
                        crate::request::runner(
                            &layout,
                            environment,
                            Some(universe),
                            &request_demand,
                            &limits,
                        )
                    })
                    .transpose()
                    .map_err(crate::request::Error::Request)
            });
        let request = match request {
            Ok(Some(request)) => request,
            Ok(None) => {
                return Err(Error::other(rawr_import::Error::Request {
                    reason: "the crate has no Rust dependency or native module".into(),
                }));
            }
            // The last runner's paths no longer resolve: the program's own.
            // A failure to lay the program out isn't the demand's, so it is
            // reported with the demand kept.
            Err(crate::request::Error::Request(_)) if last.is_some() => {
                again("the last runner's paths no longer resolve");
                last = None;
                continue;
            }
            // Nor do the last round's.
            Err(crate::request::Error::Request(_)) if !carrying.is_empty() => {
                again("the last round's paths no longer resolve");
                carrying.clear();
                continue;
            }
            Err(crate::request::Error::Request(_)) if remembered => {
                again("the remembered demand no longer resolves");
                remembered = false;
                crate_demand.clear();
                rawr_import::crate_demand::store_in(&rawr, &crate_demand);
                if let Some(file) = &prepared_demand {
                    let _ = std::fs::remove_file(file);
                }
                continue;
            }
            Err(error) => return Err(Error::rust(&graph, error)),
        };
        remembered = false;
        // A linked crate whose cell of calls was missing at load stops the
        // build after its check, so the prepared set is computed from the
        // rows it wrote before anything is probed (D1132.1).
        let calls_missing = copies.calls_missing();
        let request = if calls_missing {
            request.calls_missing()
        } else {
            request
        };
        // The instances the last check recorded, read once for the round.
        let mut instances = rawr_package::instances::kept_in(&rawr);
        // A first build whose check records instances the table lacks stops
        // before its probe: its API is read once, after the retry.
        let request = if instances_retried {
            request
        } else {
            request.kept_instances(instances.clone())
        };
        // So does one whose uses have rawr's copy written with other bodies
        // (#1807).
        let request = if called_retried {
            request
        } else {
            let named = rawr_package::called::kept_in(&rawr);
            let opaque = rawr_package::called::opaque_in(&rawr).unwrap_or_default();
            request.kept_bodies(
                named.map_or(rawr_import_model::uses::Bodies::Every, |named| {
                    rawr_import_model::uses::Bodies::Named { named, opaque }
                }),
            )
        };
        // The shared tables' replays the owner kept: a table read for the
        // same demand last round is not read again (#1845).
        let request = match kept.as_deref_mut() {
            Some(kept) => request.kept_tables(kept.api()),
            None => request,
        };
        let memos = match kept.as_deref_mut() {
            Some(kept) => kept.memos(),
            None => &mut held.memos,
        };
        let mut prepared = match request.prepare_cached_in(&limits, scope, cargo, memos) {
            Ok(prepared) => prepared,
            // A copy that holds a marked type by its handle fails where
            // native code began to open the type, as a native child module
            // reading a private field, which only a check of the real
            // layout finds (D961): it is checked again with each type's real
            // layout, once, and that check's record decides the next copy.
            Err(error)
                if !layout_retried
                    && opens_a_handle(&error.to_string())
                    && rawr_package::called::forget_opaque_in(&rawr).map_err(Error::other)? =>
            {
                again("a copy that holds a marked type by its handle failed");
                layout_retried = true;
                continue;
            }
            Err(error) => return Err(Error::import(error)),
        };
        crate::superseded::phase("reading the resolution")?;
        if let Some(kept) = kept.as_deref_mut() {
            prepared.keep_tables(kept.api());
        }
        settlement.absorb(prepared.settlement());
        // The instances native code calls marked generics at, as this check
        // recorded them (D866): a record the shadow crate's table doesn't
        // hold yet is written, and the crate checked again with it (D869).
        let new_instances = match prepared.recorded_instances().map_err(Error::other)? {
            Some(record) => {
                let stored =
                    rawr_package::instances::store_in(&rawr, &record).map_err(Error::other)?;
                if stored {
                    instances = rawr_package::instances::kept_in(&rawr);
                }
                stored && !instances.instances().is_empty() && !instances_retried
            }
            None => false,
        };
        // What native code uses of the marked modules, as the same check
        // recorded it beside the generated crates (D935.3). A marked
        // function native code names gets its trampoline's body: a name
        // the record lacks is kept, and the copy written with its body and
        // checked again, as is the first record (#1807). So is a copy whose
        // types native code holds but never opens changed (D961).
        uses = prepared.recorded_uses().map_err(Error::other)?;
        let new_bodies = match &uses {
            Some(uses) => {
                let used = rawr_package::called::Used {
                    named: uses.named(),
                    opaque: &uses.opaque(),
                };
                rawr_package::called::store_in(&rawr, &used).map_err(Error::other)?
                    && !called_retried
            }
            None => false,
        };
        // The rows of the crates whose cells were missing, kept in their
        // cells, and the program loaded again, so its prepared set is
        // computed from them (D1132.1).
        if let Some(rows) = prepared.recorded_calls() {
            let copies = match kept.as_deref_mut() {
                Some(kept) => kept.copies(),
                None => &mut own_copies,
            };
            let written = copies.keep_calls(rows).map_err(Error::other)?;
            // The launch's block shows the round again as its steps.
            if rawr_import::progress::verbose() {
                rawr_import::progress::print(format!(
                    "rawr: the authoritative build wrote the calls of {written} crates whose cells were missing"
                ));
            }
            return Ok(Round::Again(Resolve::Last));
        }
        if new_instances || new_bodies {
            again(match (new_instances, new_bodies) {
                (true, true) => "the check recorded new instances and bodies",
                (true, false) => "the check recorded new instances",
                _ => "the check recorded new bodies",
            });
            instances_retried |= new_instances;
            called_retried |= new_bodies;
            continue;
        }
        // What a crate derive's expansion runs against: this run's own build.
        // An expansion kept against another build of its macro's crate is
        // retired (#2152): a call's is expanded again in its place, and a
        // derive's once the program, loaded again, asks for it. The
        // program's snapshot holds the basis (#2156), so a new one loads the
        // program again for a snapshot of it.
        let basis = Given {
            basis: prepared.expansion_basis(),
            shared: prepared.expander(),
        };
        if let Some(built) = &basis.basis {
            let retired = rawr_import_vocabulary::expand::kept::retire(&project, built)
                .map_err(Error::other)?;
            if !retired.calls.is_empty() {
                keep_calls(
                    &graph,
                    &retired.calls,
                    Given::built(built.clone()),
                    cargo,
                    &limits,
                )?;
            }
            if retired.basis {
                again("the expansions' basis changed");
                return Ok(Round::Again(Resolve::Last));
            }
        }
        crate::superseded::phase("reading API")?;
        let api = prepared.retain_api(&limits).map_err(Error::import)?;
        let input = api.input_identity();
        keyed = applied.is_file().then_some(input);
        let adapter = &*current_adapter.insert(adapter(keyed.as_ref(), &instances));
        let snapshot = snapshot.clone();
        let warm = rawr_import::composition::resolve_api_semantic(
            api,
            adapter,
            &policy,
            expected,
            &limits,
            |facade| Ok(rawr_package::import::Brand::replay(facade.shared())),
        );
        let warm = match warm {
            Ok(warm) => warm,
            Err(rawr_import::checked::Evaluation::Transform(error)) => return Err(error),
            Err(rawr_import::checked::Evaluation::Cache(error)) => return Err(Error::cache(error)),
        };
        break match warm {
            Ok(warm) => {
                // The graph the next save that changes Rawr source needs,
                // built off the start's path.
                if let Some(kept) = kept.as_deref_mut() {
                    kept.api().keep(warm.graph);
                }
                (warm.demand, warm.profile, warm.checked, warm.native)
            }
            Err(api) => {
                // The graph the owner kept or is building for this API,
                // shared, and kept for the next save (#1822); else the one
                // this preparation's rounds hold (`Held`).
                // The compiler the owner keeps checks the program, so a
                // save lowers again only the sources it changed; else this
                // preparation's own, held across its rounds, so a round
                // lowers again only the sources a proof or a demand
                // changed, and reuses each unit's resolution.
                let (kept_api, (checker, checked, answers), copies) = match kept.as_deref_mut() {
                    Some(kept) => kept.split(build),
                    None => (
                        &mut held.api,
                        (
                            &*held
                                .checker
                                .get_or_insert_with(|| rawr_cli::base::engine(build)),
                            &mut held.checked,
                            &mut own_answers,
                        ),
                        &mut own_copies,
                    ),
                };
                // The crates' indexes are kept in rawr's home (D1120.4),
                // and so is what each source's check found (#2698).
                checked.find_crate_indexes(rawr_import::bindings::format::crate_indexes_here);
                if let Some(checks) = rawr_import::bindings::format::checks_here() {
                    checked.keep_checks_in(checks);
                }
                // The crates' facades a check installed are kept with the
                // project, by the contract they were installed for (#2735).
                checked.keep_installs_in(rawr_import::bindings::format::project(
                    &rawr,
                    rawr_import::bindings::format::Kept::Installs,
                ));
                // So is what its checks lowered and read, which a launch
                // after an edit reuses for what the edit didn't change
                // (#2736).
                checked.keep_lowerings_in(rawr_import::bindings::format::project(
                    &rawr,
                    rawr_import::bindings::format::Kept::Checked,
                ));
                // A crate generic use the session's runner doesn't hold
                // runs from source rather than building another (D1120.2).
                checked.hold_runner(running.clone());
                let api = kept_api.graph(api).map_err(Error::cache)?;
                let classification = kept_api.classification();
                // A crate's items another round, run or project classified
                // are taken from where its records are kept (#271).
                classification.share(settlement.classification());
                // Whether a check of the program ran and passed, rather than
                // the cache replaying an earlier one.
                let mut passed = false;
                let completed = rawr_import::composition::evaluate_api_semantic(
                    api,
                    Some(classification),
                    adapter,
                    &policy,
                    expected,
                    &limits,
                    |contract, _profile, facade| {
                        loop {
                            crate::superseded::phase("checking")?;
                            let snapshot = snapshot.clone();
                            // Async code compiles against the core's future
                            // (D513.3), whose facade the runner installs
                            // too. `rawr run` and `rawr check` read the
                            // program as Cargo builds it: with everything
                            // (D683.4). `rawr test` reads it as `cargo
                            // test` builds it.
                            let parsed = cells.counts().parsed;
                            let lowered = checked.checked_sources();
                            let compiled = rawr_package::Compiler::new(checker)
                                .compile_imported_with_applications(
                                    contract,
                                    facade.shared(),
                                    snapshot,
                                    &applications,
                                    &cells,
                                    checked,
                                    answers,
                                );
                            rawr_import::progress::parsed(cells.counts().parsed - parsed);
                            rawr_import::progress::lowered(checked.checked_sources() - lowered);
                            let error = match compiled {
                                Ok(demand) => {
                                    passed = true;
                                    let checked =
                                        Checked(*demand.contract_fingerprint().as_bytes());
                                    return Ok((demand, checked));
                                }
                                Err(error) => error,
                            };
                            // A check keyed by the crates' facts already
                            // proves each call it needs in place: a proof
                            // changes only the check (#446). The first
                            // proof of an unkeyed check starts it again
                            // under the facts' key, below.
                            let (Some(_), Some(call)) = (keyed, error.rust_application()) else {
                                return Err(Error::Rawr(error));
                            };
                            if inventory.is_none() {
                                inventory = Some(acquire(
                                    &graph, cargo, &limits, &input, settlement, copies,
                                )?);
                            }
                            let facts = inventory
                                .as_ref()
                                .ok_or_else(|| Error::other("the crates' facts were not loaded"))?;
                            if let Err(proof) = prove(&graph, facts, &call, &mut applications) {
                                unproved = Some(proof);
                                return Err(Error::Rawr(error));
                            }
                        }
                    },
                );
                let completed = match completed {
                    // A check that passed read every expansion the program
                    // needs: the others are removed (#2152). A check the
                    // cache replayed read none, so it removes none.
                    Ok(completed) if passed => {
                        crate::superseded::phase("pruning cached expansions")?;
                        rawr_import_vocabulary::expand::kept::prune(&project, checked.named())
                            .map_err(Error::other)?;
                        completed
                    }
                    Ok(completed) => completed,
                    // A round whose prepared bindings missed paths a demand
                    // may give demands them, and refuses their items only
                    // when none is new (D1127.3). One that refused others
                    // beside prepares again, without their bindings.
                    Err(rawr_import::checked::Evaluation::Transform(Error::Rawr(error)))
                        if error.prepared_missed().is_some() =>
                    {
                        // The crate macro calls the same pass found are
                        // expanded with it, never in a round of their own
                        // (D1156.4).
                        expand_calls(&graph, &error, basis.clone(), cargo, &limits)?;
                        let refused = error.prepared_missed().is_some_and(|count| count > 0);
                        if let Some(missed) =
                            crate::new_demand(&error, &request_demand, Level::Headers, &graph)
                        {
                            // The seed demands every prepared item at the
                            // middle level, which reads each one: a miss a
                            // new demand gives is a prepared item the
                            // classification lacked (D1127.3).
                            if std::env::var_os("RAWR_VERBOSE").is_some() {
                                eprintln!(
                                    "rawr-import: a prepared item's path the classification lacked: {missed}"
                                );
                            }
                            if rawr_import::CHECKS {
                                panic!("the classification lacks a prepared item's path: {missed}");
                            }
                            let known = crate_demand.clone();
                            demand_more(
                                &error,
                                &request_demand,
                                Level::Headers,
                                &mut crate_demand,
                                &graph,
                            );
                            rawr_import::crate_demand::store_in(&rawr, &crate_demand);
                            keep_prepared_demand(prepared_demand.as_deref(), &known, &crate_demand);
                            if !refused {
                                again(&error);
                                continue;
                            }
                        } else if !error.refuse_missed() && !refused {
                            return Err(Error::Rawr(error));
                        }
                        again(&error);
                        return Ok(Round::Again(Resolve::Last));
                    }
                    // A round found crate generic instances the program runs
                    // from source (D1120.2): the next loads their modules,
                    // and its API reads the runner's copy that opens them.
                    Err(rawr_import::checked::Evaluation::Transform(Error::Rawr(error)))
                        if error.crate_sources_grew() =>
                    {
                        expand_calls(&graph, &error, basis.clone(), cargo, &limits)?;
                        // What the same pass missed is asked for with what
                        // it grew, never in a round of its own (D1189).
                        if crate::new_demand(&error, &request_demand, Level::Selected, &graph)
                            .is_some()
                        {
                            demand_more(
                                &error,
                                &request_demand,
                                Level::Selected,
                                &mut crate_demand,
                                &graph,
                            );
                            rawr_import::crate_demand::store_in(&rawr, &crate_demand);
                        }
                        again(&error);
                        return Ok(Round::Again(Resolve::Last));
                    }
                    // rustc expands a crate's derive on a program type, and
                    // the expansion is program code (D740): kept beside its
                    // item, the next load reads it.
                    Err(rawr_import::checked::Evaluation::Transform(Error::Rawr(error)))
                        if !error.rust_expansions().is_empty() =>
                    {
                        if !expand(&graph, &error, basis, cargo, &limits)? {
                            return Err(Error::Rawr(error));
                        }
                        again("rustc expanded a crate's derive");
                        return Ok(Round::Again(Resolve::Last));
                    }
                    // So does a crate macro's call in a body (#1125): kept
                    // at the call's text, the next load reads it there. A
                    // macro path the facade may hold once demanded is
                    // demanded first, below, so rustc expands only a call
                    // whose macro is still unknown after that.
                    Err(rawr_import::checked::Evaluation::Transform(Error::Rawr(error)))
                        if !error.rust_macro_calls().is_empty()
                            && crate::new_demand(
                                &error,
                                &request_demand,
                                Level::Selected,
                                &graph,
                            )
                            .is_none() =>
                    {
                        if !expand_calls(&graph, &error, basis, cargo, &limits)? {
                            return Err(Error::Rawr(error));
                        }
                        again("rustc expanded a crate macro's call");
                        return Ok(Round::Again(Resolve::Last));
                    }
                    Err(rawr_import::checked::Evaluation::Transform(Error::Rawr(error)))
                        if error.rust_application().is_some() =>
                    {
                        let proved = match unproved.take() {
                            Some(proof) => Err(proof),
                            None => {
                                let call = error.rust_application().ok_or_else(|| {
                                    Error::other("the failed check names no imported call")
                                })?;
                                if inventory.is_none() {
                                    let copies = match kept.as_deref_mut() {
                                        Some(kept) => kept.copies(),
                                        None => &mut own_copies,
                                    };
                                    inventory = Some(acquire(
                                        &graph, cargo, &limits, &input, settlement, copies,
                                    )?);
                                }
                                let facts = inventory.as_ref().ok_or_else(|| {
                                    Error::other("the crates' facts were not loaded")
                                })?;
                                prove(&graph, facts, &call, &mut applications)
                            }
                        };
                        match proved {
                            Ok(()) => {
                                // The check now depends on proved facts:
                                // the next attempt is keyed by them already,
                                // so the next run replays it (#400).
                                mark(&applied);
                                again("a crate call's application was proved");
                                continue;
                            }
                            Err(Proof::Failed(failure)) => return Err(failure),
                            // An unproved miss of a member the facade lacks
                            // is demanded as before; demanded already, it
                            // is reported as the miss it is.
                            Err(Proof::Rejected(_))
                                if crate::new_demand(
                                    &error,
                                    &request_demand,
                                    Level::Selected,
                                    &graph,
                                )
                                .is_some() =>
                            {
                                again(&error);
                                demand_more(
                                    &error,
                                    &request_demand,
                                    Level::Selected,
                                    &mut crate_demand,
                                    &graph,
                                );
                                rawr_import::crate_demand::store_in(&rawr, &crate_demand);
                                continue;
                            }
                            Err(Proof::Rejected(_)) if error.rust_member_owner().is_some() => {
                                return Err(Error::Rawr(error));
                            }
                            Err(Proof::Rejected(reason)) => {
                                return Err(Error::other(format!(
                                    "{}\n  {reason}",
                                    Error::Rawr(error)
                                )));
                            }
                        }
                    }
                    Err(rawr_import::checked::Evaluation::Transform(Error::Rawr(error)))
                        if crate::new_demand(&error, &request_demand, Level::Selected, &graph)
                            .is_some() =>
                    {
                        again(&error);
                        demand_more(
                            &error,
                            &request_demand,
                            Level::Selected,
                            &mut crate_demand,
                            &graph,
                        );
                        rawr_import::crate_demand::store_in(&rawr, &crate_demand);
                        continue;
                    }
                    Err(rawr_import::checked::Evaluation::Transform(error)) => return Err(error),
                    Err(rawr_import::checked::Evaluation::Cache(error)) => {
                        return Err(Error::cache(error));
                    }
                };
                crate::superseded::phase("finalizing the runner inputs")?;
                let rawr_import::composition::Completed {
                    contract,
                    profile: profile_contract,
                    facade,
                    checked: cached,
                } = completed;
                let brand = rawr_package::import::Brand::replay(facade.shared());
                let demand = cached
                    .replay_demand(brand, contract.value().value(), expected, &limits)
                    .map_err(Error::cache)?;
                let demand = rawr_import::surface::runner::Selection::trusted(
                    demand,
                    true,
                    &facade,
                    contract.value(),
                )
                .map_err(Error::other)?;
                rawr_import::composition::record_resolved(
                    &contract,
                    demand.demand(),
                    adapter,
                    &policy,
                )
                .map_err(Error::other)?;
                (
                    demand,
                    profile_contract,
                    cached,
                    contract.into_native_proof(),
                )
            }
        };
    };
    // Remember whether this program's check depends on proved applications,
    // so its next run keys the check by the facts it then has.
    if demand.demand().application_catalogs().is_empty() {
        let _ = std::fs::remove_file(&applied);
    } else if keyed.is_none() {
        mark(&applied);
    }
    let adapter =
        current_adapter.ok_or_else(|| Error::other("no adapter was prepared for the program"))?;
    let profile =
        rawr_import::composition::profile::prepare_retained(&adapter, &profile_contract, &cached)
            .map_err(Error::cache)?;
    let request = rawr_import::bridge::GenerationRequestKey::retained(
        demand,
        native,
        profile,
        revision,
        rawr_import_generate::VERSION,
    )
    .map_err(Error::cache)?;
    // The last runner, while it covers this program's native items
    // (#1743); else a runner of the program's own demand.
    let request = match &last {
        Some(last) => {
            let request = request.keeping(last.kept());
            // Another runner, for an API resolved for more than the
            // program names: resolve the program's own. A request whose
            // key changed only in identities, as after a settlement sent
            // tables to be extracted again, is the last runner's still.
            if !last.kept().names(&request.build_request_key())
                && !last.kept().serves(&request.meaning())
                && resolved != crate::runner_demand::own(&crate_demand, seed)
            {
                again("the last runner holds more than the program names");
                return Ok(Round::Again(Resolve::Own));
            }
            request
        }
        None => request,
    };
    crate::resolved_beyond::keep(
        &rawr,
        &crate::runner_demand::own(&crate_demand, seed),
        &resolved,
    );
    let native = crate::owner::resident::native_inputs(&project, request.watch());
    // The preparation ends with this round, so its program is the runner's.
    let Program {
        snapshot,
        transport,
        ..
    } = held
        .program
        .take()
        .ok_or_else(|| Error::other("the round's program was let go before it ended"))?;
    let inputs = rawr_package::reload::source::Inputs::from_graph(
        snapshot
            .source()
            .ok_or_else(|| Error::other("the round's snapshot kept no source graph"))?,
    )
    .with_native(&native);
    Ok(Round::Prepared(Box::new(
        crate::Prepared::new(request, transport, project, inputs, &graph, limits)
            .with_base(crate::owner::resident::Base::new(
                snapshot.without_source(),
                &graph,
            ))
            .with_settlement(std::mem::take(settlement))
            .with_uses(uses)
            .with_demand(resolved.into_boxed_slice()),
    )))
}

#[cfg(test)]
mod tests {
    /// Each round loads the program through the cells the first load
    /// offered for its directory, so it reads what they remember rather
    /// than reading each cell again.
    #[test]
    fn each_round_loads_through_the_cells_the_first_load_offered() {
        let directory = std::env::temp_dir().join("rawr-round-cells");
        let other = std::env::temp_dir().join("rawr-round-cells-other");
        super::offer_cells(rawr_package::Cells::new(&directory).remember());
        let first = super::round_cells(directory.clone());
        assert!(std::rc::Rc::ptr_eq(&first, &super::round_cells(directory)));
        let elsewhere = super::round_cells(other.clone());
        assert!(!std::rc::Rc::ptr_eq(&first, &elsewhere));
        assert!(std::rc::Rc::ptr_eq(&elsewhere, &super::round_cells(other)));
    }

    /// A round after one that refused prepared items, whose program names
    /// fewer paths, resolves the last round's again; one whose program
    /// names a path they don't cover, or that resolves the program's own,
    /// resolves its own.
    #[test]
    fn a_round_resolves_the_last_rounds_paths_while_they_cover_its_own() {
        use rawr_import_model::crate_demand::{Demanded, Level};
        let last = vec![
            Demanded::new("iced_core::Point", Level::Headers),
            Demanded::new("iced_core::Size", Level::Selected),
        ];
        let fewer = [Demanded::new("iced_core::Size", Level::Selected)];
        let more = [Demanded::new("iced_core::Vector", Level::Selected)];
        let carried = |resolve, seed: &[Demanded]| {
            super::carried_paths(last.clone(), resolve, seed, &[]).len()
        };
        assert_eq!(carried(super::Resolve::Last, &fewer), 2);
        assert_eq!(carried(super::Resolve::Last, &more), 0);
        assert_eq!(carried(super::Resolve::Own, &fewer), 0);
    }

    /// A check is keyed by the build of rawr that made it, so a start
    /// never replays one another build's lowering made: that check named
    /// iced's `Color::into` where this build's lowering of
    /// `container::background` names `Background::from`, and the runner it
    /// chose started without it.
    #[test]
    fn a_check_is_keyed_by_the_build_of_rawr_that_made_it() {
        let instances = rawr_import_model::record::Record::default();
        let this = super::profile_identity(None, &instances, rawr_package::import::BUILD);
        let other = super::profile_identity(None, &instances, "0000000000000000");
        assert_ne!(this, other);
        assert!(this.contains(rawr_package::import::BUILD), "{this}");
        let facts = super::profile_identity(Some(&[7; 32]), &instances, "0000000000000000");
        assert_ne!(facts, other);
    }
}
