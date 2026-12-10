//! The cargo request for a program's Rust side, built from the layout
//! rawr-package writes for it ([`rawr_package::rust::Layout`], D1182).

use rawr_import::cargo::config;
use rawr_import::cargo::universe::Catalog;
use rawr_import::cargo::Request;
use rawr_import::extract::Policy;
use rawr_import_model::crate_demand::Demanded;
use rawr_import_vocabulary::limits::Limits;
use rawr_package::rust;

/// Why a program's request could not be built: its Rust side couldn't be
/// laid out, or its layout makes no valid request.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// rawr-package couldn't lay the program's Rust side out.
    #[error(transparent)]
    Layout(#[from] rust::Error),
    /// The layout makes no valid request.
    #[error(transparent)]
    Request(#[from] rawr_import::Error),
}

/// The request for the runner of the program `layout` lays out, resolved
/// in `universe` when one is given. `demand` holds the Rust paths Rawr
/// names below wholesale crate re-exports. The runner links the `rawr`
/// crate and the crate's own dependencies only.
///
/// # Errors
///
/// The request's own refusals: an alias, a path or the cache root it
/// can't take.
pub fn runner(
    layout: &rust::Layout,
    environment: config::Environment,
    universe: Option<Catalog>,
    demand: &[Demanded],
    limits: &Limits,
) -> rawr_import::Result<Request> {
    let mut builder = Request::builder(
        layout.root(),
        &layout.root().join("target/rawr/cache"),
        limits,
    )?
    .environment(environment)
    .profile(layout.profile());
    builder = builder.cargo_authority(layout.cargo_authority());
    for patch in layout.patches().iter().chain(&field_patch(layout)?) {
        builder = builder.patch(patch.source(), patch.name(), patch.directory());
    }
    for dependency in layout.dependencies().iter().chain(layout.crates()) {
        builder = builder.dependency(declared(dependency)?);
    }
    for directory in layout.recorded() {
        builder = builder.record(directory);
    }
    for directory in layout.called() {
        builder = builder.call(directory);
    }
    if let Some(universe) = universe {
        builder = builder.resolution_universe(universe);
    }
    for demanded in demand {
        builder = builder.demand(demanded.path.split("::"), demanded.level);
    }
    builder.policy(Policy::manifest().seal()).build()
}

/// The request that acquires intrinsic facts (D650), with no demand and
/// no runner universe. With no `closure` it declares the program's
/// dependencies, as the probe that finds their library closure; with one
/// it declares exactly that closure.
///
/// # Errors
///
/// The request's own refusals, as [`runner`]'s.
pub fn inventory(
    layout: &rust::Layout,
    environment: config::Environment,
    closure: &[config::Dependency],
    limits: &Limits,
) -> rawr_import::Result<Request> {
    let mut builder = Request::builder(
        layout.root(),
        &layout.root().join("target/rawr/cache"),
        limits,
    )?
    .environment(environment)
    .profile(layout.profile());
    builder = builder.cargo_authority(layout.cargo_authority());
    for patch in layout.patches().iter().chain(&field_patch(layout)?) {
        builder = builder.patch(patch.source(), patch.name(), patch.directory());
    }
    // The probe declares what the program does; the inventory declares
    // its whole library closure, each crate by its own name.
    if closure.is_empty() {
        for dependency in layout.dependencies().iter().chain(layout.crates()) {
            builder = builder.dependency(declared(dependency)?);
        }
    } else {
        for dependency in closure {
            builder = builder.dependency(dependency.clone());
        }
    }
    builder
        .inventory()
        .policy(Policy::manifest().seal())
        .build()
}

/// The `[patch]` of rawr's field crate, which each canonical copy in the
/// build depends on, at rawr's own sources, which the runner names rawr's
/// runtime at too, so the copies and the runtime share one crate
/// (D1194.1).
fn field_patch(layout: &rust::Layout) -> rawr_import::Result<Option<rust::Patch>> {
    if !layout.copied() {
        return Ok(None);
    }
    Ok(layout.field_patch(&rawr_import::host::root()?))
}

/// `dependency` as the request declares it.
fn declared(dependency: &rust::Dependency) -> rawr_import::Result<config::Dependency> {
    let alias = dependency.alias();
    let mut declared = match dependency.source() {
        rust::Source::Path(path) => config::Dependency::path(alias, path)?,
        rust::Source::Registry { version } => config::Dependency::registry(alias, version)?,
        rust::Source::Git {
            url,
            reference,
            version,
        } => {
            let reference = match reference {
                rust::Reference::Branch(name) => config::GitReference::Branch(name.as_str().into()),
                rust::Reference::Tag(name) => config::GitReference::Tag(name.as_str().into()),
                rust::Reference::Rev(name) => config::GitReference::Rev(name.as_str().into()),
                rust::Reference::DefaultBranch => config::GitReference::DefaultBranch,
            };
            let declared = config::Dependency::git(alias, url, reference)?;
            match version {
                Some(version) => declared.git_version(version),
                None => declared,
            }
        }
    };
    if let Some(package) = dependency.package() {
        declared = declared.package(package)?;
    }
    declared.features(dependency.features(), dependency.default_features())
}
