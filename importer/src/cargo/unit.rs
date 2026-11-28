//! Canonical Cargo metadata and command-specific unit graphs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

#[cfg(unix)]
use std::os::unix::ffi::OsStringExt as _;

use semver::VersionReq;
use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use super::config::{self, Selected, Source};
use super::{digest, resolved_file, Digest, Limits, Selection};
use crate::{Error, Result};

#[cfg(feature = "rustc-driver")]
pub(crate) mod reachable;

const HARNESS_PACKAGE: &str = "rawr-resolution-harness";
/// The document a package record error names.
const METADATA_OUTPUT: &str = "`cargo metadata` output";

#[cfg(test)]
std::thread_local! {
    static OWNED_JSON_VALUES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OWNED_LOCK_DOCUMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OWNED_REACHABILITY_NODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Debug)]
pub(crate) struct Metadata {
    limits: Limits,
    canonical: Box<[u8]>,
    root: usize,
    selected: BTreeMap<Box<str>, usize>,
    declared: BTreeMap<Box<str>, usize>,
    aliases: BTreeMap<Box<str>, Box<[Box<str>]>>,
    libraries: BTreeSet<Box<str>>,
    packages: BTreeMap<Arc<str>, Package>,
}

#[derive(Clone, Debug)]
pub(crate) struct BuildGraph {
    _allocation: JsonAllocation,
    canonical: Digest,
    artifacts: Box<[Output]>,
    scripts: Box<[BuildScript]>,
    #[cfg(feature = "rustc-driver")]
    extraction: Box<[Extraction]>,
}

#[derive(serde::Deserialize)]
struct OwnedUnitDocument {
    units: Vec<OwnedUnit>,
    #[serde(rename = "roots")]
    _roots: Vec<usize>,
    #[serde(rename = "version")]
    _version: u32,
}

#[derive(serde::Deserialize)]
struct OwnedUnit {
    pkg_id: String,
    target: OwnedTarget,
    profile: OwnedProfile,
    platform: Option<String>,
    mode: String,
    features: Vec<String>,
    dependencies: Vec<OwnedDependency>,
    #[serde(default)]
    is_std: Option<bool>,
}

#[derive(serde::Deserialize)]
struct OwnedTarget {
    kind: Vec<String>,
    crate_types: Vec<String>,
    name: String,
    src_path: String,
    edition: String,
}

#[derive(serde::Deserialize)]
struct OwnedProfile {
    name: String,
    opt_level: String,
    debuginfo: Value,
    debug_assertions: bool,
    overflow_checks: bool,
}

#[derive(serde::Deserialize)]
struct OwnedDependency {
    index: usize,
    extern_crate_name: Option<String>,
}

struct PreparedOutput {
    unit: usize,
    package_id: String,
    target: PathBuf,
    target_kinds: Vec<String>,
    crate_types: Vec<String>,
    crate_name: String,
    edition: String,
    features: Vec<String>,
    profile: OwnedProfile,
    platform: Option<String>,
    mode: String,
    dependencies: Vec<usize>,
    extraction_dependencies: Option<Vec<OwnedDependency>>,
}

struct PreparedGraph {
    outputs: Vec<PreparedOutput>,
    scripts: Vec<Run>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Run {
    unit: usize,
    package_id: String,
    platform: Option<String>,
    compiler: usize,
    dependencies: Vec<usize>,
}

struct UnitMasks {
    flags: Box<[u8]>,
}

const RETAINED_UNIT: u8 = 1;
const EXTRACTION_UNIT: u8 = 2;

struct FinishedGraph {
    artifacts: Box<[Output]>,
    scripts: Box<[BuildScript]>,
    #[cfg(feature = "rustc-driver")]
    extraction: Box<[Extraction]>,
}

/// One monotonic allocation authority for a complete Cargo equality epoch.
///
/// The private ledger prevents independent metadata/unit proofs from each
/// beginning at an empty budget while an earlier proof is still retained.
#[derive(Debug)]
pub(crate) struct Allocation {
    retained: JsonAllocation,
    limits: Limits,
    epoch: Arc<()>,
    provisional: Option<Arc<()>>,
}

/// One non-forgeable, one-use checkpoint for the fresh provisional resolution
/// phase. It carries identity only; it grants no additional allocation.
pub(super) struct Provisional {
    epoch: Weak<()>,
    scope: Option<Arc<()>>,
    retained: JsonOwnership,
}

/// Exact command bytes moved into their original Cargo allocation epoch.
pub(super) struct Transport(Box<[u8]>);

impl Transport {
    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

/// One non-sysroot compiler artifact required from public Build JSON.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Output {
    package_id: Box<str>,
    target: PathBuf,
    target_kinds: Box<[Box<str>]>,
    crate_types: Box<[Box<str>]>,
    crate_name: Box<str>,
    features: Box<[Box<str>]>,
    artifact_profile: ArtifactProfile,
    platform: Option<Box<str>>,
    mode: Box<str>,
    #[cfg(feature = "rustc-driver")]
    edition: Box<str>,
    #[cfg(feature = "rustc-driver")]
    profile_name: Box<str>,
    #[cfg(feature = "rustc-driver")]
    dependencies: Box<[Arc<str>]>,
    semantic_key: Arc<str>,
}

/// Exact public Cargo compiler-artifact profile projection.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct ArtifactProfile(Box<[u8]>);

/// One exact direct Cargo edge of a selected normal-library unit.
#[cfg(feature = "rustc-driver")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Dependency {
    extern_alias: Option<Box<str>>,
    semantic_key: Arc<str>,
    package_id: Box<str>,
    target: PathBuf,
    target_kinds: Box<[Box<str>]>,
    crate_types: Box<[Box<str>]>,
    crate_name: Box<str>,
    features: Box<[Box<str>]>,
}

/// One exact run-custom-build unit whose execution must appear in Build JSON.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct BuildScript {
    package_id: Box<str>,
    platform: Option<Box<str>>,
    compiler: Arc<str>,
    semantic_key: Arc<str>,
    dependencies: Box<[Arc<str>]>,
}

/// Plan-ready identity retained from one selected normal Build unit.
#[cfg(feature = "rustc-driver")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Extraction {
    semantic_key: Arc<str>,
    aliases: Box<[Box<str>]>,
    package_id: Box<str>,
    package_name: Box<str>,
    package_version: Box<str>,
    package_source: Box<str>,
    target: Box<str>,
    target_kinds: Box<[Box<str>]>,
    crate_types: Box<[Box<str>]>,
    crate_name: Box<str>,
    edition: Box<str>,
    profile: Box<str>,
    mode: Box<str>,
    features: Box<[Box<str>]>,
    dependencies: Box<[Dependency]>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Package {
    id: Arc<str>,
    name: Arc<str>,
    version: Arc<str>,
    manifest: PathBuf,
    root: Arc<Path>,
    source: PackageSource,
    features: Option<Box<[Box<str>]>>,
    /// A path package's pin when it is rawr's canonical copy of a registry
    /// or git package ([`pin`]): its content is the original's, so it is
    /// shared per machine as the original would be (D1126.1).
    pinned: Option<Arc<str>>,
}

/// The file a canonical copy's package directory holds its pin in: the
/// copy's format and the original's checksum or commit (D1126.1).
pub const PIN_FILE: &str = ".rawr-pinned";

/// The pin of the path package at `directory`, rawr's canonical copy of a
/// registry or git package, read once per directory and process: the copy
/// is written once under rawr's home and never changes under its pin.
/// `None` for any other package.
pub(crate) fn pin(directory: &Path) -> Option<Arc<str>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static PINS: OnceLock<Mutex<HashMap<PathBuf, Option<Arc<str>>>>> = OnceLock::new();
    let pins = PINS.get_or_init(Mutex::default);
    if let Some(known) = pins.lock().ok()?.get(directory) {
        return known.clone();
    }
    let read = std::fs::read_to_string(directory.join(PIN_FILE))
        .ok()
        .map(|text| Arc::from(text.trim()))
        .filter(|text: &Arc<str>| !text.is_empty());
    pins.lock()
        .ok()?
        .insert(directory.to_path_buf(), read.clone());
    read
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PackageSource {
    Path {
        cargo_id: Arc<str>,
    },
    Registry {
        cargo_id: Arc<str>,
        checksum: Option<[u8; 32]>,
    },
    Git {
        cargo_id: Arc<str>,
        oid: Arc<str>,
    },
}

impl Package {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn version(&self) -> &str {
        &self.version
    }

    pub(crate) fn manifest(&self) -> &Path {
        &self.manifest
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) const fn source(&self) -> &PackageSource {
        &self.source
    }

    /// Its pin, when it is a canonical copy ([`pin`]).
    pub(crate) fn pinned(&self) -> Option<&str> {
        self.pinned.as_deref()
    }

    pub(super) fn shared_name(&self) -> Arc<str> {
        Arc::clone(&self.name)
    }

    pub(super) fn shared_version(&self) -> Arc<str> {
        Arc::clone(&self.version)
    }

    pub(super) fn shared_root(&self) -> Arc<Path> {
        Arc::clone(&self.root)
    }

    #[cfg(test)]
    pub(crate) fn fixture(
        id: &str,
        name: &str,
        version: &str,
        root: PathBuf,
        source: PackageSource,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            manifest: root.join("Cargo.toml"),
            root: root.into(),
            source,
            features: Some(Box::default()),
            pinned: None,
        }
    }

    /// The fixture as rawr's canonical copy pinned at `pin`.
    #[cfg(test)]
    pub(crate) fn pinned_fixture(mut self, pin: &str) -> Self {
        self.pinned = Some(pin.into());
        self
    }
}

impl PackageSource {
    pub(crate) fn cargo_id(&self) -> &str {
        match self {
            Self::Path { cargo_id }
            | Self::Registry { cargo_id, .. }
            | Self::Git { cargo_id, .. } => cargo_id,
        }
    }

    pub(super) fn shared_universe_source(&self) -> Option<Arc<str>> {
        match self {
            Self::Path { .. } => None,
            Self::Registry { cargo_id, .. } | Self::Git { cargo_id, .. } => {
                Some(Arc::clone(cargo_id))
            }
        }
    }
}

impl Metadata {
    pub(crate) fn workspace_manifests(&self) -> Result<impl Iterator<Item = &Path>> {
        let root = self.root_id()?;
        Ok(self.packages.iter().filter_map(move |(id, package)| {
            (id.as_ref() != root
                && matches!(
                    package.source(),
                    PackageSource::Path { .. } | PackageSource::Git { .. }
                ))
            .then_some(package.manifest())
        }))
    }
    fn package_id(&self, index: usize) -> Result<&str> {
        self.packages
            .keys()
            .nth(index)
            .map(AsRef::as_ref)
            .ok_or_else(|| schema("Cargo metadata", "retained package ordinal is absent"))
    }

    fn root_id(&self) -> Result<&str> {
        self.package_id(self.root)
    }

    /// Each alias this resolution declares, with its package id.
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn declared_packages(&self) -> BTreeMap<&str, &str> {
        self.declared
            .iter()
            .filter_map(|(alias, index)| Some((alias.as_ref(), self.package_id(*index).ok()?)))
            .collect()
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn root_package_id(&self) -> Option<&str> {
        self.root_id().ok()
    }

    #[cfg(feature = "rustc-driver")]
    fn extracts_alias(&self, alias: &str) -> bool {
        self.libraries.contains(alias)
    }

    pub(crate) fn package_identity(&self, package_id: &str) -> Option<(&str, &str, &str)> {
        self.packages.get(package_id).map(|package| {
            (
                package.name.as_ref(),
                package.version.as_ref(),
                package.source.cargo_id(),
            )
        })
    }

    pub(crate) fn package(&self, package_id: &str) -> Option<&Package> {
        self.packages.get(package_id)
    }

    pub(super) fn package_entries(&self) -> impl Iterator<Item = (&Arc<str>, &Package)> {
        self.packages.iter()
    }

    #[cfg(test)]
    pub(crate) fn fixture_packages(packages: impl IntoIterator<Item = Package>) -> Self {
        let packages = packages
            .into_iter()
            .map(|package| (Arc::clone(&package.id), package))
            .collect();
        Self {
            limits: Limits::standard(),
            canonical: Box::default(),
            root: 0,
            selected: BTreeMap::new(),
            declared: BTreeMap::new(),
            aliases: BTreeMap::new(),
            libraries: BTreeSet::new(),
            packages,
        }
    }

    pub(crate) fn bind_lock(
        mut self,
        bytes: &[u8],
        limits: &Limits,
        allocation: &mut Allocation,
    ) -> Result<Self> {
        allocation.require(limits);
        let mut next = allocation.retained;
        // A byte is a conservative upper bound for every TOML-owned node and
        // byte.  Charge the complete DOM before `DocumentMut` can own it.
        next.nodes("Cargo lock TOML nodes", bytes.len())?;
        next.retained_bytes(bytes.len())?;
        let text = std::str::from_utf8(bytes).map_err(|error| Error::Schema {
            document: "Cargo lock",
            reason: error.to_string().into_boxed_str(),
        })?;
        let document = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|error| Error::Schema {
                document: "Cargo lock",
                reason: error.to_string().into_boxed_str(),
            })?;
        #[cfg(test)]
        OWNED_LOCK_DOCUMENTS.with(|owned| owned.set(owned.get().saturating_add(1)));
        let locked = document
            .get("package")
            .and_then(toml_edit::Item::as_array_of_tables)
            .ok_or_else(|| schema("Cargo lock", "package array is absent"))?;
        for package in self.packages.values_mut() {
            let PackageSource::Registry { cargo_id, checksum } = &mut package.source else {
                continue;
            };
            let mut matches = locked.iter().filter(|entry| {
                entry.get("name").and_then(toml_edit::Item::as_str) == Some(package.name.as_ref())
                    && entry.get("version").and_then(toml_edit::Item::as_str)
                        == Some(package.version.as_ref())
                    && entry.get("source").and_then(toml_edit::Item::as_str)
                        == Some(cargo_id.as_ref())
            });
            let entry = matches
                .next()
                .ok_or_else(|| schema("Cargo lock", "registry package authority is absent"))?;
            if matches.next().is_some() {
                return Err(schema(
                    "Cargo lock",
                    "registry package authority is ambiguous",
                ));
            }
            let locked = entry
                .get("checksum")
                .and_then(toml_edit::Item::as_str)
                .ok_or_else(|| schema("Cargo lock", "registry checksum is absent"))?;
            let locked = decode_checksum(locked).ok_or_else(|| {
                schema(
                    "Cargo lock",
                    &format!(
                        "package `{}` has checksum `{locked}`, which is not 64 hexadecimal digits",
                        package.name
                    ),
                )
            })?;
            if checksum.is_some_and(|metadata| metadata != locked) {
                return Err(schema(
                    "Cargo metadata/lock",
                    "registry checksum authorities disagree",
                ));
            }
            *checksum = Some(locked);
        }
        allocation.retained = next;
        Ok(self)
    }

    pub(crate) fn parse(
        bytes: &[u8],
        dependencies: &[Selected],
        limits: &Limits,
        schema_version: u32,
        command_target: &Path,
        epoch: &mut Allocation,
    ) -> Result<Self> {
        Self::parse_observed(
            bytes,
            dependencies,
            limits,
            schema_version,
            command_target,
            command_target,
            epoch,
            None,
        )
        .map(|(metadata, _)| metadata)
    }

    pub(crate) fn parse_versioned(
        bytes: &[u8],
        dependencies: &[Selected],
        limits: &Limits,
        schema_version: u32,
        command_target: &Path,
        epoch: &mut Allocation,
        definition: &super::universe::Definition,
    ) -> Result<(Self, super::universe::MetadataObservation)> {
        let (metadata, observation) = Self::parse_observed(
            bytes,
            dependencies,
            limits,
            schema_version,
            command_target,
            command_target,
            epoch,
            Some(definition),
        )?;
        Ok((
            metadata,
            observation
                .ok_or_else(|| schema("Cargo metadata", "universe observation is absent"))?,
        ))
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn parse_in(
        bytes: &[u8],
        dependencies: &[Selected],
        limits: &Limits,
        schema_version: u32,
        paths: &super::resolution::layout::Cargo,
        epoch: &mut Allocation,
    ) -> Result<Self> {
        Self::parse_observed(
            bytes,
            dependencies,
            limits,
            schema_version,
            paths.target(),
            paths.build(),
            epoch,
            None,
        )
        .map(|(metadata, _)| metadata)
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn parse_versioned_in(
        bytes: &[u8],
        dependencies: &[Selected],
        limits: &Limits,
        schema_version: u32,
        paths: &super::resolution::layout::Cargo,
        epoch: &mut Allocation,
        definition: &super::universe::Definition,
    ) -> Result<(Self, super::universe::MetadataObservation)> {
        let (metadata, observation) = Self::parse_observed(
            bytes,
            dependencies,
            limits,
            schema_version,
            paths.target(),
            paths.build(),
            epoch,
            Some(definition),
        )?;
        Ok((
            metadata,
            observation
                .ok_or_else(|| schema("Cargo metadata", "universe observation is absent"))?,
        ))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one parse optionally produces the authenticated universe observation"
    )]
    fn parse_observed(
        bytes: &[u8],
        dependencies: &[Selected],
        limits: &Limits,
        schema_version: u32,
        command_target: &Path,
        command_build: &Path,
        epoch: &mut Allocation,
        definition: Option<&super::universe::Definition>,
    ) -> Result<(Self, Option<super::universe::MetadataObservation>)> {
        epoch.require(limits);
        let mut allocation = preflight_from("Cargo metadata", bytes, limits, epoch.retained)?;
        let value = parse_owned_json("Cargo metadata", bytes)?;
        let document_ownership = JsonOwnership::tree(&value)?;
        let object = value
            .as_object()
            .ok_or_else(|| schema("Cargo metadata", "root is not an object"))?;
        exact_schema(object, "Cargo metadata", schema_version)?;
        for key in [
            "packages",
            "workspace_members",
            "workspace_default_members",
            "resolve",
            "workspace_root",
            "target_directory",
            "build_directory",
            "version",
            "metadata",
        ] {
            if !object.contains_key(key) {
                return Err(schema("Cargo metadata", &format!("missing `{key}`")));
            }
        }
        validate_command_directory_pair(object, command_target, command_build)?;

        let packages = array(object, "packages", "Cargo metadata")?;
        let resolve = object
            .get("resolve")
            .and_then(Value::as_object)
            .ok_or_else(|| schema("Cargo metadata", "missing resolved graph"))?;
        let root_value = string(resolve, "root", "Cargo metadata")?;
        let root_package = packages
            .iter()
            .find(|package| value_string(package, "id") == Some(root_value))
            .ok_or_else(|| schema("Cargo metadata", "resolved root package is absent"))?;
        if value_string(root_package, "name") != Some(HARNESS_PACKAGE) {
            return Err(schema(
                "Cargo metadata",
                "resolved root is not the Rawr-owned harness",
            ));
        }

        let declarations = root_package
            .get("dependencies")
            .and_then(Value::as_array)
            .ok_or_else(|| schema("Cargo metadata", "root dependency declarations are absent"))?;
        allocation.nodes(
            "Cargo metadata dependency group nodes",
            dependencies.len().saturating_mul(2),
        )?;
        let mut groups = Vec::<Vec<&Selected>>::new();
        groups
            .try_reserve_exact(dependencies.len())
            .map_err(|source| Error::Allocation {
                operation: "Cargo metadata",
                source,
            })?;
        for dependency in dependencies {
            match groups
                .iter_mut()
                .find(|group| group[0].shares_cargo_unit(dependency))
            {
                Some(group) => {
                    group.try_reserve(1).map_err(|source| Error::Allocation {
                        operation: "Cargo metadata",
                        source,
                    })?;
                    group.push(dependency);
                }
                None => {
                    let mut group = Vec::new();
                    group
                        .try_reserve_exact(1)
                        .map_err(|source| Error::Allocation {
                            operation: "Cargo metadata",
                            source,
                        })?;
                    group.push(dependency);
                    groups.push(group);
                }
            }
        }
        if declarations.len() != groups.len() {
            return Err(Error::ResolutionDrift {
                command: "metadata",
                field: "selected dependency declarations",
            });
        }
        let nodes = array(resolve, "nodes", "Cargo metadata")?;
        nodes.iter().try_fold(0_usize, |edges, node| {
            let dependencies = node
                .get("deps")
                .and_then(Value::as_array)
                .ok_or_else(|| schema("Cargo metadata", "resolve-node dependencies are absent"))?;
            Ok::<_, Error>(edges.saturating_add(dependencies.len()))
        })?;
        let root_node = nodes
            .iter()
            .find(|node| value_string(node, "id") == Some(root_value))
            .ok_or_else(|| schema("Cargo metadata", "resolved root node is absent"))?;
        let node_dependencies = root_node
            .get("deps")
            .and_then(Value::as_array)
            .ok_or_else(|| schema("Cargo metadata", "root resolved dependencies are absent"))?;
        if node_dependencies.len() != groups.len() {
            return Err(Error::ResolutionDrift {
                command: "metadata",
                field: "selected resolved dependencies",
            });
        }

        // Validate source selection against the original command document,
        // before canonicalization changes any spelling or array order.
        for group in &groups {
            let dependency = group[0];
            validate_declaration(dependency, declarations, &mut allocation)?;
            let mut matches = node_dependencies
                .iter()
                .filter(|candidate| value_string(candidate, "name") == Some(dependency.alias()));
            let resolved = matches.next().ok_or(Error::ResolutionDrift {
                command: "metadata",
                field: "dependency alias resolution",
            })?;
            if matches.next().is_some() {
                return Err(Error::ResolutionDrift {
                    command: "metadata",
                    field: "dependency alias resolution",
                });
            }
            let package_id = resolved
                .get("pkg")
                .and_then(Value::as_str)
                .ok_or_else(|| schema("Cargo metadata", "resolved dependency lacks package ID"))?;
            let package = packages
                .iter()
                .find(|package| value_string(package, "id") == Some(package_id))
                .ok_or_else(|| schema("Cargo metadata", "selected package is absent"))?;
            validate_package(dependency, package)?;
            for dependency in group {
                validate_package(dependency, package)?;
            }
        }

        let mut document = Budgeted::from_retained(value, document_ownership);
        let canonical = canonical_metadata_bytes_budgeted(&mut document, &mut allocation)?;
        let (canonical, _) = canonical.into_parts();
        let records =
            compact_metadata_packages(&mut document, definition.is_some(), &mut allocation)?;
        let object = document
            .value()
            .as_object()
            .ok_or_else(|| schema("Cargo metadata", "root is not an object"))?;
        let packages = array(object, "packages", "Cargo metadata")?;
        let resolve = object
            .get("resolve")
            .and_then(Value::as_object)
            .ok_or_else(|| schema("Cargo metadata", "missing resolved graph"))?;
        let root_value = string(resolve, "root", "Cargo metadata")?;
        let nodes = array(resolve, "nodes", "Cargo metadata")?;
        let root_node = nodes
            .iter()
            .find(|node| value_string(node, "id") == Some(root_value))
            .ok_or_else(|| schema("Cargo metadata", "resolved root node is absent"))?;
        let node_dependencies = root_node
            .get("deps")
            .and_then(Value::as_array)
            .ok_or_else(|| schema("Cargo metadata", "root resolved dependencies are absent"))?;

        let mut selected = BTreeMap::new();
        let mut declared = BTreeMap::new();
        let mut aliases = BTreeMap::new();
        let library_count = dependencies
            .iter()
            .filter(|dependency| dependency.roles().contains(config::Role::Library))
            .count();
        allocation.member_nodes("Cargo metadata library nodes", library_count)?;
        let mut libraries = BTreeSet::new();
        for dependency in dependencies
            .iter()
            .filter(|dependency| dependency.roles().contains(config::Role::Library))
        {
            allocation.retained_string(
                "Cargo metadata retained string bytes",
                dependency.alias().len(),
            )?;
            libraries.insert(Box::<str>::from(dependency.alias()));
        }
        allocation.member_nodes("Cargo metadata package-map nodes", packages.len())?;
        let mut all_packages = BTreeMap::new();
        for package in packages {
            let (package_id, package) = parse_package_budgeted(package, &mut allocation)?;
            if all_packages.insert(package_id, package).is_some() {
                return Err(schema("Cargo metadata", "duplicate Cargo PackageId"));
            }
        }
        if all_packages.len() != packages.len() {
            return Err(schema("Cargo metadata", "duplicate Cargo PackageId"));
        }
        for node in nodes {
            let package_id = value_string(node, "id")
                .ok_or_else(|| schema("Cargo metadata", "resolve-node package ID is absent"))?;
            let feature_values = node
                .get("features")
                .and_then(Value::as_array)
                .ok_or_else(|| schema("Cargo metadata", "resolved features are absent"))?;
            allocation.nodes("Cargo metadata feature nodes", feature_values.len())?;
            let mut features = Vec::new();
            features
                .try_reserve_exact(feature_values.len())
                .map_err(|source| Error::Allocation {
                    operation: "Cargo metadata",
                    source,
                })?;
            for feature in feature_values {
                let feature = feature
                    .as_str()
                    .ok_or_else(|| schema("Cargo metadata", "resolved feature is not a string"))?;
                allocation
                    .retained_string("Cargo metadata retained string bytes", feature.len())?;
                features.push(Box::from(feature));
            }
            features.sort_unstable();
            if features.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(schema("Cargo metadata", "duplicate resolved feature"));
            }
            let package = all_packages
                .get_mut(package_id)
                .ok_or_else(|| schema("Cargo metadata", "resolve-node package is absent"))?;
            if package
                .features
                .replace(features.into_boxed_slice())
                .is_some()
            {
                return Err(schema("Cargo metadata", "duplicate resolve-node PackageId"));
            }
        }
        if all_packages
            .values()
            .any(|package| package.features.is_none())
        {
            return Err(schema("Cargo metadata", "resolve-node PackageId is absent"));
        }
        let root = all_packages
            .keys()
            .position(|package_id| package_id.as_ref() == root_value)
            .ok_or_else(|| schema("Cargo metadata", "retained root package is absent"))?;
        for group in groups {
            let dependency = group[0];
            let mut matches = node_dependencies
                .iter()
                .filter(|candidate| value_string(candidate, "name") == Some(dependency.alias()));
            let Some(resolved) = matches.next() else {
                return Err(Error::ResolutionDrift {
                    command: "metadata",
                    field: "dependency alias resolution",
                });
            };
            if matches.next().is_some() {
                return Err(Error::ResolutionDrift {
                    command: "metadata",
                    field: "dependency alias resolution",
                });
            }
            let package_id = resolved
                .get("pkg")
                .and_then(Value::as_str)
                .ok_or_else(|| schema("Cargo metadata", "resolved dependency lacks package ID"))?;
            if all_packages
                .get(package_id)
                .is_none_or(|package| package.features.is_none())
            {
                return Err(schema("Cargo metadata", "selected resolve node is absent"));
            }
            let package_ordinal = all_packages
                .keys()
                .position(|candidate| candidate.as_ref() == package_id)
                .ok_or_else(|| schema("Cargo metadata", "selected package ordinal is absent"))?;
            if declared
                .insert(
                    {
                        allocation.member_nodes("Cargo metadata declared-map nodes", 1)?;
                        allocation.retained_string(
                            "Cargo metadata retained string bytes",
                            dependency.alias().len(),
                        )?;
                        dependency.alias().into()
                    },
                    package_ordinal,
                )
                .is_some()
            {
                return Err(schema("Cargo metadata", "duplicate declared alias"));
            }
            allocation.nodes("Cargo metadata alias-group nodes", group.len())?;
            let mut group_aliases = Vec::new();
            group_aliases
                .try_reserve_exact(group.len())
                .map_err(|source| Error::Allocation {
                    operation: "Cargo metadata",
                    source,
                })?;
            for selected_dependency in group {
                allocation.member_nodes("Cargo metadata selected-map nodes", 1)?;
                allocation.retained_string(
                    "Cargo metadata retained string bytes",
                    selected_dependency.alias().len(),
                )?;
                if selected
                    .insert(selected_dependency.alias().into(), package_ordinal)
                    .is_some()
                {
                    return Err(schema("Cargo metadata", "duplicate selected alias"));
                }
                allocation.retained_string(
                    "Cargo metadata retained string bytes",
                    selected_dependency.alias().len(),
                )?;
                group_aliases.push(selected_dependency.alias().into());
            }
            allocation.member_nodes("Cargo metadata alias-map nodes", 1)?;
            allocation.retained_string(
                "Cargo metadata retained string bytes",
                dependency.alias().len(),
            )?;
            aliases.insert(dependency.alias().into(), group_aliases.into_boxed_slice());
        }

        let parsed = Self {
            limits: *limits,
            canonical,
            root,
            selected,
            declared,
            aliases,
            libraries,
            packages: all_packages,
        };
        let observation = match definition {
            Some(definition) => Some(definition.observe_metadata_records(
                document,
                records.ok_or_else(|| {
                    schema("Cargo metadata", "complete package records are absent")
                })?,
                Some(&parsed),
                limits,
                &mut allocation,
            )?),
            None => {
                document.drop_from(&mut allocation)?;
                None
            }
        };
        epoch.retained = allocation;
        Ok((parsed, observation))
    }

    pub(crate) fn selections(
        &self,
        dependencies: &[Selected],
        epoch: &mut Allocation,
    ) -> Result<Box<[Selection]>> {
        epoch.require(&self.limits);
        let mut allocation = epoch.retained;
        allocation.nodes("Cargo selection nodes", dependencies.len())?;
        let mut selections = Vec::new();
        selections
            .try_reserve_exact(dependencies.len())
            .map_err(|source| Error::Allocation {
                operation: "Cargo metadata",
                source,
            })?;
        for dependency in dependencies {
            let package_id = self
                .selected
                .get(dependency.alias())
                .ok_or_else(|| schema("Cargo metadata", "selected alias proof is absent"))?;
            let package_id = self.package_id(*package_id)?;
            allocation.retained_string("Cargo selection string bytes", dependency.alias().len())?;
            allocation.retained_string("Cargo selection string bytes", package_id.len())?;
            selections.push(Selection {
                alias: dependency.alias().into(),
                package_id: package_id.into(),
                roles: dependency.roles(),
            });
        }
        epoch.retained = allocation;
        Ok(selections.into_boxed_slice())
    }

    pub(crate) fn digest(&self) -> Digest {
        digest(&self.canonical)
    }
}

impl BuildGraph {
    #[allow(
        clippy::too_many_arguments,
        reason = "unit-graph parsing binds every pinned Cargo command authority in one step"
    )]
    pub(crate) fn parse(
        bytes: &[u8],
        metadata: &Metadata,
        limits: &Limits,
        schema_version: u32,
        no_build_std: config::NoBuildStd,
        profile: &str,
        selected_target: &str,
        epoch: &mut Allocation,
    ) -> Result<Self> {
        Self::parse_observed(
            bytes,
            metadata,
            limits,
            schema_version,
            no_build_std,
            profile,
            selected_target,
            epoch,
            None,
        )
        .map(|(graph, _)| graph)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one unit parse completes both Cargo and universe proof observations"
    )]
    pub(crate) fn parse_versioned(
        bytes: &[u8],
        metadata: &Metadata,
        limits: &Limits,
        schema_version: u32,
        no_build_std: config::NoBuildStd,
        profile: &str,
        selected_target: &str,
        epoch: &mut Allocation,
        definition: &super::universe::Definition,
        observation: super::universe::MetadataObservation,
    ) -> Result<(
        Self,
        super::universe::MetadataProof,
        super::universe::UnitProof,
    )> {
        let (graph, proofs) = Self::parse_observed(
            bytes,
            metadata,
            limits,
            schema_version,
            no_build_std,
            profile,
            selected_target,
            epoch,
            Some((definition, observation)),
        )?;
        let (metadata, unit) =
            proofs.ok_or_else(|| schema("Cargo unit graph", "universe proofs are absent"))?;
        Ok((graph, metadata, unit))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the unit parser retains one cumulative authority and optional universe join"
    )]
    fn parse_observed(
        bytes: &[u8],
        metadata: &Metadata,
        limits: &Limits,
        schema_version: u32,
        no_build_std: config::NoBuildStd,
        profile: &str,
        selected_target: &str,
        epoch: &mut Allocation,
        universe: Option<(
            &super::universe::Definition,
            super::universe::MetadataObservation,
        )>,
    ) -> Result<(
        Self,
        Option<(super::universe::MetadataProof, super::universe::UnitProof)>,
    )> {
        #[cfg(not(feature = "rustc-driver"))]
        let _ = selected_target;
        epoch.require(limits);
        let mut allocation = preflight_from("Cargo unit graph", bytes, limits, epoch.retained)?;
        let value = parse_owned_json("Cargo unit graph", bytes)?;
        let document_ownership = JsonOwnership::tree(&value)?;
        let object = value
            .as_object()
            .ok_or_else(|| schema("Cargo unit graph", "root is not an object"))?;
        exact_schema(object, "Cargo unit graph", schema_version)?;
        let units = array(object, "units", "Cargo unit graph")?;
        let roots = array(object, "roots", "Cargo unit graph")?;
        if roots.is_empty() {
            return Err(schema("Cargo unit graph", "has no command roots"));
        }

        let mut edges = 0_usize;
        for unit in units {
            let _ = is_std(unit, no_build_std)?;
            let dependencies = unit
                .get("dependencies")
                .and_then(Value::as_array)
                .ok_or_else(|| schema("Cargo unit graph", "unit dependencies are absent"))?;
            edges = edges.saturating_add(dependencies.len());
            for dependency in dependencies {
                let index = dependency
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|index| usize::try_from(index).ok())
                    .ok_or_else(|| schema("Cargo unit graph", "dependency index is invalid"))?;
                if index >= units.len() {
                    return Err(schema(
                        "Cargo unit graph",
                        "dependency index is out of range",
                    ));
                }
            }
        }

        // The metadata observation exists only to authenticate the protected
        // metadata/unit cohort. Consume that proof before retaining the
        // ordinary BuildGraph fanout so the same epoch never overlaps two
        // independent representations whose authority join is already done.
        let proofs = universe
            .map(|(definition, observation)| {
                definition.authenticate_value(&value, observation, limits, &mut allocation)
            })
            .transpose()?;

        let validation_start = allocation.retained_ownership();
        let mut selected = BTreeMap::new();
        #[cfg(feature = "rustc-driver")]
        let mut extraction_indices = BTreeMap::<&str, usize>::new();
        #[cfg(not(feature = "rustc-driver"))]
        let extraction_indices = BTreeMap::<&str, usize>::new();
        for root in roots {
            let mut root_selected = BTreeMap::<&str, BTreeSet<usize>>::new();
            let index = root
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .filter(|index| *index < units.len())
                .ok_or_else(|| schema("Cargo unit graph", "root index is out of range"))?;
            let unit = &units[index];
            if value_string(unit, "pkg_id") != Some(metadata.root_id()?) {
                return Err(schema(
                    "Cargo unit graph",
                    "root unit package is not the harness",
                ));
            }
            let mode = value_string(unit, "mode")
                .ok_or_else(|| schema("Cargo unit graph", "root unit mode is absent"))?;
            if !["build", "check", "run-custom-build"].contains(&mode) {
                return Err(Error::ResolutionDrift {
                    command: "build",
                    field: "root unit mode",
                });
            }
            validate_profile(unit, profile, "build")?;
            let dependencies = unit
                .get("dependencies")
                .and_then(Value::as_array)
                .ok_or_else(|| schema("Cargo unit graph", "root dependencies are absent"))?;
            for dependency in dependencies {
                let Some(alias) = dependency.get("extern_crate_name").and_then(Value::as_str)
                else {
                    continue;
                };
                let Some(expected_package) = metadata.declared.get(alias) else {
                    return Err(Error::ResolutionDrift {
                        command: "build",
                        field: "unexpected root unit dependency",
                    });
                };
                let expected_package = metadata.package_id(*expected_package)?;
                let selected_aliases = metadata
                    .aliases
                    .get(alias)
                    .ok_or_else(|| schema("Cargo metadata", "declared alias map is absent"))?;
                let index = dependency
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|index| usize::try_from(index).ok())
                    .ok_or_else(|| schema("Cargo unit graph", "dependency index is invalid"))?;
                let target = &units[index];
                if value_string(target, "pkg_id") != Some(expected_package) {
                    return Err(Error::ResolutionDrift {
                        command: "build",
                        field: "selected package unit identity",
                    });
                }
                let kinds = target
                    .get("target")
                    .and_then(|target| target.get("kind"))
                    .and_then(Value::as_array)
                    .ok_or_else(|| schema("Cargo unit graph", "selected target kind is absent"))?;
                // A proc macro is a host unit Cargo builds as a dylib: its
                // macros expand in rustc, and it has no API to extract. A
                // `cdylib` or `staticlib` gets no `--extern` from Cargo, so
                // no Rust code names it.
                let kind = Library::of(kinds);
                if kind == Library::Dylib {
                    return Err(Error::Request {
                        reason: format!(
                            "the dependency `{alias}` is a `dylib` library, which rawr \
                             doesn't build against yet; give it an `rlib` crate type"
                        )
                        .into_boxed_str(),
                    });
                }
                validate_profile(target, profile, "build")?;
                let expected_features = metadata
                    .packages
                    .get(expected_package)
                    .and_then(|package| package.features.as_deref())
                    .ok_or_else(|| schema("Cargo metadata", "selected feature proof is absent"))?;
                let feature_values = target
                    .get("features")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        schema("Cargo unit graph", "selected unit features are absent")
                    })?;
                validate_unit_features(feature_values, expected_features, &mut allocation)?;
                for selected_alias in selected_aliases {
                    if !root_selected.contains_key(selected_alias.as_ref()) {
                        allocation.member_nodes("Cargo unit root-selected map nodes", 1)?;
                    }
                    allocation.nodes("Cargo unit root-selected set nodes", 1)?;
                    if !root_selected
                        .entry(selected_alias)
                        .or_default()
                        .insert(index)
                    {
                        return Err(Error::ResolutionDrift {
                            command: "build",
                            field: "duplicate root unit dependency",
                        });
                    }
                    #[cfg(feature = "rustc-driver")]
                    if kind == Library::Rust && metadata.extracts_alias(selected_alias) {
                        match extraction_indices.get(selected_alias.as_ref()) {
                            Some(previous) if *previous != index => {
                                return Err(Error::ResolutionDrift {
                                    command: "build",
                                    field: "ambiguous selected extraction unit",
                                });
                            }
                            Some(_) => {}
                            None => {
                                allocation.member_nodes("Cargo unit extraction-index nodes", 1)?;
                                extraction_indices.insert(selected_alias, index);
                            }
                        }
                    }
                }
            }
            for alias in root_selected.into_keys() {
                let package = metadata
                    .selected
                    .get(alias)
                    .ok_or_else(|| schema("Cargo metadata", "selected alias proof is absent"))?;
                let package = metadata.package_id(*package)?;
                allocation.member_nodes("Cargo unit selected-map nodes", 1)?;
                if selected
                    .insert(alias, package)
                    .is_some_and(|previous| previous != package)
                {
                    return Err(Error::ResolutionDrift {
                        command: "build",
                        field: "conflicting root unit dependency",
                    });
                }
            }
        }
        // Rawr's own crate is a build dependency of the harness, which has
        // no build script, so the graph has no unit of it (D609.2).
        let unbuilt = usize::from(
            metadata
                .selected
                .contains_key(super::config::INTERNAL_ALIAS)
                && !selected.contains_key(super::config::INTERNAL_ALIAS),
        );
        if selected.len() + unbuilt != metadata.selected.len() {
            return Err(Error::ResolutionDrift {
                command: "build",
                field: "complete selected unit set",
            });
        }
        let validation_ownership = allocation
            .retained_ownership()
            .checked_sub(validation_start)?;

        let canonical =
            canonical_unit_digest_budgeted(&value, no_build_std, &mut allocation, limits)?;
        let digests = unit_key_digests(&value, no_build_std, &mut allocation, limits)?;
        let masks = unit_masks(&value, &extraction_indices, no_build_std, &mut allocation)?;
        let document =
            serde_json::from_value::<OwnedUnitDocument>(value).map_err(|error| Error::Schema {
                document: "Cargo unit graph",
                reason: error.to_string().into_boxed_str(),
            })?;
        // The prepared script vector reserves one slot per document unit.
        // Admit the newly retained compiler index before allocating that vector.
        let script_indices = JsonOwnership::buffer(
            document
                .units
                .len()
                .checked_mul(std::mem::size_of::<usize>())
                .ok_or_else(|| schema("Cargo unit graph", "script index storage overflow"))?,
        );
        allocation.acquire(script_indices)?;
        let prepared = prepare_owned_graph(document, masks.value(), selected_target, no_build_std)?;
        let graph_ownership =
            prepared_graph_ownership(&prepared, masks.value(), &extraction_indices, metadata)?;
        allocation.replace_owned(document_ownership, graph_ownership)?;
        let finished = finish_prepared_graph(
            prepared,
            digests.value(),
            masks.value(),
            &extraction_indices,
            metadata,
            &mut allocation,
        )?;
        allocation.release(script_indices)?;
        digests.drop_from(&mut allocation)?;
        masks.drop_from(&mut allocation)?;
        drop(selected);
        drop(extraction_indices);
        allocation.release(validation_ownership)?;
        let graph = Self {
            canonical,
            _allocation: allocation,
            artifacts: finished.artifacts,
            scripts: finished.scripts,
            #[cfg(feature = "rustc-driver")]
            extraction: finished.extraction,
        };
        epoch.retained = allocation;
        Ok((graph, proofs))
    }

    pub(crate) fn digest(&self) -> Digest {
        self.canonical
    }

    #[cfg(test)]
    pub(crate) fn equals(&self, other: &Self) -> bool {
        self.canonical == other.canonical
            && self.artifacts == other.artifacts
            && self.scripts == other.scripts
    }

    pub(crate) fn artifacts(&self) -> &[Output] {
        &self.artifacts
    }

    pub(crate) fn scripts(&self) -> &[BuildScript] {
        &self.scripts
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn extraction(&self) -> &[Extraction] {
        &self.extraction
    }

    #[cfg(test)]
    pub(crate) fn with_fixture_scripts(mut self, scripts: Box<[BuildScript]>) -> Self {
        self.scripts = scripts;
        self
    }

    #[cfg(test)]
    pub(crate) fn fixture_artifacts(artifacts: Box<[Output]>) -> Self {
        #[cfg(feature = "rustc-driver")]
        let extraction = artifacts
            .iter()
            .map(|artifact| Extraction {
                semantic_key: artifact.semantic_key.clone(),
                aliases: Box::default(),
                package_id: artifact.package_id.clone(),
                package_name: artifact.crate_name.clone(),
                package_version: "0.1.0".into(),
                package_source: "path+file:///fixture".into(),
                target: "aarch64-apple-darwin".into(),
                target_kinds: artifact.target_kinds.clone(),
                crate_types: artifact.crate_types.clone(),
                crate_name: artifact.crate_name.clone(),
                edition: "2024".into(),
                profile: "dev".into(),
                mode: artifact.mode.clone(),
                features: artifact.features.clone(),
                dependencies: Box::default(),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            _allocation: JsonAllocation::empty(),
            canonical: digest(&[]),
            artifacts,
            scripts: Box::default(),
            #[cfg(feature = "rustc-driver")]
            extraction,
        }
    }

    /// One selected fixture unit with the same source path as its Build output.
    #[cfg(all(test, feature = "rustc-driver"))]
    pub(crate) fn fixture_selected_artifact(artifact: Output, alias: &str) -> Self {
        let mut graph = Self::fixture_artifacts(Box::from([artifact]));
        let selected = &mut graph.extraction[0];
        selected.target = graph.artifacts[0]
            .target
            .to_str()
            .expect("selected fixture source path is UTF-8")
            .into();
        selected.aliases = Box::from([Box::<str>::from(alias)]);
        graph
    }
}

fn validate_unit_features(
    feature_values: &[Value],
    expected_features: &[Box<str>],
    allocation: &mut JsonAllocation,
) -> Result<()> {
    let pointer_bytes = feature_values
        .len()
        .checked_mul(std::mem::size_of::<&str>())
        .ok_or_else(|| overflow("Cargo unit selected-feature scratch bytes"))?;
    let scratch = JsonOwnership::collection()
        .checked_add(JsonOwnership::nodes(feature_values.len()))?
        .checked_add(JsonOwnership::buffer(pointer_bytes))?;
    let authorized = allocation.with_scratch(scratch, || {
        let mut actual_features = Vec::<&str>::new();
        actual_features
            .try_reserve_exact(feature_values.len())
            .map_err(|source| Error::Allocation {
                operation: "Cargo unit graph",
                source,
            })?;
        for feature in feature_values {
            actual_features.push(
                feature
                    .as_str()
                    .ok_or_else(|| schema("Cargo unit graph", "unit feature is not a string"))?,
            );
        }
        actual_features.sort_unstable();
        if actual_features.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(schema("Cargo unit graph", "duplicate unit feature"));
        }
        Ok(unit_features_authorized(
            &actual_features,
            expected_features,
        ))
    })?;
    if !authorized {
        return Err(Error::ResolutionDrift {
            command: "build",
            field: "selected unit features",
        });
    }
    Ok(())
}

fn unit_features_authorized(actual: &[&str], resolved: &[Box<str>]) -> bool {
    actual.iter().all(|feature| {
        resolved
            .binary_search_by(|candidate| candidate.as_ref().cmp(feature))
            .is_ok()
    })
}

#[cfg(test)]
mod feature_authority_tests {
    use serde_json::json;

    #[test]
    fn locked_unit_accepts_a_metadata_superset_from_disabled_platform_features() {
        let actual = ["advanced", "tiny-skia"];
        let resolved = [
            Box::<str>::from("advanced"),
            Box::<str>::from("tiny-skia"),
            Box::<str>::from("wayland"),
            Box::<str>::from("x11"),
        ];

        assert!(super::unit_features_authorized(&actual, &resolved));
    }

    #[test]
    fn locked_unit_rejects_a_feature_absent_from_metadata_authority() {
        let actual = ["advanced", "forged"];
        let resolved = [Box::<str>::from("advanced"), Box::<str>::from("x11")];

        assert!(!super::unit_features_authorized(&actual, &resolved));
    }

    #[test]
    fn borrowed_feature_scratch_owns_nothing_after_validation() {
        let value = json!(["advanced", "std"]);
        let features = value.as_array().expect("feature fixture is an array");
        let expected = [Box::<str>::from("advanced"), Box::<str>::from("std")];
        let mut allocation = super::JsonAllocation::empty();
        super::validate_unit_features(features, &expected, &mut allocation)
            .expect("borrowed scratch validates");
        assert_eq!(allocation.full_usage(), (0, 0, 0, 0));
        let peak = allocation.peak_usage();
        assert_eq!(peak.2, 0, "borrowed scratch owns no string bytes");
    }

    #[test]
    fn borrowed_feature_scratch_succeeds_at_the_existing_string_cap_and_releases() {
        let value = json!(["default", "rust-import", "std"]);
        let features = value.as_array().expect("feature fixture is an array");
        let expected = [
            Box::<str>::from("default"),
            Box::<str>::from("rust-import"),
            Box::<str>::from("std"),
        ];
        let limits = crate::cargo::Limits::standard();
        let mut allocation = super::JsonAllocation::empty();
        let live = allocation
            .retain_with(super::JsonOwnership::string(limits.string_bytes), || {
                String::from_utf8(vec![b'l'; limits.string_bytes])
                    .map(String::into_boxed_str)
                    .map_err(|error| crate::Error::Schema {
                        document: "live string-cap fixture",
                        reason: error.to_string().into_boxed_str(),
                    })
            })
            .expect("the exact existing string cap is live");
        let before = allocation.full_usage();
        super::validate_unit_features(features, &expected, &mut allocation)
            .expect("borrowed features add no string ownership at the exact cap");
        assert_eq!(allocation.full_usage(), before);
        assert_eq!(allocation.strings, limits.string_bytes);
        live.drop_from(&mut allocation)
            .expect("the live string-cap fixture releases once");
        assert_eq!(allocation.full_usage(), (0, 0, 0, 0));
    }

    #[test]
    fn borrowed_feature_scratch_releases_on_duplicate_and_unauthorized_errors() {
        let expected = [Box::<str>::from("advanced"), Box::<str>::from("std")];
        for value in [json!(["std", "std"]), json!(["forged"])] {
            let features = value.as_array().expect("feature fixture is an array");
            let mut allocation = super::JsonAllocation::empty();
            let before = allocation.full_usage();
            assert!(super::validate_unit_features(features, &expected, &mut allocation).is_err());
            assert_eq!(
                allocation.full_usage(),
                before,
                "scratch releases on every validation error"
            );
        }
    }
}

impl Output {
    pub(crate) fn package_id(&self) -> &str {
        &self.package_id
    }

    pub(crate) fn target(&self) -> &Path {
        &self.target
    }

    pub(crate) fn target_kinds(&self) -> &[Box<str>] {
        &self.target_kinds
    }

    pub(crate) fn crate_types(&self) -> &[Box<str>] {
        &self.crate_types
    }

    pub(crate) fn crate_name(&self) -> &str {
        &self.crate_name
    }

    pub(crate) fn features(&self) -> &[Box<str>] {
        &self.features
    }

    pub(crate) const fn artifact_profile(&self) -> &ArtifactProfile {
        &self.artifact_profile
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn dependency_keys(&self) -> &[Arc<str>] {
        &self.dependencies
    }

    pub(crate) fn semantic_key(&self) -> &str {
        &self.semantic_key
    }

    pub(crate) fn platform(&self) -> Option<&str> {
        self.platform.as_deref()
    }

    pub(crate) fn mode(&self) -> &str {
        &self.mode
    }

    #[cfg(test)]
    pub(crate) fn fixture(
        package_id: &str,
        target: &str,
        crate_name: &str,
        target_kind: &str,
        crate_type: &str,
    ) -> Self {
        Self {
            package_id: package_id.into(),
            target: PathBuf::from(target),
            target_kinds: Box::from([Box::from(target_kind)]),
            crate_types: Box::from([Box::from(crate_type)]),
            crate_name: crate_name.into(),
            features: Box::default(),
            artifact_profile: ArtifactProfile::fixture(),
            platform: Some("aarch64-apple-darwin".into()),
            mode: "build".into(),
            #[cfg(feature = "rustc-driver")]
            edition: "2024".into(),
            #[cfg(feature = "rustc-driver")]
            profile_name: "dev".into(),
            #[cfg(feature = "rustc-driver")]
            dependencies: Box::default(),
            semantic_key: Arc::from(format!("fixture:{package_id}:{target}:{crate_name}")),
        }
    }

    #[cfg(all(test, feature = "rustc-driver"))]
    pub(crate) fn with_fixture_semantic_key(mut self, semantic_key: &str) -> Self {
        self.semantic_key = semantic_key.into();
        self
    }

    #[cfg(all(test, feature = "rustc-driver"))]
    pub(crate) fn with_fixture_dependencies(mut self, dependencies: Box<[Box<str>]>) -> Self {
        self.dependencies = dependencies
            .into_vec()
            .into_iter()
            .map(Arc::from)
            .collect::<Vec<_>>()
            .into_boxed_slice();
        self
    }
}

impl ArtifactProfile {
    /// Parse a Cargo build-message profile; the schema check is the only
    /// refusal.
    pub(crate) fn from_build(value: &Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| schema("Cargo build JSON", "artifact profile is absent"))?;
        let expected = [
            "opt_level",
            "debuginfo",
            "debug_assertions",
            "overflow_checks",
            "test",
        ];
        if object.len() != expected.len() || expected.iter().any(|key| !object.contains_key(*key)) {
            return Err(schema(
                "Cargo build JSON",
                "artifact profile does not match the pinned five-field schema",
            ));
        }
        Self::from_fields(
            "Cargo build JSON",
            object.get("opt_level"),
            object.get("debuginfo"),
            object.get("debug_assertions"),
            object.get("overflow_checks"),
            object.get("test"),
            None,
        )
    }

    fn from_owned(profile: &OwnedProfile, mode: &str) -> Result<Self> {
        Self::validate_debuginfo("Cargo unit graph", &profile.debuginfo)?;
        Self::encode(
            "Cargo unit graph",
            profile.opt_level.as_str(),
            &profile.debuginfo,
            profile.debug_assertions,
            profile.overflow_checks,
            matches!(mode, "test" | "bench"),
            None,
        )
    }

    fn owned_size(profile: &OwnedProfile, mode: &str) -> Result<usize> {
        Self::validate_debuginfo("Cargo unit graph", &profile.debuginfo)?;
        Self::encoded_size(
            "Cargo unit graph",
            profile.opt_level.as_str(),
            &profile.debuginfo,
            profile.debug_assertions,
            profile.overflow_checks,
            matches!(mode, "test" | "bench"),
        )
    }

    fn from_fields(
        document: &'static str,
        opt_level: Option<&Value>,
        debuginfo: Option<&Value>,
        debug_assertions: Option<&Value>,
        overflow_checks: Option<&Value>,
        test: Option<&Value>,
        allocation: Option<&mut JsonAllocation>,
    ) -> Result<Self> {
        let opt_level = opt_level
            .and_then(Value::as_str)
            .ok_or_else(|| schema(document, "artifact opt_level is not a string"))?;
        let debuginfo =
            debuginfo.ok_or_else(|| schema(document, "artifact debuginfo is absent"))?;
        Self::validate_debuginfo(document, debuginfo)?;
        let debug_assertions = debug_assertions
            .and_then(Value::as_bool)
            .ok_or_else(|| schema(document, "artifact debug_assertions is not a boolean"))?;
        let overflow_checks = overflow_checks
            .and_then(Value::as_bool)
            .ok_or_else(|| schema(document, "artifact overflow_checks is not a boolean"))?;
        let test = test
            .and_then(Value::as_bool)
            .ok_or_else(|| schema(document, "artifact test is not a boolean"))?;
        Self::encode(
            document,
            opt_level,
            debuginfo,
            debug_assertions,
            overflow_checks,
            test,
            allocation,
        )
    }

    fn validate_debuginfo(document: &'static str, debuginfo: &Value) -> Result<()> {
        match debuginfo {
            Value::Null => {}
            Value::Number(number) if number.as_u64().is_some_and(|value| value <= 2) => {}
            Value::String(_) => {}
            _ => return Err(schema(document, "artifact debuginfo is invalid")),
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn encoded_size(
        document: &'static str,
        opt_level: &str,
        debuginfo: &Value,
        debug_assertions: bool,
        overflow_checks: bool,
        test: bool,
    ) -> Result<usize> {
        #[derive(serde::Serialize)]
        struct Projection<'value> {
            debug_assertions: bool,
            debuginfo: &'value Value,
            opt_level: &'value str,
            overflow_checks: bool,
            test: bool,
        }
        struct Counter(usize);
        impl std::io::Write for Counter {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0 = self
                    .0
                    .checked_add(bytes.len())
                    .ok_or_else(|| std::io::Error::other("artifact profile size overflow"))?;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let projection = Projection {
            debug_assertions,
            debuginfo,
            opt_level,
            overflow_checks,
            test,
        };
        let mut counter = Counter(0);
        serde_json::to_writer(&mut counter, &projection).map_err(|error| Error::Schema {
            document,
            reason: error.to_string().into_boxed_str(),
        })?;
        Ok(counter.0)
    }

    fn encode(
        document: &'static str,
        opt_level: &str,
        debuginfo: &Value,
        debug_assertions: bool,
        overflow_checks: bool,
        test: bool,
        allocation: Option<&mut JsonAllocation>,
    ) -> Result<Self> {
        #[derive(serde::Serialize)]
        struct Projection<'value> {
            debug_assertions: bool,
            debuginfo: &'value Value,
            opt_level: &'value str,
            overflow_checks: bool,
            test: bool,
        }
        let projection = Projection {
            debug_assertions,
            debuginfo,
            opt_level,
            overflow_checks,
            test,
        };
        let size = Self::encoded_size(
            document,
            opt_level,
            debuginfo,
            debug_assertions,
            overflow_checks,
            test,
        )?;
        if let Some(allocation) = allocation {
            allocation.retained_bytes(size)?;
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size)
            .map_err(|source| Error::Allocation {
                operation: document,
                source,
            })?;
        serde_json::to_writer(&mut bytes, &projection).map_err(|error| Error::Schema {
            document,
            reason: error.to_string().into_boxed_str(),
        })?;
        Ok(Self(bytes.into_boxed_slice()))
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Move admitted historical bytes only when they equal this validated profile.
    /// Matching profile data does not establish artifact or current owner identity.
    pub(crate) fn retain_exact(&self, bytes: Box<[u8]>) -> Result<Self> {
        if bytes.as_ref() != self.as_bytes() {
            return Err(Error::ResolutionDrift {
                command: "retained Build decode",
                field: "artifact profile",
            });
        }
        Ok(Self(bytes))
    }

    #[cfg(test)]
    fn fixture() -> Self {
        Self(
            br#"{"debug_assertions":true,"debuginfo":2,"opt_level":"0","overflow_checks":true,"test":false}"#
                .as_slice()
                .into(),
        )
    }
}

impl BuildGraph {
    /// Whether `other` holds the same units, whatever account each was
    /// parsed or bound under.
    #[cfg(test)]
    pub(crate) fn same_units(&self, other: &Self) -> bool {
        #[cfg(feature = "rustc-driver")]
        let extraction = self.extraction == other.extraction;
        #[cfg(not(feature = "rustc-driver"))]
        let extraction = true;
        self.canonical == other.canonical
            && self.artifacts == other.artifacts
            && self.scripts == other.scripts
            && extraction
    }

    /// Rebind transient reachability work to every proof retained after this
    /// graph was parsed, without retaining an independently spendable epoch.
    pub(crate) fn bind_reachability(&mut self, epoch: &Allocation, limits: &Limits) -> Result<()> {
        epoch.require(limits);
        self._allocation = epoch.retained;
        Ok(())
    }
}

impl BuildScript {
    #[cfg(feature = "rustc-driver")]
    pub(crate) fn semantic_key(&self) -> &str {
        &self.semantic_key
    }

    #[cfg(feature = "rustc-driver")]
    pub(crate) fn dependency_keys(&self) -> &[Arc<str>] {
        &self.dependencies
    }

    pub(crate) fn compiler(&self) -> &str {
        &self.compiler
    }

    pub(crate) fn platform(&self) -> Option<&str> {
        self.platform.as_deref()
    }

    pub(crate) fn package_id(&self) -> &str {
        &self.package_id
    }

    #[cfg(test)]
    pub(crate) fn fixture_compiler(output: &Output, platform: Option<&str>) -> Self {
        Self {
            package_id: output.package_id().into(),
            platform: platform.map(Into::into),
            compiler: output.semantic_key.clone(),
            semantic_key: Arc::from(format!("fixture-script:{}", output.semantic_key())),
            dependencies: Box::from([output.semantic_key.clone()]),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(package_id: &str, context: &str) -> Self {
        Self {
            package_id: package_id.into(),
            platform: Some(context.into()),
            compiler: Arc::from("fixture-unbound"),
            semantic_key: Arc::from("fixture-script-unbound"),
            dependencies: Box::default(),
        }
    }
}

impl UnitMasks {
    fn retained(&self, index: usize) -> bool {
        self.flags
            .get(index)
            .is_some_and(|flags| flags & RETAINED_UNIT != 0)
    }

    fn extraction(&self, index: usize) -> bool {
        self.flags
            .get(index)
            .is_some_and(|flags| flags & EXTRACTION_UNIT != 0)
    }

    fn retained_count(&self) -> usize {
        self.flags
            .iter()
            .filter(|flags| **flags & RETAINED_UNIT != 0)
            .count()
    }

    fn extraction_count(&self) -> usize {
        self.flags
            .iter()
            .filter(|flags| **flags & EXTRACTION_UNIT != 0)
            .count()
    }
}

fn unit_masks(
    value: &Value,
    extraction_indices: &BTreeMap<&str, usize>,
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
) -> Result<Budgeted<UnitMasks>> {
    let units = value
        .get("units")
        .and_then(Value::as_array)
        .ok_or_else(|| schema("Cargo unit graph", "units are absent"))?;
    let ownership = JsonOwnership::collection()
        .checked_add(JsonOwnership::nodes(units.len()))?
        .checked_add(JsonOwnership::buffer(units.len()))?;
    allocation.retain_with(ownership, || {
        let mut flags = vec![0_u8; units.len()];
        for (index, unit) in units.iter().enumerate() {
            let mode = value_string(unit, "mode")
                .ok_or_else(|| schema("Cargo unit graph", "unit mode is absent"))?;
            if !matches!(mode, "build" | "check") || is_std(unit, no_build_std)? {
                continue;
            }
            flags[index] |= RETAINED_UNIT;
            let dependencies = unit
                .get("dependencies")
                .and_then(Value::as_array)
                .ok_or_else(|| schema("Cargo unit graph", "unit dependencies are absent"))?;
            for dependency in dependencies {
                let dependency = dependency
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|index| usize::try_from(index).ok())
                    .filter(|index| *index < flags.len())
                    .ok_or_else(|| schema("Cargo unit graph", "dependency index is invalid"))?;
                flags[dependency] |= RETAINED_UNIT;
            }
        }
        for index in extraction_indices.values().copied() {
            let flags = flags.get_mut(index).ok_or_else(|| {
                schema("Cargo unit graph", "selected extraction index is invalid")
            })?;
            *flags |= RETAINED_UNIT | EXTRACTION_UNIT;
        }
        Ok(UnitMasks {
            flags: flags.into_boxed_slice(),
        })
    })
}

fn owned_is_std(unit: &OwnedUnit, no_build_std: config::NoBuildStd) -> Result<bool> {
    match unit.is_std {
        None if no_build_std.admits_pinned_omission() => Ok(false),
        None => Err(schema(
            "Cargo unit graph",
            "unit is_std is absent without no-build-std authority",
        )),
        Some(false) => Ok(false),
        Some(true) => Err(schema(
            "Cargo unit graph",
            "build-std/sysroot Cargo unit is unsupported",
        )),
    }
}

fn script_compiler(units: &[OwnedUnit], unit: &OwnedUnit) -> Result<usize> {
    let mut compiler = None;
    for dependency in &unit.dependencies {
        let candidate = units
            .get(dependency.index)
            .ok_or_else(|| schema("Cargo unit graph", "script dependency index is invalid"))?;
        if candidate.pkg_id == unit.pkg_id
            && candidate.mode == "build"
            && candidate.platform.is_none()
            && candidate
                .target
                .kind
                .iter()
                .any(|kind| kind == "custom-build")
            && compiler.replace(dependency.index).is_some()
        {
            return Err(schema(
                "Cargo unit graph",
                "script compiler dependency is ambiguous",
            ));
        }
    }
    compiler.ok_or_else(|| {
        schema(
            "Cargo unit graph",
            "script host compiler dependency is absent",
        )
    })
}

fn prepare_owned_graph(
    document: OwnedUnitDocument,
    masks: &UnitMasks,
    selected_target: &str,
    no_build_std: config::NoBuildStd,
) -> Result<PreparedGraph> {
    let OwnedUnitDocument {
        mut units,
        _roots: _,
        _version: _,
    } = document;
    let unit_count = units.len();
    let mut outputs = Vec::new();
    let mut scripts = Vec::new();
    outputs
        .try_reserve_exact(unit_count)
        .map_err(|source| Error::Allocation {
            operation: "Cargo unit graph",
            source,
        })?;
    scripts
        .try_reserve_exact(unit_count)
        .map_err(|source| Error::Allocation {
            operation: "Cargo unit graph",
            source,
        })?;
    // Resolve the actual dependency before moving the owned unit documents.
    // Moving the run's strings preserves their existing ownership allocation.
    for index in 0..units.len() {
        let unit = &units[index];
        if unit.mode != "run-custom-build" || owned_is_std(unit, no_build_std)? {
            continue;
        }
        let compiler = script_compiler(&units, unit)?;
        let unit = &mut units[index];
        scripts.push(Run {
            unit: index,
            package_id: std::mem::take(&mut unit.pkg_id),
            platform: unit.platform.take(),
            compiler,
            dependencies: unit
                .dependencies
                .iter()
                .map(|dependency| dependency.index)
                .collect(),
        });
    }
    // A library's own build-script run is an ordering edge, not an extern crate.
    let script_runs = units
        .iter()
        .map(|unit| unit.mode == "run-custom-build")
        .collect::<Vec<_>>();
    for (index, unit) in units.into_iter().enumerate() {
        let compiler_shipped = owned_is_std(&unit, no_build_std)?;
        match unit.mode.as_str() {
            "run-custom-build" if !compiler_shipped => {
                if !unit.target.kind.iter().any(|kind| kind == "custom-build") {
                    return Err(schema(
                        "Cargo unit graph",
                        "run-custom-build unit lacks custom-build target",
                    ));
                }
            }
            "build" | "check" if !compiler_shipped => {
                if masks.extraction(index)
                    && (unit.platform.as_deref() != Some(selected_target)
                        || !unit
                            .target
                            .kind
                            .iter()
                            .any(|kind| matches!(kind.as_str(), "lib" | "rlib")))
                {
                    return Err(Error::ResolutionDrift {
                        command: "build",
                        field: "selected target normal-library unit",
                    });
                }
                let target = resolved_file(
                    "Build target source",
                    Path::new(unit.target.src_path.as_str()),
                )?;
                let dependencies = unit
                    .dependencies
                    .iter()
                    .map(|dependency| dependency.index)
                    .collect();
                let extraction_dependencies = masks.extraction(index).then(|| {
                    unit.dependencies
                        .into_iter()
                        .filter(|dependency| script_runs.get(dependency.index) != Some(&true))
                        .collect()
                });
                outputs.push(PreparedOutput {
                    unit: index,
                    package_id: unit.pkg_id,
                    target,
                    target_kinds: canonical_set(unit.target.kind),
                    crate_types: canonical_set(unit.target.crate_types),
                    crate_name: unit.target.name,
                    edition: unit.target.edition,
                    features: unit.features,
                    profile: unit.profile,
                    platform: unit.platform,
                    mode: unit.mode,
                    dependencies,
                    extraction_dependencies,
                });
            }
            "build" | "check" | "run-custom-build" => {}
            mode => {
                return Err(schema(
                    "Cargo unit graph",
                    &format!("unsupported normal build unit mode `{mode}`"),
                ));
            }
        }
    }
    outputs.sort_unstable_by_key(|output| output.unit);
    scripts.sort_unstable();
    Ok(PreparedGraph { outputs, scripts })
}

/// A target's kinds or crate types in sorted order. Cargo lists them in the
/// manifest's order, and Build JSON's artifact keys hold them sorted, so a
/// target with several crate types joins its artifact only once both sides
/// agree on one order.
fn canonical_set(mut values: Vec<String>) -> Vec<String> {
    values.sort_unstable();
    values
}

fn add_ownership(ownership: &mut JsonOwnership, added: JsonOwnership) -> Result<()> {
    *ownership = ownership.checked_add(added)?;
    Ok(())
}

fn own_string(ownership: &mut JsonOwnership, value: &str) -> Result<()> {
    add_ownership(ownership, JsonOwnership::string(value.len()))
}

fn own_slice(ownership: &mut JsonOwnership, len: usize) -> Result<()> {
    add_ownership(ownership, JsonOwnership::collection())?;
    add_ownership(ownership, JsonOwnership::nodes(len))
}

fn prepared_output_ownership(output: &PreparedOutput, ownership: &mut JsonOwnership) -> Result<()> {
    add_ownership(ownership, JsonOwnership::nodes(1))?;
    for value in [
        output.package_id.as_str(),
        output
            .target
            .to_str()
            .ok_or_else(|| schema("Cargo unit graph", "Build target source is not UTF-8"))?,
        output.crate_name.as_str(),
        output.edition.as_str(),
        output.profile.name.as_str(),
        output.platform.as_deref().unwrap_or_default(),
        output.mode.as_str(),
    ] {
        if !value.is_empty() {
            own_string(ownership, value)?;
        }
    }
    for values in [
        output.target_kinds.as_slice(),
        output.crate_types.as_slice(),
        output.features.as_slice(),
    ] {
        own_slice(ownership, values.len())?;
        for value in values {
            own_string(ownership, value)?;
        }
    }
    own_slice(ownership, output.dependencies.len())?;
    add_ownership(
        ownership,
        JsonOwnership::buffer(ArtifactProfile::owned_size(
            &output.profile,
            output.mode.as_str(),
        )?),
    )
}

fn prepared_graph_ownership(
    prepared: &PreparedGraph,
    masks: &UnitMasks,
    extraction_indices: &BTreeMap<&str, usize>,
    metadata: &Metadata,
) -> Result<JsonOwnership> {
    #[cfg(not(feature = "rustc-driver"))]
    let _ = (extraction_indices, metadata);
    let mut ownership = JsonOwnership::empty();
    own_slice(&mut ownership, prepared.outputs.len())?;
    own_slice(&mut ownership, prepared.scripts.len())?;
    // Arc slots own references, while the shared key payloads are charged below.
    add_ownership(
        &mut ownership,
        JsonOwnership::buffer(
            prepared
                .scripts
                .len()
                .checked_mul(2 * std::mem::size_of::<Arc<str>>())
                .ok_or_else(|| schema("Cargo unit graph", "script compiler storage overflow"))?,
        ),
    )?;
    #[cfg(not(feature = "rustc-driver"))]
    add_ownership(
        &mut ownership,
        JsonOwnership::buffer(
            prepared
                .outputs
                .len()
                .checked_mul(std::mem::size_of::<Arc<str>>())
                .ok_or_else(|| {
                    schema("Cargo unit graph", "output semantic key storage overflow")
                })?,
        ),
    )?;
    #[cfg(feature = "rustc-driver")]
    own_slice(&mut ownership, masks.extraction_count())?;
    for output in &prepared.outputs {
        prepared_output_ownership(output, &mut ownership)?;
    }
    for script in &prepared.scripts {
        add_ownership(&mut ownership, JsonOwnership::nodes(1))?;
        own_string(&mut ownership, &script.package_id)?;
        own_slice(&mut ownership, script.dependencies.len())?;
        add_ownership(
            &mut ownership,
            JsonOwnership::buffer(
                script
                    .dependencies
                    .len()
                    .checked_mul(std::mem::size_of::<Arc<str>>())
                    .ok_or_else(|| {
                        schema("Cargo unit graph", "script dependency storage overflow")
                    })?,
            ),
        )?;
        if let Some(platform) = &script.platform {
            own_string(&mut ownership, platform)?;
        }
    }
    for _ in 0..masks.retained_count() {
        add_ownership(&mut ownership, JsonOwnership::string(64))?;
    }
    #[cfg(feature = "rustc-driver")]
    for index in (0..masks.flags.len()).filter(|index| masks.extraction(*index)) {
        let output = prepared
            .outputs
            .binary_search_by_key(&index, |output| output.unit)
            .ok()
            .and_then(|index| prepared.outputs.get(index))
            .ok_or_else(|| schema("Cargo unit graph", "selected Build output is absent"))?;
        let package = metadata
            .packages
            .get(output.package_id.as_str())
            .ok_or_else(|| schema("Cargo metadata", "closure package evidence is absent"))?;
        add_ownership(&mut ownership, JsonOwnership::nodes(1))?;
        let aliases = extraction_indices
            .iter()
            .filter(|(_, selected)| **selected == index)
            .map(|(alias, _)| *alias);
        own_slice(&mut ownership, aliases.clone().count())?;
        for alias in aliases {
            own_string(&mut ownership, alias)?;
        }
        for value in [
            output.package_id.as_str(),
            package.name.as_ref(),
            package.version.as_ref(),
            package.source.cargo_id(),
            output
                .target
                .to_str()
                .ok_or_else(|| schema("Cargo unit graph", "selected target is not UTF-8"))?,
            output.crate_name.as_str(),
            output.edition.as_str(),
            output.profile.name.as_str(),
            output.mode.as_str(),
        ] {
            own_string(&mut ownership, value)?;
        }
        for values in [
            output.target_kinds.as_slice(),
            output.crate_types.as_slice(),
            output.features.as_slice(),
        ] {
            own_slice(&mut ownership, values.len())?;
            for value in values {
                own_string(&mut ownership, value)?;
            }
        }
        let dependencies = output
            .extraction_dependencies
            .as_deref()
            .ok_or_else(|| schema("Cargo unit graph", "selected dependency proof is absent"))?;
        own_slice(&mut ownership, dependencies.len())?;
        for dependency in dependencies {
            let target = prepared
                .outputs
                .binary_search_by_key(&dependency.index, |output| output.unit)
                .ok()
                .and_then(|index| prepared.outputs.get(index))
                .ok_or_else(|| schema("Cargo unit graph", "dependency Build output is absent"))?;
            add_ownership(&mut ownership, JsonOwnership::nodes(1))?;
            if let Some(alias) = &dependency.extern_crate_name {
                own_string(&mut ownership, alias)?;
            }
            for value in [
                target.package_id.as_str(),
                target
                    .target
                    .to_str()
                    .ok_or_else(|| schema("Cargo unit graph", "dependency target is not UTF-8"))?,
                target.crate_name.as_str(),
            ] {
                own_string(&mut ownership, value)?;
            }
            for values in [
                target.target_kinds.as_slice(),
                target.crate_types.as_slice(),
                target.features.as_slice(),
            ] {
                own_slice(&mut ownership, values.len())?;
                for value in values {
                    own_string(&mut ownership, value)?;
                }
            }
        }
    }
    Ok(ownership)
}

fn semantic_key(digest: Digest) -> Result<Arc<str>> {
    let mut key = String::new();
    key.try_reserve_exact(64)
        .map_err(|source| Error::Allocation {
            operation: "Cargo unit graph",
            source,
        })?;
    for byte in digest.as_bytes() {
        use std::fmt::Write as _;
        write!(key, "{byte:02x}").map_err(|error| Error::Schema {
            document: "Cargo unit graph",
            reason: error.to_string().into_boxed_str(),
        })?;
    }
    Ok(Arc::from(key))
}

fn unit_key_digests(
    value: &Value,
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<Budgeted<Box<[Digest]>>> {
    let object = value
        .as_object()
        .ok_or_else(|| schema("Cargo unit graph", "root is not an object"))?;
    let units = array(object, "units", "Cargo unit graph")?;
    let buffer_bytes = std::mem::size_of::<Digest>()
        .checked_mul(units.len())
        .ok_or_else(|| overflow("Cargo semantic unit digest bytes"))?;
    let ownership = JsonOwnership::collection()
        .checked_add(JsonOwnership::nodes(units.len()))?
        .checked_add(JsonOwnership::buffer(buffer_bytes))?;
    allocation.transform_owned(JsonOwnership::empty(), |allocation| {
        allocation.acquire(ownership)?;
        let mut digests = Vec::new();
        digests
            .try_reserve_exact(units.len())
            .map_err(|source| Error::Allocation {
                operation: "Cargo unit graph",
                source,
            })?;
        for key in unit_key_buffers(units, no_build_std, allocation, limits)? {
            digests.push(digest(key.value()));
            key.drop_from(allocation)?;
        }
        Ok(Budgeted::from_retained(
            digests.into_boxed_slice(),
            ownership,
        ))
    })
}

#[cfg(feature = "rustc-driver")]
fn cloned_strings(values: &[String]) -> Box<[Box<str>]> {
    values
        .iter()
        .map(|value| value.as_str().into())
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

fn finish_prepared_graph(
    prepared: PreparedGraph,
    digests: &[Digest],
    masks: &UnitMasks,
    extraction_indices: &BTreeMap<&str, usize>,
    metadata: &Metadata,
    allocation: &mut JsonAllocation,
) -> Result<FinishedGraph> {
    #[cfg(not(feature = "rustc-driver"))]
    let _ = (extraction_indices, metadata);
    let scratch = JsonOwnership::collection()
        .checked_add(JsonOwnership::nodes(digests.len()))?
        .checked_add(JsonOwnership::buffer(
            std::mem::size_of::<Option<Arc<str>>>()
                .checked_mul(digests.len())
                .ok_or_else(|| overflow("Cargo semantic unit index bytes"))?,
        ))?;
    allocation.with_scratch(scratch, || {
        let mut keys = vec![None; digests.len()];
        for index in (0..digests.len()).filter(|index| masks.retained(*index)) {
            let slot = keys
                .get_mut(index)
                .ok_or_else(|| schema("Cargo unit graph", "semantic unit index is invalid"))?;
            *slot = Some(semantic_key(digests[index])?);
        }

        #[cfg(feature = "rustc-driver")]
        let mut extraction = Vec::new();
        #[cfg(feature = "rustc-driver")]
        for index in (0..masks.flags.len()).filter(|index| masks.extraction(*index)) {
            let output = prepared
                .outputs
                .binary_search_by_key(&index, |output| output.unit)
                .ok()
                .and_then(|index| prepared.outputs.get(index))
                .ok_or_else(|| schema("Cargo unit graph", "selected Build output is absent"))?;
            let package = metadata
                .packages
                .get(output.package_id.as_str())
                .ok_or_else(|| schema("Cargo metadata", "closure package evidence is absent"))?;
            let mut aliases = extraction_indices
                .iter()
                .filter(|(_, selected)| **selected == index)
                .map(|(alias, _)| Box::<str>::from(*alias))
                .collect::<Vec<_>>();
            aliases.sort_unstable();
            let dependencies = output
                .extraction_dependencies
                .as_deref()
                .ok_or_else(|| schema("Cargo unit graph", "selected dependencies are absent"))?
                .iter()
                .map(|dependency| {
                    let target = prepared
                        .outputs
                        .binary_search_by_key(&dependency.index, |output| output.unit)
                        .ok()
                        .and_then(|index| prepared.outputs.get(index))
                        .ok_or_else(|| {
                            schema("Cargo unit graph", "dependency Build output is absent")
                        })?;
                    Ok(Dependency {
                        extern_alias: dependency
                            .extern_crate_name
                            .as_deref()
                            .map(Box::<str>::from),
                        semantic_key: keys[dependency.index]
                            .as_ref()
                            .ok_or_else(|| {
                                schema("Cargo unit graph", "dependency semantic key is absent")
                            })?
                            .clone(),
                        package_id: target.package_id.as_str().into(),
                        target: target.target.clone(),
                        target_kinds: cloned_strings(&target.target_kinds),
                        crate_types: cloned_strings(&target.crate_types),
                        crate_name: target.crate_name.as_str().into(),
                        features: cloned_strings(&target.features),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            extraction.push(Extraction {
                semantic_key: keys[index]
                    .as_ref()
                    .ok_or_else(|| schema("Cargo unit graph", "selected semantic key is absent"))?
                    .clone(),
                aliases: aliases.into_boxed_slice(),
                package_id: output.package_id.as_str().into(),
                package_name: package.name.as_ref().into(),
                package_version: package.version.as_ref().into(),
                package_source: package.source.cargo_id().into(),
                target: output
                    .target
                    .to_str()
                    .ok_or_else(|| schema("Cargo unit graph", "selected target is not UTF-8"))?
                    .into(),
                target_kinds: cloned_strings(&output.target_kinds),
                crate_types: cloned_strings(&output.crate_types),
                crate_name: output.crate_name.as_str().into(),
                edition: output.edition.as_str().into(),
                profile: output.profile.name.as_str().into(),
                mode: output.mode.as_str().into(),
                features: cloned_strings(&output.features),
                dependencies: dependencies.into_boxed_slice(),
            });
        }
        #[cfg(feature = "rustc-driver")]
        extraction.sort_unstable();

        let mut artifacts = Vec::new();
        artifacts
            .try_reserve_exact(prepared.outputs.len())
            .map_err(|source| Error::Allocation {
                operation: "Cargo unit graph",
                source,
            })?;
        for output in prepared.outputs {
            let semantic_key = keys[output.unit]
                .as_ref()
                .ok_or_else(|| schema("Cargo unit graph", "Build semantic key is absent"))?
                .clone();
            #[cfg(feature = "rustc-driver")]
            let dependencies = output
                .dependencies
                .iter()
                .map(|index| {
                    keys.get(*index)
                        .and_then(Option::as_ref)
                        .cloned()
                        .ok_or_else(|| {
                            schema(
                                "Cargo unit graph",
                                "Build dependency semantic key is absent",
                            )
                        })
                })
                .collect::<Result<Vec<_>>>()?;
            artifacts.push(Output {
                package_id: output.package_id.into_boxed_str(),
                target: output.target,
                target_kinds: output
                    .target_kinds
                    .into_iter()
                    .map(String::into_boxed_str)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
                crate_types: output
                    .crate_types
                    .into_iter()
                    .map(String::into_boxed_str)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
                crate_name: output.crate_name.into_boxed_str(),
                features: output
                    .features
                    .into_iter()
                    .map(String::into_boxed_str)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
                artifact_profile: ArtifactProfile::from_owned(
                    &output.profile,
                    output.mode.as_str(),
                )?,
                platform: output.platform.map(String::into_boxed_str),
                mode: output.mode.into_boxed_str(),
                #[cfg(feature = "rustc-driver")]
                edition: output.edition.into_boxed_str(),
                #[cfg(feature = "rustc-driver")]
                profile_name: output.profile.name.into_boxed_str(),
                #[cfg(feature = "rustc-driver")]
                dependencies: dependencies.into_boxed_slice(),
                semantic_key,
            });
        }
        artifacts.sort_unstable();
        artifacts.dedup();
        let mut scripts = prepared
            .scripts
            .into_iter()
            .map(|script| {
                Ok(BuildScript {
                    package_id: script.package_id.into_boxed_str(),
                    platform: script.platform.map(String::into_boxed_str),
                    semantic_key: keys
                        .get(script.unit)
                        .and_then(Option::as_ref)
                        .ok_or_else(|| {
                            schema("Cargo unit graph", "script run semantic key is absent")
                        })?
                        .clone(),
                    dependencies: script
                        .dependencies
                        .into_iter()
                        .map(|index| {
                            keys.get(index)
                                .and_then(Option::as_ref)
                                .cloned()
                                .ok_or_else(|| {
                                    schema(
                                        "Cargo unit graph",
                                        "script dependency semantic key is absent",
                                    )
                                })
                        })
                        .collect::<Result<Vec<_>>>()?
                        .into_boxed_slice(),
                    compiler: keys
                        .get(script.compiler)
                        .and_then(Option::as_ref)
                        .ok_or_else(|| {
                            schema("Cargo unit graph", "script compiler semantic key is absent")
                        })?
                        .clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        scripts.sort_unstable();
        Ok(FinishedGraph {
            artifacts: artifacts.into_boxed_slice(),
            scripts: scripts.into_boxed_slice(),
            #[cfg(feature = "rustc-driver")]
            extraction: extraction.into_boxed_slice(),
        })
    })
}

#[cfg(feature = "rustc-driver")]
impl Extraction {
    pub(crate) fn aliases(&self) -> &[Box<str>] {
        &self.aliases
    }

    pub(crate) fn semantic_key(&self) -> &str {
        &self.semantic_key
    }

    pub(crate) fn package_id(&self) -> &str {
        &self.package_id
    }

    pub(crate) fn package_name(&self) -> &str {
        &self.package_name
    }

    pub(crate) fn package_version(&self) -> &str {
        &self.package_version
    }

    pub(crate) fn package_source(&self) -> &str {
        &self.package_source
    }

    pub(crate) fn target(&self) -> &str {
        &self.target
    }

    pub(crate) fn target_kinds(&self) -> &[Box<str>] {
        &self.target_kinds
    }

    pub(crate) fn crate_types(&self) -> &[Box<str>] {
        &self.crate_types
    }

    pub(crate) fn crate_name(&self) -> &str {
        &self.crate_name
    }

    pub(crate) fn edition(&self) -> &str {
        &self.edition
    }

    pub(crate) fn profile(&self) -> &str {
        &self.profile
    }

    pub(crate) fn mode(&self) -> &str {
        &self.mode
    }

    pub(crate) fn features(&self) -> &[Box<str>] {
        &self.features
    }

    pub(crate) fn dependencies(&self) -> &[Dependency] {
        &self.dependencies
    }
}

#[cfg(feature = "rustc-driver")]
impl Dependency {
    pub(crate) fn semantic_key(&self) -> &str {
        &self.semantic_key
    }
}

fn is_std(unit: &Value, no_build_std: config::NoBuildStd) -> Result<bool> {
    match unit.get("is_std") {
        None if no_build_std.admits_pinned_omission() => Ok(false),
        None => Err(schema(
            "Cargo unit graph",
            "unit is_std is absent without no-build-std authority",
        )),
        Some(Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) => Err(schema(
            "Cargo unit graph",
            "build-std/sysroot Cargo unit is unsupported",
        )),
        Some(
            Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_) | Value::Object(_),
        ) => Err(schema("Cargo unit graph", "unit is_std is not a boolean")),
    }
}

/// What a dependency's library target is to the crate that names it, read
/// from the unit's target kinds as Cargo reads them to pass `--extern`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Library {
    /// An `rlib`: Rust items a marked module calls.
    Rust,
    /// A proc macro, built for the host: macros rustc expands.
    Macros,
    /// A Rust `dylib` with no `rlib`.
    Dylib,
    /// A `cdylib` or `staticlib`, which Cargo passes no `--extern` for.
    Native,
}

impl Library {
    fn of(kinds: &[Value]) -> Self {
        let has = |wanted: &str| kinds.iter().any(|kind| kind.as_str() == Some(wanted));
        if has("lib") || has("rlib") {
            Self::Rust
        } else if has("proc-macro") {
            Self::Macros
        } else if has("dylib") {
            Self::Dylib
        } else {
            Self::Native
        }
    }
}

fn validate_profile(unit: &Value, expected: &str, command: &'static str) -> Result<()> {
    let actual = unit
        .get("profile")
        .and_then(|profile| profile.get("name"))
        .and_then(Value::as_str)
        .ok_or_else(|| schema("Cargo unit graph", "unit profile name is absent"))?;
    if actual == expected {
        Ok(())
    } else {
        Err(Error::ResolutionDrift {
            command,
            field: "selected unit profile",
        })
    }
}

#[cfg(test)]
fn parse_package(package: &Value) -> Result<(Arc<str>, Package)> {
    parse_package_budgeted(package, &mut JsonAllocation::empty())
}

/// Transient complete package records, never a persisted format or authority.
pub(super) type MetadataRecords = Budgeted<Vec<Budgeted<Box<[u8]>>>>;

pub(super) fn compact_metadata_packages(
    document: &mut Budgeted<Value>,
    retain_records: bool,
    allocation: &mut JsonAllocation,
) -> Result<Option<MetadataRecords>> {
    document.transform(|value, document_ownership| {
        let packages = value
            .get_mut("packages")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| schema("Cargo metadata", "packages are invalid"))?;
        let mut records = Vec::new();
        let mut retained = JsonOwnership::empty();
        if retain_records {
            let bytes = packages
                .len()
                .checked_mul(std::mem::size_of::<Budgeted<Box<[u8]>>>())
                .ok_or_else(|| schema("Cargo metadata", "package record storage overflow"))?;
            retained = JsonOwnership::collection()
                .checked_add(JsonOwnership::nodes(packages.len()))?
                .checked_add(JsonOwnership::buffer(bytes))?;
            allocation.acquire(retained)?;
            records
                .try_reserve_exact(packages.len())
                .map_err(|source| Error::Allocation {
                    operation: "Cargo metadata",
                    source,
                })?;
        }
        for package in packages {
            // Save every field, including unknown fields, before discarding the
            // DOM fields that typed identity construction does not consume.
            if retain_records {
                let record = canonical_json_bytes_budgeted(
                    "Cargo metadata package record",
                    package,
                    allocation,
                )?;
                retained = retained.checked_add(record.ownership())?;
                records.push(record);
            }
            let object = package
                .as_object_mut()
                .ok_or_else(|| schema("Cargo metadata", "package is not an object"))?;
            let keep = |key: &str| {
                matches!(
                    key,
                    "id" | "name" | "version" | "manifest_path" | "source" | "checksum"
                )
            };
            let mut discarded = JsonOwnership::empty();
            for (key, value) in object.iter().filter(|(key, _)| !keep(key)) {
                discarded = discarded.checked_add(JsonOwnership::object_field(key, value)?)?;
            }
            object.retain(|key, _| keep(key));
            allocation.release(discarded)?;
            *document_ownership = document_ownership.checked_sub(discarded)?;
        }
        Ok(retain_records.then(|| Budgeted::from_retained(records, retained)))
    })
}

fn parse_package_budgeted(
    package: &Value,
    allocation: &mut JsonAllocation,
) -> Result<(Arc<str>, Package)> {
    let package_name = value_string(package, "name")
        .ok_or_else(|| schema(METADATA_OUTPUT, "a package has no `name` string"))?;
    let invalid = |reason: &str| package_schema(package_name, reason);
    let package_id = value_string(package, "id").ok_or_else(|| invalid("has no `id` string"))?;
    let package_version =
        value_string(package, "version").ok_or_else(|| invalid("has no `version` string"))?;
    let manifest_value = value_string(package, "manifest_path")
        .ok_or_else(|| invalid("has no `manifest_path` string"))?;
    allocation.nodes("Cargo metadata package nodes", 1)?;
    for bytes in [
        package_id.len(),
        package_name.len(),
        package_version.len(),
        manifest_value.len().saturating_mul(2),
    ] {
        allocation.retained_string("Cargo metadata retained string bytes", bytes)?;
    }
    let manifest = resolved_file("Cargo metadata package manifest", Path::new(manifest_value))?;
    let root = manifest
        .parent()
        .ok_or_else(|| {
            invalid(&format!(
                "has manifest path `{}` with no parent directory",
                manifest.display()
            ))
        })?
        .to_path_buf();
    let checksum = package.get("checksum").unwrap_or(&Value::Null);
    let source = match package.get("source") {
        Some(Value::Null) => {
            if !checksum.is_null() {
                return Err(invalid("is a path package but has a `checksum`"));
            }
            let cargo_id = checked_path_package_id(
                package_id,
                package_name,
                package_version,
                &root,
                allocation,
            )?;
            allocation.retained_string("Cargo metadata retained string bytes", cargo_id.len())?;
            PackageSource::Path {
                cargo_id: cargo_id.into(),
            }
        }
        Some(Value::String(source)) if source.starts_with("registry+") => {
            ExpectedId::registry(source, package_name, package_version).check(package_id)?;
            allocation.retained_string("Cargo metadata retained string bytes", source.len())?;
            let checksum = match checksum {
                Value::Null => None,
                Value::String(checksum) => Some(decode_checksum(checksum).ok_or_else(|| {
                    invalid(&format!(
                        "has checksum `{checksum}`, which is not 64 hexadecimal digits"
                    ))
                })?),
                Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
                    return Err(invalid("has a `checksum` that is not a string"));
                }
            };
            PackageSource::Registry {
                cargo_id: source.as_str().into(),
                checksum,
            }
        }
        Some(Value::String(source)) if source.starts_with("git+") => {
            if !checksum.is_null() {
                return Err(invalid("is a Git package but has a `checksum`"));
            }
            let (source_base, oid) = source.rsplit_once('#').ok_or_else(|| {
                invalid(&format!(
                    "has Git source `{source}` with no commit after `#`"
                ))
            })?;
            if oid.len() != 40
                || !oid
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
            {
                return Err(invalid(&format!(
                    "has Git source `{source}` whose commit `{oid}` is not a full \
                     hexadecimal object ID"
                )));
            }
            ExpectedId::git(source_base, package_name, package_version)?.check(package_id)?;
            allocation.retained_string(
                "Cargo metadata retained string bytes",
                source.len().saturating_add(oid.len()),
            )?;
            PackageSource::Git {
                cargo_id: source.as_str().into(),
                oid: oid.into(),
            }
        }
        Some(Value::String(source)) => {
            return Err(invalid(&format!(
                "has source `{source}`, which is neither a registry nor a Git source"
            )));
        }
        Some(_) => return Err(invalid("has a `source` that is neither null nor a string")),
        None => return Err(invalid("has no `source`")),
    };
    let package_id: Arc<str> = package_id.into();
    let pinned = match source {
        PackageSource::Path { .. } => pin(&root),
        PackageSource::Registry { .. } | PackageSource::Git { .. } => None,
    };
    Ok((
        Arc::clone(&package_id),
        Package {
            id: package_id,
            name: package_name.into(),
            version: package_version.into(),
            manifest,
            root: root.into(),
            source,
            features: None,
            pinned,
        },
    ))
}

/// The id Cargo writes for a registry or Git package, minted from the
/// package's `source`, `name` and `version`.
///
/// Cargo writes `source` as `SourceIdAsUrl` does, with a Git reference as it
/// was written, but writes `id` as `PackageIdSpec` displays it, which
/// form-urlencodes the reference (`SourceKind::PrettyRef`): branch
/// `feat/x` is `?branch=feat/x` in the source and `?branch=feat%2Fx` in the
/// id. The name is left out when the URL's last path segment is the name
/// (cargo-util-schemas `package_id_spec.rs` and `source_kind.rs`).
#[derive(Clone, Copy, Debug)]
struct ExpectedId<'a> {
    /// The source up to its query: `git+<url>` or `registry+<url>`.
    location: &'a str,
    /// The Git reference's key and value, as the source writes them.
    reference: Option<(&'a str, &'a str)>,
    name: &'a str,
    version: &'a str,
}

impl<'a> ExpectedId<'a> {
    /// A registry package's id: Cargo's registry sources carry no query.
    fn registry(source: &'a str, name: &'a str, version: &'a str) -> Self {
        Self {
            location: source,
            reference: None,
            name,
            version,
        }
    }

    /// A Git package's id, from its source without the `#<commit>` suffix.
    /// Cargo writes at most one `branch`, `tag` or `rev` pair, whose value
    /// runs to the end of the source, `&` and `=` included.
    fn git(source_base: &'a str, name: &'a str, version: &'a str) -> Result<Self> {
        let (location, reference) = match source_base.split_once('?') {
            None => (source_base, None),
            Some((location, query)) => {
                let pair = query
                    .split_once('=')
                    .filter(|(key, _)| matches!(*key, "branch" | "tag" | "rev"))
                    .ok_or_else(|| {
                        package_schema(
                            name,
                            &format!(
                                "has Git source `{source_base}`, whose query is not one \
                                 `branch`, `tag` or `rev`"
                            ),
                        )
                    })?;
                (location, Some(pair))
            }
        };
        Ok(Self {
            location,
            reference,
            name,
            version,
        })
    }

    /// Whether `id` is exactly the id Cargo writes for this package.
    fn check(self, id: &str) -> Result<()> {
        let mut rest = Remaining(id);
        if fmt::write(&mut rest, format_args!("{self}")).is_ok() && rest.0.is_empty() {
            Ok(())
        } else {
            Err(package_schema(
                self.name,
                &format!("has id `{id}`, but Cargo writes `{self}` for its source"),
            ))
        }
    }

    /// The URL's last path segment, as the `url` crate splits it: empty
    /// for a URL whose path is `/` or ends in `/`.
    fn last_path_segment(&self) -> &'a str {
        let after_scheme = self
            .location
            .split_once("://")
            .map_or(self.location, |(_, rest)| rest);
        after_scheme
            .split_once('/')
            .and_then(|(_, path)| path.rsplit('/').next())
            .unwrap_or("")
    }
}

impl fmt::Display for ExpectedId<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.location)?;
        if let Some((key, value)) = self.reference {
            write!(f, "?{key}=")?;
            // `form_urlencoded::byte_serialize`.
            for byte in value.bytes() {
                match byte {
                    b' ' => f.write_str("+")?,
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                        write!(f, "{}", char::from(byte))?;
                    }
                    _ => write!(f, "%{byte:02X}")?,
                }
            }
        }
        if self.last_path_segment() == self.name {
            write!(f, "#{}", self.version)
        } else {
            write!(f, "#{}@{}", self.name, self.version)
        }
    }
}

/// A writer that accepts only the next bytes of a string, so a display
/// can be compared with it without being allocated.
struct Remaining<'a>(&'a str);

impl fmt::Write for Remaining<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = self.0.strip_prefix(text).ok_or(fmt::Error)?;
        Ok(())
    }
}

fn checked_path_package_id<'package>(
    package_id: &'package str,
    name: &str,
    version: &str,
    root: &Path,
    allocation: &mut JsonAllocation,
) -> Result<&'package str> {
    let invalid =
        |reason: &str| package_schema(name, &format!("has path id `{package_id}`{reason}"));
    let (source_base, suffix) = package_id
        .rsplit_once('#')
        .ok_or_else(|| invalid(" with no `#`"))?;
    let named = suffix
        .split_once('@')
        .is_some_and(|(actual_name, actual_version)| {
            actual_name == name && actual_version == version
        });
    let compact = suffix == version
        && root
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|directory| directory == name);
    if !named && !compact {
        return Err(invalid(&format!(
            ", but Cargo writes `#{name}@{version}` after the path, or `#{version}` when \
             the directory is named `{name}`"
        )));
    }
    let encoded = source_base
        .strip_prefix("path+file://")
        .ok_or_else(|| invalid(", which is not a `path+file://` URL"))?;
    if !encoded.starts_with('/') || encoded.contains(['?', '#']) {
        return Err(invalid(", whose file URL is not an absolute local path"));
    }
    let decoded = decode_file_url_path(encoded, allocation)
        .and_then(|decoded| decoded.ok_or_else(|| invalid(", whose file URL is malformed")))?;
    if decoded != root.as_os_str() {
        return Err(invalid(&format!(
            ", which does not name the package's directory `{}`",
            root.display()
        )));
    }
    Ok(source_base)
}

/// The path a `file://` URL names, or `None` when its escapes or bytes are
/// malformed.
fn decode_file_url_path(
    value: &str,
    allocation: &mut JsonAllocation,
) -> Result<Option<std::ffi::OsString>> {
    allocation.nodes("Cargo file-URL decoder bytes", value.len())?;
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(value.len())
        .map_err(|source| Error::Allocation {
            operation: "Cargo metadata",
            source,
        })?;
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let Some(byte) = bytes
                .get(index + 1..index + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|text| u8::from_str_radix(text, 16).ok())
            else {
                return Ok(None);
            };
            decoded.push(byte);
            index += 3;
        } else {
            if bytes[index] == b'\\' || bytes[index] == 0 {
                return Ok(None);
            }
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    #[cfg(unix)]
    {
        Ok(Some(std::ffi::OsString::from_vec(decoded)))
    }
    #[cfg(not(unix))]
    {
        Ok(String::from_utf8(decoded)
            .ok()
            .map(std::ffi::OsString::from))
    }
}

/// A registry checksum's 32 bytes, or `None` unless it is 64 hexadecimal
/// digits.
fn decode_checksum(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut checksum = [0_u8; 32];
    for (index, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let text = std::str::from_utf8(pair).ok()?;
        checksum[index] = u8::from_str_radix(text, 16).ok()?;
    }
    Some(checksum)
}

fn validate_declaration(
    dependency: &Selected,
    declarations: &[Value],
    allocation: &mut JsonAllocation,
) -> Result<()> {
    let mut matches = declarations.iter().filter(|declaration| {
        let name = value_string(declaration, "name");
        let rename = declaration.get("rename").and_then(Value::as_str);
        rename.or(name) == Some(dependency.alias())
    });
    let declaration = matches.next().ok_or(Error::ResolutionDrift {
        command: "metadata",
        field: "dependency declaration alias",
    })?;
    if matches.next().is_some() {
        return Err(Error::ResolutionDrift {
            command: "metadata",
            field: "duplicate dependency declaration alias",
        });
    }
    let expected_package = dependency.package().unwrap_or(dependency.alias());
    if value_string(declaration, "name") != Some(expected_package) {
        return Err(Error::ResolutionDrift {
            command: "metadata",
            field: "dependency package rename",
        });
    }
    let default_features = declaration
        .get("uses_default_features")
        .and_then(Value::as_bool)
        .ok_or_else(|| schema("Cargo metadata", "default-feature policy is absent"))?;
    if default_features != dependency.default_features() {
        return Err(Error::ResolutionDrift {
            command: "metadata",
            field: "dependency default features",
        });
    }
    let feature_values = declaration
        .get("features")
        .and_then(Value::as_array)
        .ok_or_else(|| schema("Cargo metadata", "dependency features are absent"))?;
    allocation.nodes(
        "Cargo metadata declaration-feature nodes",
        feature_values.len(),
    )?;
    let mut features = Vec::new();
    features
        .try_reserve_exact(feature_values.len())
        .map_err(|source| Error::Allocation {
            operation: "Cargo metadata",
            source,
        })?;
    for feature in feature_values {
        features.push(
            feature
                .as_str()
                .ok_or_else(|| schema("Cargo metadata", "dependency feature is not a string"))?,
        );
    }
    features.sort_unstable();
    if features.len() != dependency.features().len()
        || features
            .iter()
            .zip(dependency.features())
            .any(|(actual, expected)| *actual != expected.as_ref())
    {
        return Err(Error::ResolutionDrift {
            command: "metadata",
            field: "dependency feature request",
        });
    }
    match dependency.source() {
        Source::Path(path) => {
            let declared =
                declaration
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or(Error::ResolutionDrift {
                        command: "metadata",
                        field: "path dependency source",
                    })?;
            let declared = super::resolved_directory("metadata dependency", Path::new(declared))?;
            if &declared != path {
                return Err(Error::ResolutionDrift {
                    command: "metadata",
                    field: "path dependency source",
                });
            }
        }
        Source::Registry { requirement, .. } => {
            let actual = value_string(declaration, "req")
                .ok_or(Error::ResolutionDrift {
                    command: "metadata",
                    field: "registry version requirement",
                })
                .and_then(|actual| {
                    VersionReq::parse(actual).map_err(|_| Error::ResolutionDrift {
                        command: "metadata",
                        field: "registry version requirement",
                    })
                })?;
            if &actual != requirement {
                return Err(Error::ResolutionDrift {
                    command: "metadata",
                    field: "registry version requirement",
                });
            }
        }
        Source::Git { url, reference, .. } => {
            if value_string(declaration, "source")
                .is_none_or(|source| !git_source_matches(source, url, reference))
            {
                return Err(Error::ResolutionDrift {
                    command: "metadata",
                    field: "Git dependency source",
                });
            }
        }
    }
    Ok(())
}

/// The package Cargo selected for `dependency` carries its name. Its source
/// is Cargo's answer: a `[patch]` or `[replace]` in the workspace root
/// selects a Git or path package for a registry declaration, or another
/// source for a Git or path one, exactly as `cargo build` does.
fn validate_package(dependency: &Selected, package: &Value) -> Result<()> {
    let expected_name = dependency.package().unwrap_or(dependency.alias());
    if value_string(package, "name") != Some(expected_name) {
        return Err(Error::ResolutionDrift {
            command: "metadata",
            field: "selected package name",
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(super) struct JsonAllocation {
    items: usize,
    total_bytes: usize,
    values: usize,
    members: usize,
    elements: usize,
    strings: usize,
    containers: usize,
    bytes: usize,
    #[cfg(test)]
    peak: JsonPeak,
}

const AGGREGATE_ITEMS: &str = "Cargo aggregate retained items";
const AGGREGATE_BYTES: &str = "Cargo aggregate retained bytes";
const RETAINED_VALUES: &str = "Cargo JSON retained values";
const RETAINED_MEMBERS: &str = "Cargo JSON retained members";
const RETAINED_ELEMENTS: &str = "Cargo JSON retained elements";
const RETAINED_STRINGS: &str = "Cargo JSON retained string bytes";
const RETAINED_CONTAINERS: &str = "Cargo JSON retained containers";
const RETAINED_BUFFER: &str = "Cargo cumulative retained buffer bytes";

/// Exact logical ownership transferred into or out of one JSON allocation epoch.
///
/// This is a charge delta, never an independently spendable limit authority.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct JsonOwnership {
    items: usize,
    total_bytes: usize,
    values: usize,
    members: usize,
    elements: usize,
    strings: usize,
    containers: usize,
    bytes: usize,
}

/// One value whose exact logical ownership is already present in the epoch.
pub(super) struct Budgeted<T> {
    value: T,
    ownership: JsonOwnership,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct JsonPeak {
    items: usize,
    total_bytes: usize,
    strings: usize,
    containers: usize,
}

impl Allocation {
    /// Admit transferred transport ownership separately from the parsed JSON tree.
    pub(super) fn retain_transport(&mut self, bytes: Box<[u8]>) -> Result<Transport> {
        self.retained.acquire(JsonOwnership::buffer(bytes.len()))?;
        Ok(Transport(bytes))
    }

    /// Begin the one allocation epoch that accompanies a resolution attempt.
    pub(crate) fn begin(limits: &Limits) -> Self {
        Self {
            retained: JsonAllocation::empty(),
            limits: *limits,
            epoch: Arc::new(()),
            provisional: None,
        }
    }

    /// Open the only temporary ownership interval in a fresh resolution.
    pub(super) fn begin_provisional(&mut self) -> Result<Provisional> {
        assert!(
            self.provisional.is_none(),
            "provisional allocation scopes never nest"
        );
        let scope = Arc::new(());
        self.provisional = Some(Arc::clone(&scope));
        Ok(Provisional {
            epoch: Arc::downgrade(&self.epoch),
            scope: Some(scope),
            retained: self.retained.retained_ownership(),
        })
    }

    /// Consume one provisional checkpoint after every value born inside it has
    /// been dropped, releasing exactly that interval's still-charged delta.
    pub(super) fn release_provisional(&mut self, checkpoint: &mut Provisional) -> Result<()> {
        let scope = checkpoint
            .scope
            .take()
            .expect("a provisional scope is released once");
        assert!(
            Weak::ptr_eq(&checkpoint.epoch, &Arc::downgrade(&self.epoch)),
            "a provisional scope is released by the epoch that opened it"
        );
        let active = self
            .provisional
            .as_ref()
            .expect("a released provisional scope is active");
        assert!(
            Arc::ptr_eq(active, &scope),
            "provisional scopes are released in order"
        );
        let delta = self
            .retained
            .retained_ownership()
            .checked_sub(checkpoint.retained)?;
        self.retained.release(delta)?;
        self.provisional = None;
        Ok(())
    }

    pub(super) fn require(&self, limits: &Limits) {
        let expected = &self.limits;
        assert!(
            expected.json_bytes == limits.json_bytes
                && expected.manifest_bytes == limits.manifest_bytes
                && expected.packages == limits.packages
                && expected.units == limits.units
                && expected.edges == limits.edges
                && expected.items == limits.items
                && expected.containers == limits.containers
                && expected.string_bytes == limits.string_bytes
                && expected.depth == limits.depth,
            "a Cargo allocation epoch runs under the limits that opened it"
        );
    }

    #[cfg(test)]
    fn usage(&self) -> JsonAllocation {
        self.retained
    }
}

struct JsonSeed<'limits> {
    allocation: &'limits mut JsonAllocation,
    limits: &'limits Limits,
    depth: usize,
}

struct JsonStringSeed<'limits> {
    allocation: &'limits mut JsonAllocation,
}

#[cfg(test)]
pub(super) fn preflight(
    document: &'static str,
    bytes: &[u8],
    limits: &Limits,
) -> Result<JsonAllocation> {
    preflight_from(document, bytes, limits, JsonAllocation::empty())
}

fn preflight_from(
    document: &'static str,
    bytes: &[u8],
    limits: &Limits,
    mut allocation: JsonAllocation,
) -> Result<JsonAllocation> {
    let result = (|| {
        let mut deserializer = serde_json::Deserializer::from_slice(bytes);
        JsonSeed {
            allocation: &mut allocation,
            limits,
            depth: 0,
        }
        .deserialize(&mut deserializer)
        .map_err(|error| Error::Schema {
            document,
            reason: error.to_string().into_boxed_str(),
        })?;
        deserializer.end().map_err(|error| Error::Schema {
            document,
            reason: error.to_string().into_boxed_str(),
        })
    })();
    #[cfg(test)]
    allocation.record_peak();
    result.map(|()| allocation)
}

fn parse_owned_json(document: &'static str, bytes: &[u8]) -> Result<Value> {
    let value = serde_json::from_slice(bytes).map_err(|error| Error::Schema {
        document,
        reason: error.to_string().into_boxed_str(),
    })?;
    #[cfg(test)]
    OWNED_JSON_VALUES.with(|owned| owned.set(owned.get().saturating_add(1)));
    Ok(value)
}

/// Decode one already byte-bounded projection part into this same allocation
/// epoch. The streaming preflight charges the complete tree before serde owns
/// it, so callers can replace a retained byte buffer without post-allocation
/// reconciliation or a second live document ledger.
pub(super) fn parse_budgeted_json(
    document: &'static str,
    bytes: &[u8],
    limits: &Limits,
    allocation: &mut JsonAllocation,
) -> Result<Budgeted<Value>> {
    let next = preflight_from(document, bytes, limits, *allocation)?;
    let value = parse_owned_json(document, bytes)?;
    let ownership = JsonOwnership::tree(&value)?;
    let expected = allocation.retained_ownership().checked_add(ownership)?;
    if next.retained_ownership() != expected {
        return Err(schema(
            document,
            "preflight ownership disagrees with the decoded JSON tree",
        ));
    }
    *allocation = next;
    Ok(Budgeted::from_retained(value, ownership))
}

/// Parse one additional private proof projection under the same raw JSON
/// preflight authority used by Cargo metadata and unit-graph decoding.
#[cfg(test)]
pub(crate) fn bounded_json(document: &'static str, bytes: &[u8], limits: &Limits) -> Result<Value> {
    let _allocation = preflight_from(document, bytes, limits, JsonAllocation::empty())?;
    parse_owned_json(document, bytes)
}

/// Canonicalize one locked dependency-free Cargo metadata result under the
/// ordinary JSON bounds. This intentionally admits only the first DAG slice:
/// one root package whose complete resolution authority is its manifest and
/// lock file.
pub(super) fn canonical_leaf_metadata(
    bytes: &[u8],
    manifest: &Path,
    project: &Path,
    limits: &Limits,
) -> Result<Box<[u8]>> {
    let preflight = preflight_from(
        "locked leaf Cargo metadata",
        bytes,
        limits,
        JsonAllocation::empty(),
    )?;
    let value = parse_owned_json("locked leaf Cargo metadata", bytes)?;
    validate_leaf_metadata(&value, manifest, project)?;
    canonicalize_owned_metadata(value, preflight)
}

/// Revalidate bytes already emitted by [`canonical_leaf_metadata`] without
/// requiring the pre-normalization absolute paths that were intentionally
/// removed from the stored value.
pub(super) fn canonical_metadata_replay(bytes: &[u8], limits: &Limits) -> Result<Box<[u8]>> {
    let preflight = preflight_from(
        "stored canonical Cargo metadata",
        bytes,
        limits,
        JsonAllocation::empty(),
    )?;
    let value = parse_owned_json("stored canonical Cargo metadata", bytes)?;
    canonicalize_owned_metadata(value, preflight)
}

/// Extract the exact package-manifest paths read by one Cargo metadata result.
/// The returned paths are evidence inputs for the path-bound cached resolution
/// node; the ordinary semantic parser still validates the document afterward.
pub(super) fn metadata_manifest_paths(bytes: &[u8], limits: &Limits) -> Result<Box<[PathBuf]>> {
    preflight_from(
        "cached locked Cargo metadata",
        bytes,
        limits,
        JsonAllocation::empty(),
    )?;
    let value = parse_owned_json("cached locked Cargo metadata", bytes)?;
    let object = value
        .as_object()
        .ok_or_else(|| schema("cached locked Cargo metadata", "root is not an object"))?;
    let packages = array(object, "packages", "cached locked Cargo metadata")?;
    let mut paths = Vec::new();
    paths
        .try_reserve_exact(packages.len())
        .map_err(|source| Error::Allocation {
            operation: "cached locked Cargo metadata",
            source,
        })?;
    let mut path_bytes = 0_usize;
    for package in packages {
        let package = package
            .as_object()
            .ok_or_else(|| schema("cached locked Cargo metadata", "package is not an object"))?;
        let path = string(package, "manifest_path", "cached locked Cargo metadata")?;
        path_bytes = owned_add(
            path_bytes,
            path.len(),
            "cached Cargo metadata manifest-path bytes",
        )?;
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err(schema(
                "cached locked Cargo metadata",
                "package manifest path is not absolute",
            ));
        }
        paths.push(path);
    }
    paths.sort_unstable();
    if paths.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(schema(
            "cached locked Cargo metadata",
            "package manifest paths are not unique",
        ));
    }
    Ok(paths.into_boxed_slice())
}

/// Admit the bounded transport shape before a Cargo unit graph can enter the
/// shared store. The existing metadata-bound parser still proves all semantic
/// unit, feature, role, and target facts after lookup.
pub(super) fn validate_unit_graph_transport(bytes: &[u8], limits: &Limits) -> Result<()> {
    preflight_from(
        "cached Cargo unit graph",
        bytes,
        limits,
        JsonAllocation::empty(),
    )?;
    let value = parse_owned_json("cached Cargo unit graph", bytes)?;
    let object = value
        .as_object()
        .ok_or_else(|| schema("cached Cargo unit graph", "root is not an object"))?;
    array(object, "units", "cached Cargo unit graph")?;
    let roots = array(object, "roots", "cached Cargo unit graph")?;
    if roots.is_empty() {
        return Err(schema("cached Cargo unit graph", "has no command roots"));
    }
    Ok(())
}

fn canonicalize_owned_metadata(value: Value, preflight: JsonAllocation) -> Result<Box<[u8]>> {
    let ownership = JsonOwnership::tree(&value)?;
    let mut allocation = preflight;
    let mut value = Budgeted::from_retained(value, ownership);
    let canonical = canonical_metadata_bytes_budgeted(&mut value, &mut allocation)?;
    value.drop_from(&mut allocation)?;
    Ok(canonical.into_parts().0)
}

fn validate_leaf_metadata(value: &Value, manifest: &Path, project: &Path) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| schema("locked leaf Cargo metadata", "root is not an object"))?;
    let packages = array(object, "packages", "locked leaf Cargo metadata")?;
    let [package] = packages else {
        return Err(schema(
            "locked leaf Cargo metadata",
            "resolution is not exactly one package",
        ));
    };
    let package = package.as_object().ok_or_else(|| {
        schema(
            "locked leaf Cargo metadata",
            "the root package is not an object",
        )
    })?;
    let package_id = string(package, "id", "locked leaf Cargo metadata")?;
    if string(package, "manifest_path", "locked leaf Cargo metadata")?
        != manifest
            .as_os_str()
            .to_str()
            .ok_or_else(|| schema("locked leaf Cargo metadata", "manifest path is not Unicode"))?
        || !array(package, "dependencies", "locked leaf Cargo metadata")?.is_empty()
        || string(object, "workspace_root", "locked leaf Cargo metadata")?
            != project.as_os_str().to_str().ok_or_else(|| {
                schema(
                    "locked leaf Cargo metadata",
                    "workspace root is not Unicode",
                )
            })?
    {
        return Err(schema(
            "locked leaf Cargo metadata",
            "root manifest, workspace, or dependency closure changed",
        ));
    }
    for field in ["workspace_members", "workspace_default_members"] {
        let members = array(object, field, "locked leaf Cargo metadata")?;
        if members.len() != 1 || members[0].as_str() != Some(package_id) {
            return Err(schema(
                "locked leaf Cargo metadata",
                "workspace membership is not the exact root package",
            ));
        }
    }
    let resolve = object
        .get("resolve")
        .and_then(Value::as_object)
        .ok_or_else(|| schema("locked leaf Cargo metadata", "resolve graph is absent"))?;
    if resolve.get("root").and_then(Value::as_str) != Some(package_id) {
        return Err(schema(
            "locked leaf Cargo metadata",
            "resolve root is not the exact package",
        ));
    }
    let nodes = array(resolve, "nodes", "locked leaf Cargo metadata")?;
    let [node] = nodes else {
        return Err(schema(
            "locked leaf Cargo metadata",
            "resolve graph is not exactly one node",
        ));
    };
    let node = node.as_object().ok_or_else(|| {
        schema(
            "locked leaf Cargo metadata",
            "the resolve node is not an object",
        )
    })?;
    if string(node, "id", "locked leaf Cargo metadata")? != package_id
        || !array(node, "dependencies", "locked leaf Cargo metadata")?.is_empty()
        || !array(node, "deps", "locked leaf Cargo metadata")?.is_empty()
        || !array(node, "features", "locked leaf Cargo metadata")?.is_empty()
    {
        return Err(schema(
            "locked leaf Cargo metadata",
            "resolve node has non-leaf authority",
        ));
    }
    Ok(())
}

impl JsonAllocation {
    pub(super) fn empty() -> Self {
        Self {
            items: 0,
            total_bytes: 0,
            values: 0,
            members: 0,
            elements: 0,
            strings: 0,
            containers: 0,
            bytes: 0,
            #[cfg(test)]
            peak: JsonPeak::default(),
        }
    }

    #[cfg(test)]
    fn record_peak(&mut self) {
        self.peak.items = self.peak.items.max(self.items);
        self.peak.total_bytes = self.peak.total_bytes.max(self.total_bytes);
        self.peak.strings = self.peak.strings.max(self.strings);
        self.peak.containers = self.peak.containers.max(self.containers);
    }

    /// Retain one already-measured ownership delta before constructing it.
    pub(super) fn retain_with<T>(
        &mut self,
        ownership: JsonOwnership,
        build: impl FnOnce() -> Result<T>,
    ) -> Result<Budgeted<T>> {
        self.acquire(ownership)?;
        match build() {
            Ok(value) => Ok(Budgeted { value, ownership }),
            Err(error) => {
                self.release(ownership)?;
                Err(error)
            }
        }
    }

    pub(super) fn clone_tree(&mut self, value: &Value) -> Result<Budgeted<Value>> {
        let ownership = JsonOwnership::tree(value)?;
        self.retain_with(ownership, || Ok(value.clone()))
    }

    pub(super) fn acquire(&mut self, ownership: JsonOwnership) -> Result<()> {
        let next = Self {
            items: owned_add(self.items, ownership.items, AGGREGATE_ITEMS)?,
            total_bytes: owned_add(self.total_bytes, ownership.total_bytes, AGGREGATE_BYTES)?,
            values: owned_add(self.values, ownership.values, RETAINED_VALUES)?,
            members: owned_add(self.members, ownership.members, RETAINED_MEMBERS)?,
            elements: owned_add(self.elements, ownership.elements, RETAINED_ELEMENTS)?,
            strings: owned_add(self.strings, ownership.strings, RETAINED_STRINGS)?,
            containers: owned_add(self.containers, ownership.containers, RETAINED_CONTAINERS)?,
            bytes: owned_add(self.bytes, ownership.bytes, RETAINED_BUFFER)?,
            #[cfg(test)]
            peak: JsonPeak {
                items: self
                    .peak
                    .items
                    .max(self.items.saturating_add(ownership.items)),
                total_bytes: self
                    .peak
                    .total_bytes
                    .max(self.total_bytes.saturating_add(ownership.total_bytes)),
                strings: self
                    .peak
                    .strings
                    .max(self.strings.saturating_add(ownership.strings)),
                containers: self
                    .peak
                    .containers
                    .max(self.containers.saturating_add(ownership.containers)),
            },
        };
        *self = next;
        #[cfg(test)]
        self.record_peak();
        Ok(())
    }

    pub(super) fn release(&mut self, ownership: JsonOwnership) -> Result<()> {
        self.items = subtract_owned(self.items, ownership.items)?;
        self.total_bytes = subtract_owned(self.total_bytes, ownership.total_bytes)?;
        self.values = subtract_owned(self.values, ownership.values)?;
        self.members = subtract_owned(self.members, ownership.members)?;
        self.elements = subtract_owned(self.elements, ownership.elements)?;
        self.strings = subtract_owned(self.strings, ownership.strings)?;
        self.containers = subtract_owned(self.containers, ownership.containers)?;
        self.bytes = subtract_owned(self.bytes, ownership.bytes)?;
        Ok(())
    }

    /// Replace one consumed representation with its pre-measured output in
    /// this same epoch. This is an ownership transfer, not a reset: prior
    /// evidence and the historical high-water marks remain intact.
    fn replace_owned(&mut self, consumed: JsonOwnership, replacement: JsonOwnership) -> Result<()> {
        let external = self.retained_ownership().checked_sub(consumed)?;
        let mut next = Self {
            items: external.items,
            total_bytes: external.total_bytes,
            values: external.values,
            members: external.members,
            elements: external.elements,
            strings: external.strings,
            containers: external.containers,
            bytes: external.bytes,
            #[cfg(test)]
            peak: self.peak,
        };
        next.acquire(replacement)?;
        *self = next;
        Ok(())
    }

    pub(super) fn with_scratch<T>(
        &mut self,
        ownership: JsonOwnership,
        work: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.acquire(ownership)?;
        let outcome = work();
        self.release(ownership)?;
        outcome
    }

    /// Run one ownership transformation against this epoch. On error, release
    /// the consumed input and every still-live allocation acquired by `work`;
    /// ownership outside the transformation is neither reset nor recharged.
    pub(super) fn transform_owned<T>(
        &mut self,
        consumed: JsonOwnership,
        work: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let external = self.retained_ownership().checked_sub(consumed)?;
        match work(self) {
            Ok(value) => Ok(value),
            Err(error) => {
                let remaining = self.retained_ownership().checked_sub(external)?;
                self.release(remaining)?;
                Err(error)
            }
        }
    }

    /// Consume one owned input and discard all transformation-local ownership,
    /// retaining only the returned output bundle in this same epoch.
    #[cfg(test)]
    pub(super) fn transform_owned_retaining<T>(
        &mut self,
        consumed: JsonOwnership,
        work: impl FnOnce(&mut Self) -> Result<Budgeted<T>>,
    ) -> Result<Budgeted<T>> {
        let external = self.retained_ownership().checked_sub(consumed)?;
        match work(self) {
            Ok(output) => {
                let temporary = self
                    .retained_ownership()
                    .checked_sub(external)?
                    .checked_sub(output.ownership())?;
                self.release(temporary)?;
                Ok(output)
            }
            Err(error) => {
                let remaining = self.retained_ownership().checked_sub(external)?;
                self.release(remaining)?;
                Err(error)
            }
        }
    }

    fn retained_ownership(&self) -> JsonOwnership {
        JsonOwnership {
            items: self.items,
            total_bytes: self.total_bytes,
            values: self.values,
            members: self.members,
            elements: self.elements,
            strings: self.strings,
            containers: self.containers,
            bytes: self.bytes,
        }
    }

    fn value<E: serde::de::Error>(&mut self) -> std::result::Result<(), E> {
        let values = self
            .values
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON value count overflow"))?;
        let items = self
            .items
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON aggregate item count overflow"))?;
        self.values = values;
        self.items = items;
        Ok(())
    }

    fn string<E: serde::de::Error>(&mut self, bytes: usize) -> std::result::Result<(), E> {
        let strings = self
            .strings
            .checked_add(bytes)
            .ok_or_else(|| E::custom("JSON string bytes overflow"))?;
        let total_bytes = self
            .total_bytes
            .checked_add(bytes)
            .ok_or_else(|| E::custom("JSON aggregate bytes overflow"))?;
        self.strings = strings;
        self.total_bytes = total_bytes;
        Ok(())
    }

    fn container<E: serde::de::Error>(
        &mut self,
        limits: &Limits,
        depth: usize,
    ) -> std::result::Result<(), E> {
        let containers = self
            .containers
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON container count overflow"))?;
        let items = self
            .items
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON aggregate item count overflow"))?;
        // `depth` bounds serde recursion and is physical: it stays a refusal.
        if depth > limits.depth {
            return Err(E::custom(
                "Cargo JSON containers exceed the recursion depth limit",
            ));
        }
        self.containers = containers;
        self.items = items;
        Ok(())
    }

    fn member<E: serde::de::Error>(&mut self) -> std::result::Result<(), E> {
        let members = self
            .members
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON member count overflow"))?;
        let items = self
            .items
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON aggregate item count overflow"))?;
        self.members = members;
        self.items = items;
        Ok(())
    }

    fn element<E: serde::de::Error>(&mut self) -> std::result::Result<(), E> {
        let elements = self
            .elements
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON element count overflow"))?;
        let items = self
            .items
            .checked_add(1)
            .ok_or_else(|| E::custom("JSON aggregate item count overflow"))?;
        self.elements = elements;
        self.items = items;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn charge_tree(&mut self, value: &Value) -> Result<()> {
        let values = self
            .values
            .checked_add(1)
            .ok_or_else(|| overflow("Cargo JSON retained values"))?;
        let items = self
            .items
            .checked_add(1)
            .ok_or_else(|| overflow("Cargo JSON aggregate retained items"))?;
        self.values = values;
        self.items = items;
        match value {
            Value::String(string) => {
                let strings = self
                    .strings
                    .checked_add(string.len())
                    .ok_or_else(|| overflow("Cargo JSON retained string bytes"))?;
                let total_bytes = self
                    .total_bytes
                    .checked_add(string.len())
                    .ok_or_else(|| overflow("Cargo JSON aggregate retained bytes"))?;
                self.strings = strings;
                self.total_bytes = total_bytes;
            }
            Value::Array(values) => {
                let containers = self
                    .containers
                    .checked_add(1)
                    .ok_or_else(|| overflow("Cargo JSON retained containers"))?;
                let elements = self
                    .elements
                    .checked_add(values.len())
                    .ok_or_else(|| overflow("Cargo JSON retained elements"))?;
                let aggregate = self
                    .items
                    .checked_add(1_usize.saturating_add(values.len()))
                    .ok_or_else(|| overflow("Cargo JSON aggregate retained items"))?;
                self.containers = containers;
                self.elements = elements;
                self.items = aggregate;
                for child in values {
                    self.charge_tree(child)?;
                }
            }
            Value::Object(object) => {
                let containers = self
                    .containers
                    .checked_add(1)
                    .ok_or_else(|| overflow("Cargo JSON retained containers"))?;
                let members = self
                    .members
                    .checked_add(object.len())
                    .ok_or_else(|| overflow("Cargo JSON retained members"))?;
                let aggregate = self
                    .items
                    .checked_add(1_usize.saturating_add(object.len()))
                    .ok_or_else(|| overflow("Cargo JSON aggregate retained items"))?;
                self.containers = containers;
                self.members = members;
                self.items = aggregate;
                for (key, child) in object {
                    let strings = self
                        .strings
                        .checked_add(key.len())
                        .ok_or_else(|| overflow("Cargo JSON retained string bytes"))?;
                    let total_bytes = self
                        .total_bytes
                        .checked_add(key.len())
                        .ok_or_else(|| overflow("Cargo JSON aggregate retained bytes"))?;
                    self.strings = strings;
                    self.total_bytes = total_bytes;
                    self.charge_tree(child)?;
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
        #[cfg(test)]
        self.record_peak();
        Ok(())
    }

    #[cfg(test)]
    pub(super) const fn peak_usage(self) -> (usize, usize, usize, usize) {
        (
            self.peak.items,
            self.peak.total_bytes,
            self.peak.strings,
            self.peak.containers,
        )
    }

    #[cfg(test)]
    pub(super) const fn full_usage(self) -> (usize, usize, usize, usize) {
        (self.items, self.total_bytes, self.strings, self.containers)
    }

    fn nodes(&mut self, resource: &'static str, count: usize) -> Result<()> {
        let elements = owned_add(self.elements, count, resource)?;
        let items = owned_add(self.items, count, AGGREGATE_ITEMS)?;
        self.elements = elements;
        self.items = items;
        #[cfg(test)]
        self.record_peak();
        Ok(())
    }

    fn member_nodes(&mut self, resource: &'static str, count: usize) -> Result<()> {
        let members = owned_add(self.members, count, resource)?;
        let items = owned_add(self.items, count, AGGREGATE_ITEMS)?;
        self.members = members;
        self.items = items;
        #[cfg(test)]
        self.record_peak();
        Ok(())
    }

    fn retained_string(&mut self, resource: &'static str, bytes: usize) -> Result<()> {
        let strings = owned_add(self.strings, bytes, resource)?;
        let items = owned_add(self.items, 1, AGGREGATE_ITEMS)?;
        let total_bytes = owned_add(self.total_bytes, bytes, AGGREGATE_BYTES)?;
        self.strings = strings;
        self.items = items;
        self.total_bytes = total_bytes;
        #[cfg(test)]
        self.record_peak();
        Ok(())
    }

    fn retained_bytes(&mut self, bytes: usize) -> Result<()> {
        let retained_bytes = owned_add(self.bytes, bytes, RETAINED_BUFFER)?;
        let items = owned_add(self.items, 1, AGGREGATE_ITEMS)?;
        let total_bytes = owned_add(self.total_bytes, bytes, AGGREGATE_BYTES)?;
        self.bytes = retained_bytes;
        self.items = items;
        self.total_bytes = total_bytes;
        #[cfg(test)]
        self.record_peak();
        Ok(())
    }
}

impl JsonOwnership {
    pub(super) const fn empty() -> Self {
        Self {
            items: 0,
            total_bytes: 0,
            values: 0,
            members: 0,
            elements: 0,
            strings: 0,
            containers: 0,
            bytes: 0,
        }
    }

    pub(super) fn tree(value: &Value) -> Result<Self> {
        let mut ownership = Self::empty();
        ownership.add_tree(value)?;
        Ok(ownership)
    }

    fn add_tree(&mut self, value: &Value) -> Result<()> {
        self.values = owned_sum(self.values, 1)?;
        self.items = owned_sum(self.items, 1)?;
        match value {
            Value::String(string) => {
                self.strings = owned_sum(self.strings, string.len())?;
                self.total_bytes = owned_sum(self.total_bytes, string.len())?;
            }
            Value::Array(values) => {
                self.containers = owned_sum(self.containers, 1)?;
                self.elements = owned_sum(self.elements, values.len())?;
                self.items = owned_sum(self.items, 1_usize.saturating_add(values.len()))?;
                for child in values {
                    self.add_tree(child)?;
                }
            }
            Value::Object(object) => {
                self.containers = owned_sum(self.containers, 1)?;
                self.members = owned_sum(self.members, object.len())?;
                self.items = owned_sum(self.items, 1_usize.saturating_add(object.len()))?;
                for (key, child) in object {
                    self.strings = owned_sum(self.strings, key.len())?;
                    self.total_bytes = owned_sum(self.total_bytes, key.len())?;
                    self.add_tree(child)?;
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
        Ok(())
    }

    pub(super) fn nodes(count: usize) -> Self {
        Self {
            items: count,
            elements: count,
            ..Self::empty()
        }
    }

    pub(super) fn members(count: usize) -> Self {
        Self {
            items: count,
            members: count,
            ..Self::empty()
        }
    }

    pub(super) fn collection() -> Self {
        Self {
            items: 1,
            containers: 1,
            ..Self::empty()
        }
    }

    pub(super) fn string(bytes: usize) -> Self {
        Self {
            items: 1,
            total_bytes: bytes,
            strings: bytes,
            ..Self::empty()
        }
    }

    pub(super) fn buffer(bytes: usize) -> Self {
        Self {
            items: 1,
            total_bytes: bytes,
            bytes,
            ..Self::empty()
        }
    }

    pub(super) fn string_bytes(bytes: usize) -> Self {
        Self {
            total_bytes: bytes,
            strings: bytes,
            ..Self::empty()
        }
    }

    pub(super) fn object_field(key: &str, value: &Value) -> Result<Self> {
        Self::members(1)
            .checked_add(Self::string_bytes(key.len()))?
            .checked_add(Self::tree(value)?)
    }

    pub(super) fn object_string_field(key: &str, value_bytes: usize) -> Result<Self> {
        Self::members(1)
            .checked_add(Self::string_bytes(key.len()))?
            .checked_add(Self {
                items: 1,
                values: 1,
                total_bytes: value_bytes,
                strings: value_bytes,
                ..Self::empty()
            })
    }

    pub(super) const fn object_key(key: &str) -> Self {
        Self {
            total_bytes: key.len(),
            strings: key.len(),
            ..Self::empty()
        }
    }

    pub(super) fn checked_add(self, other: Self) -> Result<Self> {
        Ok(Self {
            items: owned_sum(self.items, other.items)?,
            total_bytes: owned_sum(self.total_bytes, other.total_bytes)?,
            values: owned_sum(self.values, other.values)?,
            members: owned_sum(self.members, other.members)?,
            elements: owned_sum(self.elements, other.elements)?,
            strings: owned_sum(self.strings, other.strings)?,
            containers: owned_sum(self.containers, other.containers)?,
            bytes: owned_sum(self.bytes, other.bytes)?,
        })
    }

    pub(super) fn checked_sub(self, other: Self) -> Result<Self> {
        Ok(Self {
            items: subtract_owned(self.items, other.items)?,
            total_bytes: subtract_owned(self.total_bytes, other.total_bytes)?,
            values: subtract_owned(self.values, other.values)?,
            members: subtract_owned(self.members, other.members)?,
            elements: subtract_owned(self.elements, other.elements)?,
            strings: subtract_owned(self.strings, other.strings)?,
            containers: subtract_owned(self.containers, other.containers)?,
            bytes: subtract_owned(self.bytes, other.bytes)?,
        })
    }

    #[cfg(test)]
    pub(super) const fn usage(self) -> (usize, usize, usize, usize) {
        (self.items, self.total_bytes, self.strings, self.containers)
    }
}

impl<T> Budgeted<T> {
    pub(super) const fn from_retained(value: T, ownership: JsonOwnership) -> Self {
        Self { value, ownership }
    }

    pub(super) const fn value(&self) -> &T {
        &self.value
    }

    pub(super) const fn value_mut(&mut self) -> &mut T {
        &mut self.value
    }

    pub(super) const fn ownership(&self) -> JsonOwnership {
        self.ownership
    }

    pub(super) fn transform<R>(
        &mut self,
        work: impl FnOnce(&mut T, &mut JsonOwnership) -> Result<R>,
    ) -> Result<R> {
        work(&mut self.value, &mut self.ownership)
    }

    pub(super) fn into_parts(self) -> (T, JsonOwnership) {
        (self.value, self.ownership)
    }

    pub(super) fn drop_from(self, allocation: &mut JsonAllocation) -> Result<()> {
        let ownership = self.ownership;
        drop(self.value);
        allocation.release(ownership)
    }
}

/// Checked-arithmetic overflow is a terminal arithmetic failure, never
/// `Error::Limit`.
fn overflow(operation: &'static str) -> Error {
    Error::Node {
        operation,
        source: Box::new(crate::node::Error::Allocation),
    }
}

fn owned_add(current: usize, added: usize, resource: &'static str) -> Result<usize> {
    current.checked_add(added).ok_or_else(|| overflow(resource))
}

fn owned_sum(left: usize, right: usize) -> Result<usize> {
    owned_add(left, right, "Cargo JSON ownership measurement")
}

fn subtract_owned(current: usize, released: usize) -> Result<usize> {
    current.checked_sub(released).ok_or_else(|| Error::Schema {
        document: "Cargo JSON allocation epoch",
        reason: "released ownership was not retained by this epoch".into(),
    })
}

impl<'de> DeserializeSeed<'de> for JsonSeed<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<(), D::Error> {
        self.allocation.value::<D::Error>()?;
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for JsonSeed<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a bounded JSON value")
    }

    fn visit_bool<E: serde::de::Error>(self, _value: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: serde::de::Error>(self, _value: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: serde::de::Error>(self, _value: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: serde::de::Error>(self, _value: f64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_none<E: serde::de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }

    fn visit_borrowed_str<E: serde::de::Error>(
        self,
        value: &'de str,
    ) -> std::result::Result<(), E> {
        self.allocation.string::<E>(value.len())
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> std::result::Result<(), E> {
        self.allocation.string::<E>(value.len())
    }

    fn visit_string<E: serde::de::Error>(self, value: String) -> std::result::Result<(), E> {
        self.allocation.string::<E>(value.len())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> std::result::Result<(), A::Error> {
        let depth = self
            .depth
            .checked_add(1)
            .ok_or_else(|| A::Error::custom("JSON depth overflow"))?;
        self.allocation.container::<A::Error>(self.limits, depth)?;
        loop {
            let seed = JsonSeed {
                allocation: self.allocation,
                limits: self.limits,
                depth,
            };
            match sequence.next_element_seed(seed)? {
                Some(()) => self.allocation.element::<A::Error>()?,
                None => return Ok(()),
            }
        }
    }

    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> std::result::Result<(), A::Error> {
        let depth = self
            .depth
            .checked_add(1)
            .ok_or_else(|| A::Error::custom("JSON depth overflow"))?;
        self.allocation.container::<A::Error>(self.limits, depth)?;
        loop {
            let key = JsonStringSeed {
                allocation: self.allocation,
            };
            if object.next_key_seed(key)?.is_none() {
                return Ok(());
            }
            self.allocation.member::<A::Error>()?;
            object.next_value_seed(JsonSeed {
                allocation: self.allocation,
                limits: self.limits,
                depth,
            })?;
        }
    }
}

impl<'de> DeserializeSeed<'de> for JsonStringSeed<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> std::result::Result<(), D::Error> {
        deserializer.deserialize_string(self)
    }
}

impl Visitor<'_> for JsonStringSeed<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a bounded JSON object key")
    }

    fn visit_borrowed_str<E: serde::de::Error>(self, value: &str) -> std::result::Result<(), E> {
        self.allocation.string::<E>(value.len())
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> std::result::Result<(), E> {
        self.allocation.string::<E>(value.len())
    }

    fn visit_string<E: serde::de::Error>(self, value: String) -> std::result::Result<(), E> {
        self.allocation.string::<E>(value.len())
    }
}

/// Whether Cargo's Git source id names the requested repository and
/// reference. The commit after `#` is Cargo's to choose and lock.
fn git_source_matches(
    source: &str,
    expected_url: &str,
    expected_reference: &config::GitReference,
) -> bool {
    config::GitReference::parse_source(source)
        .is_some_and(|(url, reference)| url == expected_url && &reference == expected_reference)
}

fn canonical_metadata_bytes_budgeted(
    value: &mut Budgeted<Value>,
    allocation: &mut JsonAllocation,
) -> Result<Budgeted<Box<[u8]>>> {
    value.transform(|value, ownership| {
        normalize_metadata(value, ownership, allocation)?;
        canonicalize_metadata_objects(value, allocation)
    })?;
    canonical_json_bytes_budgeted("canonical Cargo JSON", value.value(), allocation)
}

fn canonical_json_bytes_budgeted(
    document: &'static str,
    value: &Value,
    allocation: &mut JsonAllocation,
) -> Result<Budgeted<Box<[u8]>>> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("canonical JSON byte count overflow"))?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value).map_err(|error| Error::Schema {
        document,
        reason: error.to_string().into_boxed_str(),
    })?;
    allocation.retain_with(JsonOwnership::buffer(counter.0), || {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(counter.0)
            .map_err(|source| Error::Allocation {
                operation: document,
                source,
            })?;
        serde_json::to_writer(&mut bytes, value).map_err(|error| Error::Schema {
            document,
            reason: error.to_string().into_boxed_str(),
        })?;
        Ok(bytes.into_boxed_slice())
    })
}

#[derive(Clone, Copy)]
enum CanonicalPart<'value> {
    Value(&'value Value),
    Bool(bool),
    UnitKey(&'value [u8]),
    Dependencies {
        values: &'value [Value],
        keys: &'value [Budgeted<Box<[u8]>>],
    },
}

fn write_json(
    document: &'static str,
    writer: &mut dyn std::io::Write,
    value: &(impl serde::Serialize + ?Sized),
) -> Result<()> {
    serde_json::to_writer(writer, value).map_err(|error| Error::Schema {
        document,
        reason: error.to_string().into_boxed_str(),
    })
}

fn buffered_canonical(
    document: &'static str,
    allocation: &mut JsonAllocation,
    write: impl Fn(&mut dyn std::io::Write, &mut JsonAllocation) -> Result<()>,
) -> Result<Budgeted<Box<[u8]>>> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("canonical unit byte count overflow"))?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut counter = Counter(0);
    write(&mut counter, allocation)?;
    let ownership = JsonOwnership::buffer(counter.0);
    allocation.acquire(ownership)?;
    let result = (|| {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(counter.0)
            .map_err(|source| Error::Allocation {
                operation: document,
                source,
            })?;
        write(&mut bytes, allocation)?;
        if bytes.len() != counter.0 {
            return Err(schema(
                document,
                "canonical byte count changed while writing",
            ));
        }
        Ok(bytes.into_boxed_slice())
    })();
    match result {
        Ok(bytes) => Ok(Budgeted::from_retained(bytes, ownership)),
        Err(error) => {
            allocation.release(ownership)?;
            Err(error)
        }
    }
}

fn write_sorted_canonical<'value>(
    writer: &mut dyn std::io::Write,
    values: impl ExactSizeIterator<Item = &'value Value>,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    let count = values.len();
    let buffer_bytes = std::mem::size_of::<Budgeted<Box<[u8]>>>()
        .checked_mul(count)
        .ok_or_else(|| overflow("canonical Cargo unit sort buffer bytes"))?;
    let scratch = JsonOwnership::collection()
        .checked_add(JsonOwnership::nodes(count))?
        .checked_add(JsonOwnership::buffer(buffer_bytes))?;
    allocation.transform_owned(JsonOwnership::empty(), |allocation| {
        allocation.acquire(scratch)?;
        let mut encoded = Vec::new();
        encoded
            .try_reserve_exact(count)
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        for value in values {
            encoded.push(buffered_canonical(
                "canonical Cargo unit value",
                allocation,
                |writer, allocation| write_canonical_value(writer, value, allocation, limits),
            )?);
        }
        encoded.sort_unstable_by(|left, right| left.value().cmp(right.value()));
        writer
            .write_all(b"[")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for (index, value) in encoded.iter().enumerate() {
            if index != 0 {
                writer
                    .write_all(b",")
                    .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            }
            writer
                .write_all(value.value())
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        }
        writer
            .write_all(b"]")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for value in encoded {
            value.drop_from(allocation)?;
        }
        allocation.release(scratch)
    })
}

fn write_canonical_value(
    writer: &mut dyn std::io::Write,
    value: &Value,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    match value {
        Value::Array(values) => write_sorted_canonical(writer, values.iter(), allocation, limits),
        Value::Object(object) => {
            writer
                .write_all(b"{")
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            for (index, (key, value)) in object.iter().enumerate() {
                if index != 0 {
                    writer.write_all(b",").map_err(|error| {
                        schema("canonical Cargo unit graph", &error.to_string())
                    })?;
                }
                write_json("canonical Cargo unit graph", writer, key)?;
                writer
                    .write_all(b":")
                    .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
                write_canonical_value(writer, value, allocation, limits)?;
            }
            writer
                .write_all(b"}")
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            write_json("canonical Cargo unit graph", writer, value)
        }
    }
}

fn write_part(
    writer: &mut dyn std::io::Write,
    part: CanonicalPart<'_>,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    match part {
        CanonicalPart::Value(value) => write_canonical_value(writer, value, allocation, limits),
        CanonicalPart::Bool(value) => write_json("canonical Cargo unit graph", writer, &value),
        CanonicalPart::UnitKey(bytes) => writer
            .write_all(bytes)
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string())),
        CanonicalPart::Dependencies { values, keys } => {
            write_normalized_dependencies(writer, values, keys, allocation, limits)
        }
    }
}

fn write_merged_object(
    writer: &mut dyn std::io::Write,
    object: &Map<String, Value>,
    replacements: &[(&str, &str, CanonicalPart<'_>)],
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    writer
        .write_all(b"{")
        .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
    let mut first = true;
    let mut retained = object
        .iter()
        .filter(|(key, _)| {
            !replacements
                .iter()
                .any(|(source, output, _)| *source == key.as_str() || *output == key.as_str())
        })
        .peekable();
    let mut replacement = 0;
    loop {
        let retained_key = retained.peek().map(|(key, _)| key.as_str());
        let replacement_key = replacements.get(replacement).map(|(_, output, _)| *output);
        let take_replacement = match (retained_key, replacement_key) {
            (Some(retained), Some(replacement)) => replacement <= retained,
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (None, None) => break,
        };
        if take_replacement {
            if !first {
                writer
                    .write_all(b",")
                    .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            }
            first = false;
            write_json(
                "canonical Cargo unit graph",
                writer,
                replacements[replacement].1,
            )?;
            writer
                .write_all(b":")
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            write_part(writer, replacements[replacement].2, allocation, limits)?;
            replacement += 1;
            continue;
        }
        let (key, value) = retained
            .next()
            .ok_or_else(|| schema("canonical Cargo unit graph", "object merge lost a field"))?;
        if !first {
            writer
                .write_all(b",")
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        }
        first = false;
        write_json("canonical Cargo unit graph", writer, key)?;
        writer
            .write_all(b":")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        write_canonical_value(writer, value, allocation, limits)?;
    }
    writer
        .write_all(b"}")
        .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))
}

/// The indices a unit depends on.
fn unit_dependency_indices(unit: &Value, count: usize) -> Result<Vec<usize>> {
    unit.get("dependencies")
        .and_then(Value::as_array)
        .ok_or_else(|| schema("Cargo unit graph", "unit dependencies are absent"))?
        .iter()
        .map(|dependency| {
            dependency
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|index| usize::try_from(index).ok())
                .filter(|index| *index < count)
                .ok_or_else(|| schema("Cargo unit graph", "dependency index is invalid"))
        })
        .collect()
}

/// Every unit index after the units it depends on.
pub(super) fn dependency_order(units: &[Value]) -> Result<Vec<usize>> {
    const NEW: u8 = 0;
    const OPEN: u8 = 1;
    const DONE: u8 = 2;
    let mut state = vec![NEW; units.len()];
    let mut order = Vec::with_capacity(units.len());
    for root in 0..units.len() {
        if state[root] != NEW {
            continue;
        }
        state[root] = OPEN;
        let mut stack = vec![(
            root,
            unit_dependency_indices(&units[root], units.len())?,
            0_usize,
        )];
        while let Some((index, dependencies, next)) = stack.last_mut() {
            if let Some(&dependency) = dependencies.get(*next) {
                *next += 1;
                // Cargo's graphs have no cycles; an edge back into the
                // open path adds nothing to the order.
                if state[dependency] == NEW {
                    state[dependency] = OPEN;
                    let nested = unit_dependency_indices(&units[dependency], units.len())?;
                    stack.push((dependency, nested, 0));
                }
            } else {
                state[*index] = DONE;
                order.push(*index);
                stack.pop();
            }
        }
    }
    Ok(order)
}

/// Every unit's key. A key names its dependencies' keys, as Cargo's
/// `-C metadata` hashes its dependencies' hashes: a crate built over two
/// variants of one dependency, such as a host and a target build of a crate
/// over two `libc` feature sets, is two units even without `--target`.
fn unit_key_buffers(
    units: &[Value],
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<Vec<Budgeted<Box<[u8]>>>> {
    let mut keys = (0..units.len()).map(|_| None).collect::<Vec<_>>();
    let mut digests: Vec<Option<Digest>> = vec![None; units.len()];
    for index in dependency_order(units)? {
        let mut dependencies = unit_dependency_indices(&units[index], units.len())?
            .into_iter()
            .filter_map(|dependency| digests[dependency])
            .collect::<Vec<_>>();
        dependencies.sort_unstable();
        let key = canonical_unit_key_buffer(
            &units[index],
            &dependencies,
            no_build_std,
            allocation,
            limits,
        )?;
        digests[index] = Some(digest(key.value()));
        keys[index] = Some(key);
    }
    keys.into_iter()
        .map(|key| key.ok_or_else(|| schema("Cargo unit graph", "unit key is absent")))
        .collect()
}

fn canonical_unit_key_buffer(
    unit: &Value,
    dependencies: &[Digest],
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<Budgeted<Box<[u8]>>> {
    let object = unit
        .as_object()
        .ok_or_else(|| schema("Cargo unit graph", "unit is not an object"))?;
    let fields = [
        "features", "is_std", "mode", "pkg_id", "platform", "profile", "target",
    ];
    for field in fields.into_iter().filter(|field| *field != "is_std") {
        if !object.contains_key(field) {
            return Err(schema("Cargo unit graph", &format!("unit lacks `{field}`")));
        }
    }
    let compiler_shipped = is_std(unit, no_build_std)?;
    buffered_canonical(
        "canonical Cargo unit key",
        allocation,
        |writer, allocation| {
            writer
                .write_all(b"{\"dependencies\":[")
                .map_err(|error| schema("canonical Cargo unit key", &error.to_string()))?;
            for (index, dependency) in dependencies.iter().enumerate() {
                let separator = if index == 0 { "" } else { "," };
                let mut hex = String::with_capacity(64);
                for byte in dependency.as_bytes() {
                    use std::fmt::Write as _;
                    let _ = write!(hex, "{byte:02x}");
                }
                write!(writer, "{separator}\"{hex}\"")
                    .map_err(|error| schema("canonical Cargo unit key", &error.to_string()))?;
            }
            writer
                .write_all(b"],")
                .map_err(|error| schema("canonical Cargo unit key", &error.to_string()))?;
            for (index, (field, part)) in [
                ("features", CanonicalPart::Value(&object["features"])),
                ("is_std", CanonicalPart::Bool(compiler_shipped)),
                ("mode", CanonicalPart::Value(&object["mode"])),
                ("pkg_id", CanonicalPart::Value(&object["pkg_id"])),
                ("platform", CanonicalPart::Value(&object["platform"])),
                ("profile", CanonicalPart::Value(&object["profile"])),
                ("target", CanonicalPart::Value(&object["target"])),
            ]
            .into_iter()
            .enumerate()
            {
                if index != 0 {
                    writer
                        .write_all(b",")
                        .map_err(|error| schema("canonical Cargo unit key", &error.to_string()))?;
                }
                write_json("canonical Cargo unit key", writer, field)?;
                writer
                    .write_all(b":")
                    .map_err(|error| schema("canonical Cargo unit key", &error.to_string()))?;
                write_part(writer, part, allocation, limits)?;
            }
            writer
                .write_all(b"}")
                .map_err(|error| schema("canonical Cargo unit key", &error.to_string()))
        },
    )
}

fn write_normalized_dependency(
    writer: &mut dyn std::io::Write,
    dependency: &Value,
    keys: &[Budgeted<Box<[u8]>>],
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    let object = dependency
        .as_object()
        .ok_or_else(|| schema("Cargo unit graph", "dependency is not an object"))?;
    let index = object
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .filter(|index| *index < keys.len())
        .ok_or_else(|| schema("Cargo unit graph", "dependency index is invalid"))?;
    write_merged_object(
        writer,
        object,
        &[("index", "unit", CanonicalPart::UnitKey(keys[index].value()))],
        allocation,
        limits,
    )
}

fn write_normalized_dependencies(
    writer: &mut dyn std::io::Write,
    dependencies: &[Value],
    keys: &[Budgeted<Box<[u8]>>],
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    let count = dependencies.len();
    let scratch = JsonOwnership::collection()
        .checked_add(JsonOwnership::nodes(count))?
        .checked_add(JsonOwnership::buffer(
            std::mem::size_of::<Budgeted<Box<[u8]>>>()
                .checked_mul(count)
                .ok_or_else(|| overflow("canonical Cargo dependency sort buffer bytes"))?,
        ))?;
    allocation.transform_owned(JsonOwnership::empty(), |allocation| {
        allocation.acquire(scratch)?;
        let mut encoded = Vec::new();
        encoded
            .try_reserve_exact(count)
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        for dependency in dependencies {
            encoded.push(buffered_canonical(
                "canonical Cargo dependency",
                allocation,
                |writer, allocation| {
                    write_normalized_dependency(writer, dependency, keys, allocation, limits)
                },
            )?);
        }
        encoded.sort_unstable_by(|left, right| left.value().cmp(right.value()));
        writer
            .write_all(b"[")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for (index, value) in encoded.iter().enumerate() {
            if index != 0 {
                writer
                    .write_all(b",")
                    .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            }
            writer
                .write_all(value.value())
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        }
        writer
            .write_all(b"]")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for value in encoded {
            value.drop_from(allocation)?;
        }
        allocation.release(scratch)
    })
}

fn canonical_normalized_unit_buffer(
    unit: &Value,
    keys: &[Budgeted<Box<[u8]>>],
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<Budgeted<Box<[u8]>>> {
    let object = unit
        .as_object()
        .ok_or_else(|| schema("Cargo unit graph", "unit is not an object"))?;
    let dependencies = object
        .get("dependencies")
        .and_then(Value::as_array)
        .ok_or_else(|| schema("Cargo unit graph", "unit dependencies are absent"))?;
    let compiler_shipped = is_std(unit, no_build_std)?;
    buffered_canonical("canonical Cargo unit", allocation, |writer, allocation| {
        write_merged_object(
            writer,
            object,
            &[
                (
                    "dependencies",
                    "dependencies",
                    CanonicalPart::Dependencies {
                        values: dependencies,
                        keys,
                    },
                ),
                ("is_std", "is_std", CanonicalPart::Bool(compiler_shipped)),
            ],
            allocation,
            limits,
        )
    })
}

fn canonical_unit_write(
    writer: &mut dyn std::io::Write,
    value: &Value,
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<()> {
    allocation.transform_owned(JsonOwnership::empty(), |allocation| {
        let object = value
            .as_object()
            .ok_or_else(|| schema("Cargo unit graph", "root is not an object"))?;
        let units = array(object, "units", "Cargo unit graph")?;
        let roots = array(object, "roots", "Cargo unit graph")?;
        let vector_bytes = std::mem::size_of::<Budgeted<Box<[u8]>>>()
            .checked_mul(units.len().saturating_mul(2))
            .and_then(|bytes| {
                bytes.checked_add(std::mem::size_of::<&Box<[u8]>>().saturating_mul(units.len()))
            })
            .and_then(|bytes| {
                bytes.checked_add(std::mem::size_of::<&[u8]>().saturating_mul(roots.len()))
            })
            .ok_or_else(|| overflow("canonical Cargo unit vector bytes"))?;
        let scratch = JsonOwnership::collection()
            .checked_add(JsonOwnership::nodes(units.len()))?
            .checked_add(JsonOwnership::collection())?
            .checked_add(JsonOwnership::nodes(units.len()))?
            .checked_add(JsonOwnership::collection())?
            .checked_add(JsonOwnership::nodes(units.len()))?
            .checked_add(JsonOwnership::collection())?
            .checked_add(JsonOwnership::nodes(roots.len()))?
            .checked_add(JsonOwnership::buffer(vector_bytes))?;
        allocation.acquire(scratch)?;
        let mut keys = Vec::new();
        let mut normalized = Vec::new();
        keys.try_reserve_exact(units.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        normalized
            .try_reserve_exact(units.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        keys.extend(unit_key_buffers(units, no_build_std, allocation, limits)?);
        let mut unique = keys.iter().map(Budgeted::value).collect::<Vec<_>>();
        unique.sort_unstable();
        if unique.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(schema(
                "Cargo unit graph",
                "ambiguous semantic unit identity",
            ));
        }
        drop(unique);
        for unit in units {
            normalized.push(canonical_normalized_unit_buffer(
                unit,
                &keys,
                no_build_std,
                allocation,
                limits,
            )?);
        }
        normalized.sort_unstable_by(|left, right| left.value().cmp(right.value()));
        let mut root_keys = Vec::new();
        root_keys
            .try_reserve_exact(roots.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        for root in roots {
            let index = root
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .filter(|index| *index < keys.len())
                .ok_or_else(|| schema("Cargo unit graph", "root index is invalid"))?;
            root_keys.push(keys[index].value().as_ref());
        }
        root_keys.sort_unstable();
        writer
            .write_all(b"{\"roots\":[")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for (index, root) in root_keys.iter().enumerate() {
            if index != 0 {
                writer
                    .write_all(b",")
                    .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            }
            writer
                .write_all(root)
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        }
        writer
            .write_all(b"],\"units\":[")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for (index, unit) in normalized.iter().enumerate() {
            if index != 0 {
                writer
                    .write_all(b",")
                    .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
            }
            writer
                .write_all(unit.value())
                .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        }
        writer
            .write_all(b"],\"version\":")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        let version = object
            .get("version")
            .ok_or_else(|| schema("Cargo unit graph", "version is absent"))?;
        write_canonical_value(writer, version, allocation, limits)?;
        writer
            .write_all(b"}")
            .map_err(|error| schema("canonical Cargo unit graph", &error.to_string()))?;
        for unit in normalized {
            unit.drop_from(allocation)?;
        }
        for key in keys {
            key.drop_from(allocation)?;
        }
        allocation.release(scratch)
    })
}

fn canonical_unit_digest_budgeted(
    value: &Value,
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
    limits: &Limits,
) -> Result<Digest> {
    struct Hashing {
        digest: Sha256,
        bytes: usize,
    }
    impl std::io::Write for Hashing {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.bytes = self
                .bytes
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("canonical unit byte count overflow"))?;
            self.digest.update(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hashing = Hashing {
        digest: Sha256::new(),
        bytes: 0,
    };
    canonical_unit_write(&mut hashing, value, no_build_std, allocation, limits)?;
    Ok(Digest(hashing.digest.finalize().into()))
}

#[cfg(test)]
fn canonical_unit_bytes_clone_reference(
    value: Budgeted<Value>,
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
) -> Result<Budgeted<Box<[u8]>>> {
    let consumed = value.ownership();
    allocation.transform_owned_retaining(consumed, |allocation| {
        let (value, _) = value.into_parts();
        let object = value
            .as_object()
            .ok_or_else(|| schema("Cargo unit graph", "root is not an object"))?;
        let units = array(object, "units", "Cargo unit graph")?;
        let mut keys = Vec::new();
        allocation.nodes("canonical Cargo unit key nodes", units.len())?;
        keys.try_reserve_exact(units.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        let mut ordered: Vec<Option<(Value, Digest)>> = (0..units.len()).map(|_| None).collect();
        for index in dependency_order(units)? {
            let mut key = unit_key_budgeted(&units[index], no_build_std, allocation)?;
            let mut dependencies = unit_dependency_indices(&units[index], units.len())?
                .into_iter()
                .filter_map(|dependency| ordered[dependency].as_ref().map(|(_, digest)| *digest))
                .collect::<Vec<_>>();
            dependencies.sort_unstable();
            let hex = dependencies
                .iter()
                .map(|digest| {
                    Value::String(
                        digest
                            .as_bytes()
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect(),
                    )
                })
                .collect();
            key.as_object_mut()
                .ok_or_else(|| schema("Cargo unit graph", "unit key is not an object"))?
                .insert("dependencies".to_owned(), Value::Array(hex));
            canonicalize(&mut key, allocation)?;
            let bytes = json_sort_key(&key, allocation)?;
            ordered[index] = Some((key, digest(&bytes)));
        }
        keys.extend(
            ordered
                .into_iter()
                .map(|key| key.expect("every unit is ordered").0),
        );
        let mut unique = BTreeMap::new();
        allocation.member_nodes("canonical Cargo unit uniqueness nodes", keys.len())?;
        for key in &keys {
            let bytes = json_sort_key(key, allocation)?;
            if unique.insert(bytes, ()).is_some() {
                return Err(schema(
                    "Cargo unit graph",
                    "ambiguous semantic unit identity",
                ));
            }
        }

        let mut normalized_units = Vec::new();
        allocation.nodes("canonical Cargo normalized-unit nodes", units.len())?;
        normalized_units
            .try_reserve_exact(units.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        for unit in units {
            allocation.charge_tree(unit)?;
            let mut unit = unit.clone();
            let compiler_shipped = is_std(&unit, no_build_std)?;
            allocation.member_nodes("canonical Cargo normalized-unit members", 1)?;
            allocation.retained_string(
                "canonical Cargo normalized-unit field bytes",
                "is_std".len(),
            )?;
            unit.as_object_mut()
                .ok_or_else(|| schema("Cargo unit graph", "unit is not an object"))?
                .insert("is_std".to_owned(), Value::Bool(compiler_shipped));
            let dependencies = unit
                .get_mut("dependencies")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| schema("Cargo unit graph", "unit dependencies are absent"))?;
            for dependency in dependencies {
                let dependency = dependency
                    .as_object_mut()
                    .ok_or_else(|| schema("Cargo unit graph", "dependency is not an object"))?;
                let index = dependency
                    .remove("index")
                    .and_then(|index| index.as_u64())
                    .and_then(|index| usize::try_from(index).ok())
                    .filter(|index| *index < keys.len())
                    .ok_or_else(|| schema("Cargo unit graph", "dependency index is invalid"))?;
                allocation.charge_tree(&keys[index])?;
                allocation.member_nodes("canonical Cargo dependency members", 1)?;
                allocation
                    .retained_string("canonical Cargo dependency field bytes", "unit".len())?;
                dependency.insert("unit".to_owned(), keys[index].clone());
            }
            normalized_units.push(unit);
        }
        let root_indices = array(object, "roots", "Cargo unit graph")?;
        let mut roots = Vec::new();
        allocation.nodes("canonical Cargo root nodes", root_indices.len())?;
        roots
            .try_reserve_exact(root_indices.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo unit graph",
                source,
            })?;
        for root in root_indices {
            let index = root
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .filter(|index| *index < keys.len())
                .ok_or_else(|| schema("Cargo unit graph", "root index is invalid"))?;
            allocation.charge_tree(&keys[index])?;
            roots.push(keys[index].clone());
        }
        allocation.member_nodes("canonical Cargo graph object nodes", 3)?;
        allocation.retained_string(
            "canonical Cargo graph field bytes",
            "version".len() + "units".len() + "roots".len(),
        )?;
        let mut normalized = serde_json::json!({
            "version": object.get("version").cloned(),
            "units": normalized_units,
            "roots": roots,
        });
        canonicalize(&mut normalized, allocation)?;
        canonical_json_bytes_budgeted("canonical Cargo unit graph", &normalized, allocation)
    })
}

#[cfg(test)]
fn canonical_metadata_bytes(value: Value) -> Result<Box<[u8]>> {
    let mut allocation = JsonAllocation::empty();
    let ownership = JsonOwnership::tree(&value)?;
    allocation.acquire(ownership)?;
    let mut value = Budgeted::from_retained(value, ownership);
    let bytes = canonical_metadata_bytes_budgeted(&mut value, &mut allocation)?;
    value.drop_from(&mut allocation)?;
    Ok(bytes.into_parts().0)
}

#[cfg(test)]
fn canonical_unit_bytes(value: Value, no_build_std: config::NoBuildStd) -> Result<Box<[u8]>> {
    let limits = Limits::standard();
    let mut allocation = JsonAllocation::empty();
    let ownership = JsonOwnership::tree(&value)?;
    allocation.acquire(ownership)?;
    let mut bytes = Vec::new();
    canonical_unit_write(&mut bytes, &value, no_build_std, &mut allocation, &limits)?;
    allocation.release(ownership)?;
    Ok(bytes.into_boxed_slice())
}

#[cfg(test)]
fn unit_key_budgeted(
    unit: &Value,
    no_build_std: config::NoBuildStd,
    allocation: &mut JsonAllocation,
) -> Result<Value> {
    let object = unit
        .as_object()
        .ok_or_else(|| schema("Cargo unit graph", "unit is not an object"))?;
    let mut key = Map::new();
    let fields = [
        "pkg_id", "target", "profile", "platform", "mode", "features",
    ];
    allocation.member_nodes("canonical Cargo unit-key members", fields.len() + 1)?;
    allocation.retained_string(
        "canonical Cargo unit-key field bytes",
        fields
            .iter()
            .map(|field| field.len())
            .sum::<usize>()
            .saturating_add("is_std".len()),
    )?;
    for field in fields {
        let value = object
            .get(field)
            .ok_or_else(|| schema("Cargo unit graph", &format!("unit lacks `{field}`")))?;
        allocation.charge_tree(value)?;
        key.insert(field.to_owned(), value.clone());
    }
    key.insert(
        "is_std".to_owned(),
        Value::Bool(is_std(unit, no_build_std)?),
    );
    let mut key = Value::Object(key);
    canonicalize(&mut key, allocation)?;
    Ok(key)
}

#[cfg(test)]
fn unit_key(unit: &Value, no_build_std: config::NoBuildStd) -> Result<Value> {
    unit_key_budgeted(unit, no_build_std, &mut JsonAllocation::empty())
}

#[cfg(test)]
fn validate_command_directories(object: &Map<String, Value>, command_target: &Path) -> Result<()> {
    validate_command_directory_pair(object, command_target, command_target)
}

fn validate_command_directory_pair(
    object: &Map<String, Value>,
    command_target: &Path,
    command_build: &Path,
) -> Result<()> {
    let shared = command_target.as_os_str() == command_build.as_os_str();
    let command_target =
        super::normalized_absolute("Cargo command target directory", command_target)?;
    let command_build = if shared {
        None
    } else {
        Some(super::normalized_absolute(
            "Cargo command build directory",
            command_build,
        )?)
    };
    for (field, error_field, expected) in [
        (
            "target_directory",
            "Cargo target directory",
            &command_target,
        ),
        (
            "build_directory",
            "Cargo build directory",
            command_build.as_ref().unwrap_or(&command_target),
        ),
    ] {
        let path = object
            .get(field)
            .and_then(Value::as_str)
            .ok_or_else(|| schema("Cargo metadata", &format!("`{field}` is not a string")))?;
        let path = super::normalized_absolute(error_field, Path::new(path))?;
        if &path != expected {
            return Err(Error::ResolutionDrift {
                command: "metadata",
                field: error_field,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod schema_tests {
    use std::fs;

    use serde_json::{json, Value};

    use crate::cargo::config::{Environment, Provenance};
    use crate::cargo::Limits;

    fn no_build_std() -> crate::cargo::config::NoBuildStd {
        let path = std::env::temp_dir().join(format!(
            "rawr-no-build-std-proof-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).expect("test config root is created");
        let path = fs::canonicalize(&path).expect("test config root is canonical");
        let parallelism =
            crate::process::parallelism::Proof::discover().expect("test parallelism discovers");
        let provenance = Provenance::discover(
            &path,
            None,
            Environment::empty(),
            Some("aarch64-apple-darwin"),
            "dev",
            parallelism,
            &Limits::standard(),
        )
        .expect("ordinary config provenance proves no build-std");
        fs::remove_dir(path).expect("test config root is removed");
        provenance.no_build_std()
    }

    #[test]
    fn pinned_is_std_schema_requires_proof_and_normalizes_absence() {
        let proof = no_build_std();
        let absent = json!({
            "pkg_id": "path+file:///fixture#fixture@0.1.0",
            "target": {},
            "profile": {},
            "platform": "aarch64-apple-darwin",
            "mode": "build",
            "features": [],
            "dependencies": []
        });
        let mut explicit_false = absent.clone();
        explicit_false["is_std"] = Value::Bool(false);
        assert_eq!(
            super::unit_key(&absent, proof).expect("proved absent is_std is non-std"),
            super::unit_key(&explicit_false, proof).expect("explicit false is non-std")
        );
        let absent_graph = json!({"version": 1, "units": [absent.clone()], "roots": [0]});
        let false_graph = json!({"version": 1, "units": [explicit_false], "roots": [0]});
        assert_eq!(
            super::canonical_unit_bytes(absent_graph, proof)
                .expect("proved absent is_std canonicalizes"),
            super::canonical_unit_bytes(false_graph, proof)
                .expect("explicit false is_std canonicalizes")
        );

        let mut explicit_true = absent.clone();
        explicit_true["is_std"] = Value::Bool(true);
        let error = super::unit_key(&explicit_true, proof)
            .expect_err("build-std/sysroot Cargo unit must reject");
        assert!(format!("{error}").contains("build-std/sysroot"));

        let mut invalid = absent;
        invalid["is_std"] = Value::String("false".to_owned());
        let error = super::unit_key(&invalid, proof).expect_err("non-boolean is_std must reject");
        assert!(format!("{error}").contains("not a boolean"));
    }
}

#[cfg(test)]
mod allocation_tests {
    #[cfg(feature = "rustc-driver")]
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::{
        canonical_metadata_bytes_budgeted, canonicalize, parse_owned_json, preflight,
        preflight_from, sort_values, Allocation, JsonAllocation, OWNED_JSON_VALUES,
    };
    #[cfg(feature = "rustc-driver")]
    use super::{BuildGraph, Output, OWNED_REACHABILITY_NODES};
    use crate::cargo::Limits;

    #[test]
    fn prepared_graph_separates_outputs_from_build_scripts() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cargo/unit.rs");
        let source = source.to_str().expect("the fixture source path is UTF-8");
        let profile = json!({
            "name": "dev",
            "opt_level": "0",
            "debuginfo": 2,
            "debug_assertions": true,
            "overflow_checks": true
        });
        let target = |kind: &str, crate_type: &str, name: &str| {
            json!({
                "kind": [kind],
                "crate_types": [crate_type],
                "name": name,
                "src_path": source,
                "edition": "2021"
            })
        };
        let document = json!({
            "version": 1,
            "roots": [1, 2],
            "units": [
                {
                    "pkg_id": "path+file:///fixture#fixture@0.1.0",
                    "target": target("custom-build", "bin", "build-script-build"),
                    "profile": profile,
                    "platform": null,
                    "mode": "build",
                    "features": [],
                    "dependencies": [],
                    "is_std": false
                },
                {
                    "pkg_id": "path+file:///fixture#fixture@0.1.0",
                    "target": target("custom-build", "bin", "build-script-build"),
                    "profile": profile,
                    "platform": "aarch64-apple-darwin",
                    "mode": "run-custom-build",
                    "features": [],
                    "dependencies": [{"index": 0, "extern_crate_name": null}],
                    "is_std": false
                },
                {
                    "pkg_id": "path+file:///fixture#fixture@0.1.0",
                    "target": target("lib", "lib", "fixture"),
                    "profile": profile,
                    "platform": "aarch64-apple-darwin",
                    "mode": "build",
                    "features": [],
                    "dependencies": [{"index": 1, "extern_crate_name": null}],
                    "is_std": false
                }
            ]
        });
        let owned = serde_json::from_value::<super::OwnedUnitDocument>(document)
            .expect("the fixture unit graph deserializes");
        let masks = super::UnitMasks {
            flags: Box::from([super::RETAINED_UNIT; 3]),
        };
        let prepared = super::prepare_owned_graph(
            owned,
            &masks,
            "aarch64-apple-darwin",
            crate::cargo::config::NoBuildStd::fixture(),
        )
        .expect("the unit graph is prepared");
        assert_eq!((prepared.outputs.len(), prepared.scripts.len()), (2, 1));
    }

    /// A library with several crate types (`lib`, `cdylib`, `staticlib`, as
    /// a crate exposing a C ABI declares them) keeps them sorted, as Build
    /// JSON's artifact keys do, so its artifact joins its unit.
    #[test]
    fn prepared_graph_sorts_kinds_and_crate_types_as_build_messages_do() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cargo/unit.rs");
        let source = source.to_str().expect("the fixture source path is UTF-8");
        let document = json!({
            "version": 1,
            "roots": [0],
            "units": [{
                "pkg_id": "registry+https://github.com/rust-lang/crates.io-index#turso_sdk_kit@0.8.3",
                "target": {
                    "kind": ["lib", "cdylib", "staticlib"],
                    "crate_types": ["lib", "cdylib", "staticlib"],
                    "name": "turso_sdk_kit",
                    "src_path": source,
                    "edition": "2021"
                },
                "profile": {
                    "name": "dev",
                    "opt_level": "0",
                    "debuginfo": 2,
                    "debug_assertions": true,
                    "overflow_checks": true
                },
                "platform": "aarch64-apple-darwin",
                "mode": "check",
                "features": [],
                "dependencies": [],
                "is_std": false
            }]
        });
        let owned = serde_json::from_value::<super::OwnedUnitDocument>(document)
            .expect("the fixture unit graph deserializes");
        let masks = super::UnitMasks {
            flags: Box::from([super::RETAINED_UNIT]),
        };
        let prepared = super::prepare_owned_graph(
            owned,
            &masks,
            "aarch64-apple-darwin",
            crate::cargo::config::NoBuildStd::fixture(),
        )
        .expect("the unit graph is prepared");
        let sorted = ["cdylib", "lib", "staticlib"];
        assert_eq!(prepared.outputs[0].target_kinds, sorted);
        assert_eq!(prepared.outputs[0].crate_types, sorted);
    }

    #[test]
    fn retained_transport_moves_buffer_and_keeps_prior_ownership() {
        let mut epoch = Allocation::begin(&Limits::standard());
        let prior = epoch
            .retain_transport(vec![b'p'; 5].into_boxed_slice())
            .expect("prior ownership fits the epoch");
        let bytes = vec![b'x'; 12].into_boxed_slice();
        let pointer = bytes.as_ptr();
        let retained = epoch
            .retain_transport(bytes)
            .expect("the transport buffer moves");
        assert_eq!(retained.bytes().as_ptr(), pointer);
        assert_eq!(epoch.retained.bytes, 17);
        assert_eq!(epoch.retained.total_bytes, 17);
        assert_eq!(epoch.retained.items, 2);
        assert_eq!(prior.bytes(), b"ppppp");
    }

    #[test]
    fn retained_transport_and_parsed_tree_share_one_epoch() {
        let limits = Limits::standard();
        let mut epoch = Allocation::begin(&limits);
        let prior = epoch
            .retain_transport(vec![b'p'; 7].into_boxed_slice())
            .expect("prior work fits");
        let transport = epoch
            .retain_transport(b"\"abc\"".to_vec().into_boxed_slice())
            .expect("five transport bytes fit");
        epoch.retained = preflight_from(
            "retained transport fixture",
            transport.bytes(),
            &limits,
            epoch.retained,
        )
        .expect("three decoded string bytes join the epoch");
        assert_eq!(epoch.retained.bytes, 12);
        assert_eq!(epoch.retained.strings, 3);
        assert_eq!(epoch.retained.total_bytes, 15);
        let _more = epoch
            .retain_transport(vec![0].into_boxed_slice())
            .expect("one more transport byte joins the epoch");
        assert_eq!(epoch.retained.total_bytes, 16);
        assert_eq!(epoch.retained.bytes, 13);
        assert_eq!(prior.bytes().len(), 7);
    }

    #[test]
    fn json_preflight_counts_values_members_and_elements() {
        let limits = Limits::standard();
        let array = preflight("fixture", br#"[1,2,3]"#, &limits).expect("the array preflights");
        assert_eq!((array.values, array.elements, array.items), (4, 3, 8));
        let object = preflight("fixture", br#"{"a":1,"b":2,"c":3}"#, &limits)
            .expect("the object preflights");
        assert_eq!((object.values, object.members, object.items), (4, 3, 8));
    }

    #[test]
    fn json_preflight_counts_decoded_string_bytes_and_refuses_depth() {
        let mut limits = Limits::standard();
        let strings =
            preflight("fixture", br#"["aa","bbb"]"#, &limits).expect("the strings preflight");
        assert_eq!(strings.strings, 5);
        let escaped =
            preflight("fixture", br#""a""#, &limits).expect("an escaped string preflights");
        assert_eq!(escaped.strings, 1, "only the decoded byte is owned");
        // `depth` bounds serde recursion and stays a physical refusal.
        limits.depth = 2;
        preflight("fixture", br#"[[0]]"#, &limits).expect("exact JSON depth seals");
        assert!(matches!(
            preflight("fixture", br#"[[[0]]]"#, &limits),
            Err(crate::Error::Schema {
                document: "fixture",
                ..
            })
        ));
    }

    #[test]
    fn retained_buffers_advance_every_counter_by_the_charge() {
        let mut allocation = JsonAllocation::empty();
        allocation
            .retained_bytes(4)
            .expect("the first buffer is retained");
        let before = allocation;
        allocation
            .retained_bytes(5)
            .expect("the second buffer is retained");
        assert_eq!(
            (allocation.items, allocation.bytes, allocation.total_bytes),
            (before.items + 1, before.bytes + 5, before.total_bytes + 5),
        );
    }

    #[test]
    fn canonicalization_rejects_when_the_cumulative_allocation_is_exhausted() {
        let mut limits = Limits::standard();
        limits.items = 4;
        let bytes = br#"{"a":1}"#;
        let mut allocation =
            preflight("fixture", bytes, &limits).expect("the retained parsed value exactly fits");
        let value = json!({"a": 1});
        let ownership = super::JsonOwnership::tree(&value).expect("fixture ownership measures");
        let mut value = super::Budgeted::from_retained(value, ownership);
        assert!(canonical_metadata_bytes_budgeted(&mut value, &mut allocation).is_err());
    }

    #[test]
    fn canonical_unit_stream_retains_source_and_releases_all_temporaries() {
        let limits = Limits::standard();
        let value = json!({
            "version": 1,
            "units": [{
                "pkg_id": "path+file:///fixture#fixture@0.1.0",
                "target": {},
                "profile": {},
                "platform": "aarch64-apple-darwin",
                "mode": "build",
                "features": [],
                "dependencies": [{
                    "index": 0,
                    "extern_crate_name": "fixture",
                    "public": false
                }],
                "is_std": false
            }],
            "roots": [0]
        });
        let ownership = super::JsonOwnership::tree(&value).expect("source ownership measures");
        let mut allocation = JsonAllocation::empty();
        allocation
            .acquire(ownership)
            .expect("source ownership fits");
        let expected = super::canonical_unit_bytes_clone_reference(
            super::Budgeted::from_retained(value.clone(), ownership),
            crate::cargo::config::NoBuildStd::fixture(),
            &mut {
                let mut reference = JsonAllocation::empty();
                reference
                    .acquire(ownership)
                    .expect("reference source ownership fits");
                reference
            },
        )
        .expect("clone-shaped reference canonicalization seals");
        let actual = super::canonical_unit_digest_budgeted(
            &value,
            crate::cargo::config::NoBuildStd::fixture(),
            &mut allocation,
            &limits,
        )
        .expect("borrowed canonical unit stream seals");
        assert_eq!(actual, super::digest(expected.value()));
        assert_eq!(allocation.retained_ownership(), ownership);
        allocation
            .release(ownership)
            .expect("source ownership releases");
        assert_eq!(
            allocation.full_usage(),
            JsonAllocation::empty().full_usage()
        );
    }

    #[test]
    fn unit_masks_precharge_one_bounded_buffer_and_release_exactly() {
        let value = json!({
            "units": [
                {
                    "mode": "build",
                    "dependencies": [{"index": 1}],
                    "is_std": false
                },
                {
                    "mode": "build",
                    "dependencies": [],
                    "is_std": false
                },
                {
                    "mode": "run-custom-build",
                    "dependencies": [],
                    "is_std": false
                }
            ]
        });
        let extraction = std::collections::BTreeMap::from([("rawr_iced", 0)]);
        let exercise = || {
            let mut allocation = JsonAllocation::empty();
            let masks = super::unit_masks(
                &value,
                &extraction,
                crate::cargo::config::NoBuildStd::fixture(),
                &mut allocation,
            )?;
            assert!(masks.value().retained(0));
            assert!(masks.value().retained(1));
            assert!(!masks.value().retained(2));
            assert!(masks.value().extraction(0));
            assert!(!masks.value().extraction(1));
            let owned = masks.ownership();
            masks.drop_from(&mut allocation)?;
            assert_eq!(
                allocation.full_usage(),
                JsonAllocation::empty().full_usage()
            );
            Ok::<_, crate::Error>(owned)
        };

        let owned = exercise().expect("one unit mask seals and releases");
        assert!(owned.items > 0, "the mask precharges one buffer");
    }

    #[test]
    fn failed_canonical_unit_transform_releases_only_its_owned_scope() {
        let limits = Limits::standard();
        let mut allocation = JsonAllocation::empty();
        let prior = allocation
            .retain_with(super::JsonOwnership::string(5), || {
                Ok::<_, crate::Error>(Box::<str>::from("prior"))
            })
            .expect("prior ownership fits");
        let before = allocation;
        let value = json!({
            "version": 1,
            "units": [{
                "pkg_id": "path+file:///fixture#fixture@0.1.0",
                "target": {},
                "profile": {},
                "platform": "aarch64-apple-darwin",
                "mode": "build",
                "features": [],
                "dependencies": [{"index": 1}],
                "is_std": false
            }],
            "roots": [0]
        });
        let ownership = super::JsonOwnership::tree(&value).expect("source ownership measures");
        allocation
            .acquire(ownership)
            .expect("source ownership fits");
        assert!(super::canonical_unit_digest_budgeted(
            &value,
            crate::cargo::config::NoBuildStd::fixture(),
            &mut allocation,
            &limits,
        )
        .is_err());
        allocation
            .release(ownership)
            .expect("failed source ownership releases");
        assert_eq!(allocation.full_usage(), before.full_usage());
        assert_eq!(allocation.strings, prior.value().len());
    }

    #[test]
    fn metadata_and_build_graph_fanout_share_owned_counters() {
        let mut allocation = JsonAllocation::empty();
        allocation
            .member_nodes("metadata package-map nodes", 2)
            .and_then(|()| allocation.nodes("metadata feature nodes", 3))
            .and_then(|()| allocation.retained_string("metadata retained strings", 5))
            .and_then(|()| allocation.member_nodes("Build artifact-map nodes", 2))
            .and_then(|()| allocation.nodes("Build output/cfg nodes", 3))
            .and_then(|()| allocation.retained_string("Build retained strings", 7))
            .expect("the Metadata/BuildGraph fanout is charged");
        assert_eq!(allocation.members + allocation.elements, 10);
        assert_eq!(allocation.items, 12);
        assert_eq!(allocation.strings, 12);
    }

    #[test]
    fn metadata_and_unit_raw_and_domain_ownership_share_one_allocation() {
        const METADATA: &[u8] = br#"{"metadata":"mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm"}"#;
        const UNIT: &[u8] = br#"[{"unit":"uuuuuuuuuuuuuuuuuuuuuuuuuuuuuuuu"}]"#;
        let limits = Limits::standard();
        OWNED_JSON_VALUES.with(|owned| owned.set(0));
        let metadata = preflight("Cargo metadata", METADATA, &limits).expect("metadata preflights");
        let _metadata = parse_owned_json("Cargo metadata", METADATA).expect("metadata parses");
        let mut allocation = metadata;
        allocation
            .member_nodes("Metadata domain map", 1)
            .expect("the domain map is charged");
        allocation
            .retained_string("Metadata domain identity", 8)
            .expect("the domain identity is charged");
        let domain = allocation;
        let allocation = preflight_from("Cargo unit graph", UNIT, &limits, allocation)
            .expect("the unit graph preflights into the same allocation");
        let _unit = parse_owned_json("Cargo unit graph", UNIT).expect("the unit graph parses");
        assert_eq!(OWNED_JSON_VALUES.with(std::cell::Cell::get), 2);
        assert!(domain.total_bytes > metadata.total_bytes);
        assert!(allocation.total_bytes > domain.total_bytes);
        assert!(allocation.items > domain.items);
    }

    #[test]
    fn provisional_scope_releases_exact_delta_and_retains_prior_ownership_once() {
        let limits = Limits::standard();
        let mut epoch = Allocation::begin(&limits);
        let prior = epoch
            .retained
            .retain_with(super::JsonOwnership::string(5), || {
                Ok::<_, crate::Error>(Box::<str>::from("prior"))
            })
            .expect("prior ownership fits");
        let starting = epoch.usage();
        let mut checkpoint = epoch
            .begin_provisional()
            .expect("one provisional scope opens");
        let temporary = epoch
            .retained
            .retain_with(super::JsonOwnership::string(9), || {
                Ok::<_, crate::Error>(Box::<str>::from("temporary"))
            })
            .expect("temporary ownership fits");
        assert_eq!(epoch.usage().strings, 14);
        drop(temporary);
        epoch
            .release_provisional(&mut checkpoint)
            .expect("the exact temporary delta releases");
        assert_eq!(epoch.usage().full_usage(), starting.full_usage());
        assert_eq!(epoch.usage().strings, prior.value().len());
        assert_eq!(epoch.usage().peak_usage().2, 14);
        assert!(panics(|| {
            let _ = epoch.release_provisional(&mut checkpoint);
        }));
    }

    /// Whether `body` panics: misusing a provisional scope is a rawr bug.
    fn panics(body: impl FnOnce()) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).is_err()
    }

    #[test]
    fn provisional_scope_rejects_nested_wrong_epoch_and_consumed_tokens() {
        let limits = Limits::standard();
        let mut first = Allocation::begin(&limits);
        let mut checkpoint = first.begin_provisional().expect("the first scope opens");
        assert!(panics(|| {
            let _ = first.begin_provisional();
        }));

        let mut second = Allocation::begin(&limits);
        assert!(panics(|| {
            let _ = second.release_provisional(&mut checkpoint);
        }));
        assert!(panics(|| {
            let _ = first.release_provisional(&mut checkpoint);
        }));
        assert!(second.begin_provisional().is_ok());
    }

    #[test]
    fn provisional_scope_releases_partial_error_ownership_after_values_drop() {
        let limits = Limits::standard();
        let mut epoch = Allocation::begin(&limits);
        let starting = epoch.usage();
        let mut checkpoint = epoch
            .begin_provisional()
            .expect("the error-path scope opens");
        let partial = epoch
            .retained
            .retain_with(super::JsonOwnership::string(7), || {
                Ok::<_, crate::Error>(Box::<str>::from("partial"))
            })
            .expect("partial provisional value fits");
        let failed = Err::<(), _>(crate::Error::Request {
            reason: "fails after allocation".into(),
        });
        drop(partial);
        epoch
            .release_provisional(&mut checkpoint)
            .expect("error cleanup releases the dropped partial value");
        assert!(failed.is_err());
        assert_eq!(epoch.usage().full_usage(), starting.full_usage());
        assert!(panics(|| {
            let _ = epoch.release_provisional(&mut checkpoint);
        }));
    }

    #[test]
    fn provisional_release_and_versioned_metadata_unit_share_one_epoch() {
        const SEED: &[u8] =
            b"version = 4\n\n[[package]]\nname = \"rawr-iced\"\nversion = \"0.1.0\"\n";
        const METADATA_TEMPLATE: &str = r#"{
            "packages": [
                {
                    "id": "path+file:///work/rawr#rawr-resolution-harness@0.0.0",
                    "name": "rawr-resolution-harness",
                    "version": "0.0.0",
                    "source": null,
                    "checksum": null,
                    "manifest_path": "/work/rawr/Cargo.toml",
                    "dependencies": [],
                    "targets": [{
                        "kind": ["lib"],
                        "crate_types": ["lib"],
                        "name": "rawr_resolution_harness",
                        "src_path": "/work/rawr/src/lib.rs",
                        "edition": "2024"
                    }]
                },
                {
                    "id": "path+file:///work/rawr/importer#rawr-iced@0.1.0",
                    "name": "rawr-iced",
                    "version": "0.1.0",
                    "source": null,
                    "checksum": null,
                    "manifest_path": "/work/rawr/importer/Cargo.toml",
                    "dependencies": [],
                    "targets": [{
                        "kind": ["lib"],
                        "crate_types": ["lib"],
                        "name": "rawr_iced",
                        "src_path": "/work/rawr/importer/src/lib.rs",
                        "edition": "2024"
                    }]
                }
            ],
            "workspace_members": ["path+file:///work/rawr#rawr-resolution-harness@0.0.0"],
            "workspace_default_members": ["path+file:///work/rawr#rawr-resolution-harness@0.0.0"],
            "resolve": {
                "root": "path+file:///work/rawr#rawr-resolution-harness@0.0.0",
                "nodes": [
                    {
                        "id": "path+file:///work/rawr#rawr-resolution-harness@0.0.0",
                        "dependencies": [],
                        "deps": [],
                        "features": []
                    },
                    {
                        "id": "path+file:///work/rawr/importer#rawr-iced@0.1.0",
                        "dependencies": [],
                        "deps": [],
                        "features": ["fixture"]
                    }
                ]
            },
            "workspace_root": "/work/rawr",
            "target_directory": "/work/rawr/target",
            "build_directory": "/work/rawr/target",
            "version": 1,
            "metadata": null
        }"#;
        const UNIT_TEMPLATE: &str = r#"{
            "version": 1,
            "units": [
                {
                    "pkg_id": "path+file:///work/rawr#rawr-resolution-harness@0.0.0",
                    "target": {
                        "kind": ["lib"],
                        "crate_types": ["lib"],
                        "name": "rawr_resolution_harness",
                        "src_path": "/work/rawr/src/lib.rs",
                        "edition": "2024"
                    },
                    "profile": {
                        "name": "dev",
                        "opt_level": "0",
                        "debuginfo": 2,
                        "debug_assertions": true,
                        "overflow_checks": true
                    },
                    "platform": "aarch64-apple-darwin",
                    "mode": "build",
                    "features": [],
                    "dependencies": [],
                    "is_std": false
                },
                {
                    "pkg_id": "path+file:///work/rawr/importer#rawr-iced@0.1.0",
                    "target": {
                        "kind": ["lib"],
                        "crate_types": ["lib"],
                        "name": "rawr_iced",
                        "src_path": "/work/rawr/importer/src/lib.rs",
                        "edition": "2024"
                    },
                    "profile": {
                        "name": "dev",
                        "opt_level": "0",
                        "debuginfo": 2,
                        "debug_assertions": true,
                        "overflow_checks": true
                    },
                    "platform": "aarch64-apple-darwin",
                    "mode": "build",
                    "features": ["fixture"],
                    "dependencies": [],
                    "is_std": false
                }
            ],
            "roots": [0]
        }"#;

        // The fixture names this workspace: its manifests are read from disk,
        // so the universe's root package borrows the importer's directory.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let root_text = root.to_str().unwrap();
        let metadata_bytes = METADATA_TEMPLATE
            .replace("/work/rawr", root_text)
            .into_bytes();
        let unit_bytes = UNIT_TEMPLATE.replace("/work/rawr", root_text).into_bytes();
        let target = root.join("target");
        let standard = Limits::standard();
        let definition = crate::cargo::universe::Definition::fixture_authenticated(SEED);
        // Two large unknown fields fit the original DOM, but leave less space
        // than the first typed package needs. Preserve them in both canonical
        // output and the optional observation without a second whole DOM.
        let mut padded: serde_json::Value = serde_json::from_slice(&metadata_bytes).unwrap();
        for package in padded["packages"].as_array_mut().unwrap() {
            package["unknown_retained"] = serde_json::Value::String(String::new());
        }
        const PRIOR: usize = 256;
        let baseline = super::JsonOwnership::tree(&padded).unwrap().strings;
        let padding = standard.string_bytes - PRIOR - 64 - baseline;
        padded["packages"][0]["unknown_retained"] =
            serde_json::Value::String("x".repeat(padding / 2));
        padded["packages"][1]["unknown_retained"] =
            serde_json::Value::String("y".repeat(padding - padding / 2));
        let bytes = serde_json::to_vec(&padded).unwrap();
        let expected = super::canonical_metadata_bytes(padded.clone()).unwrap();
        for observed in [false, true] {
            let mut epoch = Allocation::begin(&standard);
            let prior = epoch
                .retained
                .retain_with(
                    super::JsonOwnership::string(PRIOR),
                    || Ok("p".repeat(PRIOR)),
                )
                .unwrap();
            let before = epoch.retained.retained_ownership();
            let mut legacy =
                preflight_from("Cargo metadata", &bytes, &standard, epoch.retained).unwrap();
            // The legacy whole-DOM path owns more strings than the standard
            // figure; the compacting path below stays well under it without a
            // second whole DOM.
            super::parse_package_budgeted(&padded["packages"][0], &mut legacy)
                .expect("the legacy whole-DOM path admits the typed package");
            assert!(legacy.strings > standard.string_bytes);
            let mut scope = epoch.begin_provisional().unwrap();
            let (metadata, observation) = super::Metadata::parse_observed(
                &bytes,
                &[],
                &standard,
                1,
                &target,
                &target,
                &mut epoch,
                observed.then_some(&definition),
            )
            .expect("near-cap complete metadata and typed owner coexist after compaction");
            assert_eq!(metadata.canonical.as_ref(), expected.as_ref());
            assert_eq!(observation.is_some(), observed);
            assert!(epoch.retained.strings < standard.string_bytes / 2);
            drop(metadata);
            drop(observation);
            epoch.release_provisional(&mut scope).unwrap();
            assert_eq!(epoch.retained.retained_ownership(), before);
            prior.drop_from(&mut epoch.retained).unwrap();
            assert_eq!(epoch.retained.full_usage(), (0, 0, 0, 0));
        }
        let exercise = |limits: &Limits, prior_bytes: Option<usize>| {
            OWNED_JSON_VALUES.with(|owned| owned.set(0));
            let mut epoch = Allocation::begin(limits);
            let _prior = prior_bytes
                .map(|bytes| {
                    epoch
                        .retained
                        .retain_with(super::JsonOwnership::string(bytes), || {
                            String::from_utf8(vec![b'p'; bytes])
                                .map(String::into_boxed_str)
                                .map_err(|error| crate::Error::Schema {
                                    document: "prior allocation fixture",
                                    reason: error.to_string().into_boxed_str(),
                                })
                        })
                })
                .transpose()?;
            let mut provisional = epoch.begin_provisional()?;
            let provisional_metadata =
                super::Metadata::parse(&metadata_bytes, &[], limits, 1, &target, &mut epoch)?;
            let provisional_selected = provisional_metadata.selections(&[], &mut epoch)?;
            drop(provisional_selected);
            drop(provisional_metadata);
            epoch.release_provisional(&mut provisional)?;
            let (metadata, observation) = super::Metadata::parse_versioned(
                &metadata_bytes,
                &[],
                limits,
                1,
                &target,
                &mut epoch,
                &definition,
            )?;
            let (_graph, _metadata_proof, _unit_proof) = super::BuildGraph::parse_versioned(
                &unit_bytes,
                &metadata,
                limits,
                1,
                crate::cargo::config::NoBuildStd::fixture(),
                "dev",
                "aarch64-apple-darwin",
                &mut epoch,
                &definition,
                observation,
            )?;
            Ok::<_, crate::Error>((epoch.usage(), OWNED_JSON_VALUES.with(std::cell::Cell::get)))
        };

        let (usage, owned) =
            exercise(&standard, None).expect("the versioned typed path authenticates");
        assert_eq!(
            owned, 7,
            "three source documents, two saved packages, and one streamed package/resolve row pair parse"
        );
        let peak = usage.peak_usage();

        let prior_bytes = standard
            .string_bytes
            .saturating_sub(peak.2)
            .min(standard.json_bytes.saturating_sub(peak.1));
        let (near_cap, owned) = exercise(&standard, Some(prior_bytes))
            .expect("prior live ownership plus released provisional and final proof fit");
        assert_eq!(owned, 7);
        assert_eq!(near_cap.peak_usage().2, standard.string_bytes);
    }

    #[test]
    fn initial_post_and_publication_json_advance_one_epoch() {
        const INITIAL: &[u8] = br#"{"initial":"aaaaaaaa"}"#;
        const POST: &[u8] = br#"{"post":"bbbbbbbb"}"#;
        const PUBLICATION: &[u8] = br#"{"publication":"cccccccc"}"#;
        let limits = Limits::standard();
        OWNED_JSON_VALUES.with(|owned| owned.set(0));
        let mut epoch = Allocation::begin(&limits);
        for (document, bytes) in [
            ("initial metadata", INITIAL),
            ("post metadata", POST),
            ("publication metadata", PUBLICATION),
        ] {
            let before = epoch.usage().full_usage();
            let next = preflight_from(document, bytes, &limits, epoch.retained)
                .expect("each document preflights into the epoch");
            let _owned = parse_owned_json(document, bytes).expect("each document parses");
            epoch.retained = next;
            assert_ne!(
                epoch.usage().full_usage(),
                before,
                "each document advances the epoch"
            );
        }
        epoch
            .retained
            .member_nodes("root selection map nodes", 2)
            .expect("the selection map is charged");
        epoch
            .retained
            .nodes("alias group vector nodes", 3)
            .expect("the alias groups are charged");
        assert_eq!(OWNED_JSON_VALUES.with(std::cell::Cell::get), 3);
    }

    #[test]
    fn two_live_documents_keep_every_owned_category_cumulative() {
        const FIRST: &[u8] = br#"{"a":["aaaa"]}"#;
        const SECOND: &[u8] = br#"{"b":["bbbb"]}"#;
        let exercise = |limits: &Limits| {
            OWNED_JSON_VALUES.with(|owned| owned.set(0));
            let first = preflight("first document", FIRST, limits)?;
            let _first = parse_owned_json("first document", FIRST)?;
            let mut allocation = preflight_from("second document", SECOND, limits, first)?;
            let _second = parse_owned_json("second document", SECOND)?;
            allocation.retained_bytes(6)?;
            Ok::<_, crate::Error>((allocation, OWNED_JSON_VALUES.with(std::cell::Cell::get)))
        };

        let standard = Limits::standard();
        let (usage, owned) = exercise(&standard).expect("two live documents measure");
        assert_eq!(owned, 2);
        assert_eq!(usage.values, 6);
        assert_eq!(usage.members, 2);
        assert_eq!(usage.elements, 2);
        assert_eq!(usage.strings, 10);
        assert_eq!(usage.containers, 4);
        assert_eq!(usage.bytes, 6);
    }

    #[test]
    fn three_live_documents_keep_every_owned_category_cumulative() {
        const DOCUMENTS: [(&str, &[u8]); 3] = [
            ("first document", br#"{"a":["aaaa"]}"#),
            ("second document", br#"{"b":["bbbb"]}"#),
            ("third document", br#"{"c":["cccc"]}"#),
        ];
        let exercise = |limits: &Limits| {
            OWNED_JSON_VALUES.with(|owned| owned.set(0));
            let mut allocation = JsonAllocation::empty();
            let mut owned_documents = Vec::with_capacity(DOCUMENTS.len());
            for (document, bytes) in DOCUMENTS {
                allocation = preflight_from(document, bytes, limits, allocation)?;
                owned_documents.push(parse_owned_json(document, bytes)?);
            }
            allocation.retained_bytes(9)?;
            assert_eq!(owned_documents.len(), DOCUMENTS.len());
            Ok::<_, crate::Error>((allocation, OWNED_JSON_VALUES.with(std::cell::Cell::get)))
        };

        let standard = Limits::standard();
        let (usage, owned) = exercise(&standard).expect("the many-document epoch measures");
        assert_eq!(owned, 3);
        assert_eq!(usage.values, 9);
        assert_eq!(usage.members, 3);
        assert_eq!(usage.elements, 3);
        assert_eq!(usage.strings, 15);
        assert_eq!(usage.containers, 6);
        assert_eq!(usage.bytes, 9);
    }

    #[cfg(feature = "rustc-driver")]
    #[test]
    fn high_fanout_reachability_charges_every_transient_node_before_growth() {
        let mut dependencies = Vec::new();
        dependencies
            .try_reserve_exact(128)
            .expect("fixture dependency storage reserves");
        for index in 0..128 {
            dependencies.push(format!("leaf-{index}").into_boxed_str());
        }
        let root = Output::fixture(
            "path+file:///fixture#fixture@0.1.0",
            "/fixture/src/lib.rs",
            "fixture",
            "lib",
            "rlib",
        )
        .with_fixture_semantic_key("root")
        .with_fixture_dependencies(dependencies.into_boxed_slice());
        let graph = BuildGraph::fixture_artifacts(Box::from([root]));
        let roots = BTreeSet::from(["root"]);
        let usage = graph
            .artifact_reachable_allocation(&roots)
            .expect("standard high-fanout traversal measures");

        assert!(!graph
            .artifact_reachable(&roots, "absent")
            .expect("the high-fanout traversal completes"));
        let traversed_usage = graph
            .artifact_reachable_allocation(&roots)
            .expect("the repeated traversal measures");
        assert_eq!(traversed_usage.items, usage.items);
    }

    #[cfg(feature = "rustc-driver")]
    #[test]
    fn cargo_checkpoints_precede_high_fanout_reachability_ownership() {
        const DOCUMENTS: [(&str, &[u8]); 2] = [
            ("Cargo metadata", br#"{"metadata":"aaaaaaaa"}"#),
            ("Cargo unit graph", br#"{"unit":"bbbbbbbb"}"#),
        ];
        let exercise = |limits: &Limits| {
            OWNED_JSON_VALUES.with(|owned| owned.set(0));
            OWNED_REACHABILITY_NODES.with(|owned| owned.set(0));
            let mut epoch = Allocation::begin(limits);
            for (document, bytes) in DOCUMENTS {
                let next = preflight_from(document, bytes, limits, epoch.retained)?;
                let _owned = parse_owned_json(document, bytes)?;
                epoch.retained = next;
            }

            let mut dependencies = Vec::new();
            dependencies
                .try_reserve_exact(128)
                .expect("fixture dependency storage reserves");
            for index in 0..128 {
                dependencies.push(format!("leaf-{index}").into_boxed_str());
            }
            let root = Output::fixture(
                "path+file:///fixture#fixture@0.1.0",
                "/fixture/src/lib.rs",
                "fixture",
                "lib",
                "rlib",
            )
            .with_fixture_semantic_key("root")
            .with_fixture_dependencies(dependencies.into_boxed_slice());
            let mut graph = BuildGraph::fixture_artifacts(Box::from([root]));
            graph.bind_reachability(&epoch, limits)?;
            let roots = BTreeSet::from(["root"]);
            let usage = graph.artifact_reachable_allocation(&roots)?;
            Ok::<_, crate::Error>((
                usage,
                OWNED_JSON_VALUES.with(std::cell::Cell::get),
                OWNED_REACHABILITY_NODES.with(std::cell::Cell::get),
            ))
        };

        let standard = Limits::standard();
        let (_, json_owned, reachability_owned) =
            exercise(&standard).expect("the full live sequence measures");
        assert_eq!(json_owned, 2);
        assert!(reachability_owned > 128);
    }

    #[test]
    fn sortable_array_destination_sorts_in_place() {
        let mut value = json!([1]);
        let mut allocation = JsonAllocation::empty();
        sort_values(&mut value, &mut allocation)
            .expect("temporary and destination array nodes are charged");
        assert_eq!(value, json!([1]));
    }

    #[test]
    fn recursive_array_destination_canonicalizes_in_place() {
        let mut value = json!([1]);
        let mut allocation = JsonAllocation::empty();
        canonicalize(&mut value, &mut allocation)
            .expect("recursive temporary and destination nodes are charged");
        assert_eq!(value, json!([1]));
    }
}

fn normalize_metadata(
    value: &mut Value,
    ownership: &mut JsonOwnership,
    allocation: &mut JsonAllocation,
) -> Result<()> {
    let object = value
        .as_object_mut()
        .ok_or_else(|| schema("Cargo metadata", "root is not an object"))?;
    for field in ["target_directory", "build_directory"] {
        let slot = object
            .get_mut(field)
            .ok_or_else(|| schema("Cargo metadata", &format!("missing `{field}`")))?;
        let previous = slot
            .as_str()
            .ok_or_else(|| schema("Cargo metadata", &format!("`{field}` is not a string")))?;
        let released = JsonOwnership::string_bytes(previous.len());
        let acquired = JsonOwnership::string_bytes("$CARGO_COMMAND_TARGET".len());
        allocation.acquire(acquired)?;
        let previous = std::mem::replace(slot, Value::String("$CARGO_COMMAND_TARGET".to_owned()));
        drop(previous);
        allocation.release(released)?;
        *ownership = ownership.checked_sub(released)?.checked_add(acquired)?;
    }
    // Cargo lists a dependency kind twice while it writes the lock for a
    // package reached through a patch, and once when it reads the written
    // lock. Both describe the same graph, so they canonicalize alike.
    if let Some(nodes) = object
        .get_mut("resolve")
        .and_then(Value::as_object_mut)
        .and_then(|resolve| resolve.get_mut("nodes"))
        .and_then(Value::as_array_mut)
    {
        for node in nodes {
            let Some(dependencies) = node.get_mut("deps").and_then(Value::as_array_mut) else {
                continue;
            };
            for dependency in dependencies {
                let Some(kinds) = dependency
                    .get_mut("dep_kinds")
                    .and_then(Value::as_array_mut)
                else {
                    continue;
                };
                let mut index = 1;
                while index < kinds.len() {
                    if kinds[..index].contains(&kinds[index]) {
                        let duplicate = kinds.remove(index);
                        let released = JsonOwnership::tree(&duplicate)?;
                        drop(duplicate);
                        allocation.release(released)?;
                        *ownership = ownership.checked_sub(released)?;
                    } else {
                        index += 1;
                    }
                }
            }
        }
    }
    sort_metadata_field(object, "workspace_members", allocation)?;
    sort_metadata_field(object, "workspace_default_members", allocation)?;
    if let Some(packages) = object.get_mut("packages").and_then(Value::as_array_mut) {
        for package in packages {
            let package = package
                .as_object_mut()
                .ok_or_else(|| schema("Cargo metadata", "package is not an object"))?;
            sort_metadata_field(package, "dependencies", allocation)?;
            sort_metadata_field(package, "targets", allocation)?;
            if let Some(dependencies) = package
                .get_mut("dependencies")
                .and_then(Value::as_array_mut)
            {
                for dependency in dependencies {
                    if let Some(dependency) = dependency.as_object_mut() {
                        sort_metadata_field(dependency, "features", allocation)?;
                    }
                }
            }
            if let Some(targets) = package.get_mut("targets").and_then(Value::as_array_mut) {
                for target in targets {
                    if let Some(target) = target.as_object_mut() {
                        for field in ["kind", "crate_types", "required_features"] {
                            sort_metadata_field(target, field, allocation)?;
                        }
                    }
                }
            }
            if let Some(features) = package.get_mut("features").and_then(Value::as_object_mut) {
                for members in features.values_mut() {
                    sort_metadata_values(members, allocation)?;
                }
            }
        }
        sort_metadata_field(object, "packages", allocation)?;
    }
    if let Some(resolve) = object.get_mut("resolve").and_then(Value::as_object_mut) {
        sort_metadata_field(resolve, "nodes", allocation)?;
        if let Some(nodes) = resolve.get_mut("nodes").and_then(Value::as_array_mut) {
            for node in nodes {
                let node = node
                    .as_object_mut()
                    .ok_or_else(|| schema("Cargo metadata", "resolve node is not an object"))?;
                for field in ["deps", "dependencies", "features"] {
                    sort_metadata_field(node, field, allocation)?;
                }
                if let Some(dependencies) = node.get_mut("deps").and_then(Value::as_array_mut) {
                    for dependency in dependencies {
                        if let Some(dependency) = dependency.as_object_mut() {
                            sort_metadata_field(dependency, "dep_kinds", allocation)?;
                        }
                    }
                }
            }
        }
        sort_metadata_field(resolve, "nodes", allocation)?;
    }
    Ok(())
}

fn sort_metadata_field(
    object: &mut Map<String, Value>,
    field: &str,
    allocation: &mut JsonAllocation,
) -> Result<()> {
    if let Some(value) = object.get_mut(field) {
        sort_metadata_values(value, allocation)?;
    }
    Ok(())
}

fn sort_metadata_values(value: &mut Value, allocation: &mut JsonAllocation) -> Result<()> {
    let Some(values) = value.as_array_mut() else {
        return Ok(());
    };
    for value in values.iter_mut() {
        canonicalize_metadata_objects(value, allocation)?;
    }
    let scratch = values.iter().try_fold(
        JsonOwnership::collection()
            .checked_add(JsonOwnership::nodes(values.len()))?
            .checked_add(JsonOwnership::collection())?
            .checked_add(JsonOwnership::nodes(values.len()))?,
        |ownership, value| {
            ownership.checked_add(JsonOwnership::buffer(canonical_json_size(
                "canonical Cargo JSON",
                value,
            )?))
        },
    )?;
    let sorted = allocation.with_scratch(scratch, || {
        let mut keyed = Vec::new();
        keyed
            .try_reserve_exact(values.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo JSON",
                source,
            })?;
        for value in std::mem::take(values) {
            keyed.push((canonical_json_key("canonical Cargo JSON", &value)?, value));
        }
        keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let mut sorted = Vec::new();
        sorted
            .try_reserve_exact(keyed.len())
            .map_err(|source| Error::Allocation {
                operation: "canonical Cargo JSON",
                source,
            })?;
        sorted.extend(keyed.into_iter().map(|(_, value)| value));
        Ok(sorted)
    })?;
    *values = sorted;
    Ok(())
}

fn canonicalize_metadata_objects(value: &mut Value, allocation: &mut JsonAllocation) -> Result<()> {
    match value {
        Value::Array(values) => {
            for value in values {
                canonicalize_metadata_objects(value, allocation)?;
            }
        }
        Value::Object(object) => {
            for value in object.values_mut() {
                canonicalize_metadata_objects(value, allocation)?;
            }
            let scratch = JsonOwnership::collection()
                .checked_add(JsonOwnership::nodes(object.len()))?
                .checked_add(JsonOwnership::collection())?
                .checked_add(JsonOwnership::members(object.len()))?;
            let sorted = allocation.with_scratch(scratch, || {
                let retained = std::mem::take(object);
                let mut keyed = Vec::new();
                keyed
                    .try_reserve_exact(retained.len())
                    .map_err(|source| Error::Allocation {
                        operation: "canonical Cargo JSON",
                        source,
                    })?;
                keyed.extend(retained);
                keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                let mut sorted = Map::new();
                sorted.extend(keyed);
                Ok(sorted)
            })?;
            *object = sorted;
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
    Ok(())
}

fn canonical_json_size(document: &'static str, value: &Value) -> Result<usize> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("canonical JSON byte count overflow"))?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value).map_err(|error| Error::Schema {
        document,
        reason: error.to_string().into_boxed_str(),
    })?;
    Ok(counter.0)
}

fn canonical_json_key(document: &'static str, value: &Value) -> Result<Vec<u8>> {
    let length = canonical_json_size(document, value)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|source| Error::Allocation {
            operation: document,
            source,
        })?;
    serde_json::to_writer(&mut bytes, value).map_err(|error| Error::Schema {
        document,
        reason: error.to_string().into_boxed_str(),
    })?;
    Ok(bytes)
}

#[cfg(test)]
fn sort_values(value: &mut Value, allocation: &mut JsonAllocation) -> Result<()> {
    let Some(values) = value.as_array_mut() else {
        return Ok(());
    };
    let mut keyed = Vec::new();
    allocation.nodes("canonical Cargo sort nodes", values.len())?;
    keyed
        .try_reserve_exact(values.len())
        .map_err(|source| Error::Allocation {
            operation: "canonical Cargo JSON",
            source,
        })?;
    for mut value in std::mem::take(values) {
        canonicalize_objects(&mut value, allocation)?;
        let key = json_sort_key(&value, allocation)?;
        keyed.push((key, value));
    }
    keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    allocation.nodes(
        "canonical Cargo sorted array destination nodes",
        keyed.len(),
    )?;
    values
        .try_reserve_exact(keyed.len())
        .map_err(|source| Error::Allocation {
            operation: "canonical Cargo JSON",
            source,
        })?;
    values.extend(keyed.into_iter().map(|(_, value)| value));
    Ok(())
}

#[cfg(test)]
fn canonicalize_objects(value: &mut Value, allocation: &mut JsonAllocation) -> Result<()> {
    match value {
        Value::Array(values) => {
            for value in values {
                canonicalize_objects(value, allocation)?;
            }
        }
        Value::Object(object) => {
            let retained = std::mem::take(object);
            let mut keyed = Vec::new();
            allocation.nodes("canonical Cargo object sort nodes", retained.len())?;
            keyed
                .try_reserve_exact(retained.len())
                .map_err(|source| Error::Allocation {
                    operation: "canonical Cargo JSON",
                    source,
                })?;
            keyed.extend(retained);
            for (_, value) in &mut keyed {
                canonicalize_objects(value, allocation)?;
            }
            keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            let mut sorted = Map::new();
            allocation.member_nodes("canonical Cargo reordered object nodes", keyed.len())?;
            for (key, value) in keyed {
                sorted.insert(key, value);
            }
            *object = sorted;
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
    Ok(())
}

#[cfg(test)]
fn canonicalize(value: &mut Value, allocation: &mut JsonAllocation) -> Result<()> {
    match value {
        Value::Array(values) => {
            let mut keyed = Vec::new();
            allocation.nodes("canonical Cargo recursive sort nodes", values.len())?;
            keyed
                .try_reserve_exact(values.len())
                .map_err(|source| Error::Allocation {
                    operation: "canonical Cargo JSON",
                    source,
                })?;
            for mut value in std::mem::take(values) {
                canonicalize(&mut value, allocation)?;
                let key = json_sort_key(&value, allocation)?;
                keyed.push((key, value));
            }
            keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            allocation.nodes(
                "canonical Cargo recursive array destination nodes",
                keyed.len(),
            )?;
            values
                .try_reserve_exact(keyed.len())
                .map_err(|source| Error::Allocation {
                    operation: "canonical Cargo JSON",
                    source,
                })?;
            values.extend(keyed.into_iter().map(|(_, value)| value));
        }
        Value::Object(object) => {
            let retained = std::mem::take(object);
            let mut keyed = Vec::new();
            allocation.nodes("canonical Cargo recursive object nodes", retained.len())?;
            keyed
                .try_reserve_exact(retained.len())
                .map_err(|source| Error::Allocation {
                    operation: "canonical Cargo JSON",
                    source,
                })?;
            keyed.extend(retained);
            for (_, value) in &mut keyed {
                canonicalize(value, allocation)?;
            }
            keyed.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            let mut sorted = Map::new();
            allocation.member_nodes("canonical Cargo recursive reordered nodes", keyed.len())?;
            for (key, value) in keyed {
                sorted.insert(key, value);
            }
            *object = sorted;
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
    Ok(())
}

#[cfg(test)]
fn json_sort_key(value: &Value, allocation: &mut JsonAllocation) -> Result<Vec<u8>> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("JSON sort-key size overflow"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value).map_err(|error| Error::Schema {
        document: "canonical Cargo JSON",
        reason: error.to_string().into_boxed_str(),
    })?;
    allocation.retained_bytes(counter.0)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(counter.0)
        .map_err(|source| Error::Allocation {
            operation: "canonical Cargo JSON",
            source,
        })?;
    serde_json::to_writer(&mut bytes, value).map_err(|error| Error::Schema {
        document: "canonical Cargo JSON",
        reason: error.to_string().into_boxed_str(),
    })?;
    Ok(bytes)
}

fn exact_schema(object: &Map<String, Value>, document: &'static str, expected: u32) -> Result<()> {
    let actual = object
        .get("version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| schema(document, "version is absent or invalid"))?;
    if actual != expected {
        return Err(Error::Toolchain {
            field: if document == "Cargo metadata" {
                "graph schema"
            } else {
                "unit schema"
            },
            expected: expected.to_string().into_boxed_str(),
            actual: actual.to_string().into_boxed_str(),
        });
    }
    Ok(())
}

fn array<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    document: &'static str,
) -> Result<&'a [Value]> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| schema(document, &format!("`{key}` is absent or not an array")))
}

fn string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    document: &'static str,
) -> Result<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| schema(document, &format!("`{key}` is absent or not a string")))
}

fn value_string<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// An error in the named package's record of `cargo metadata` output.
fn package_schema(name: &str, reason: &str) -> Error {
    schema(METADATA_OUTPUT, &format!("package `{name}` {reason}"))
}

fn schema(document: &'static str, reason: &str) -> Error {
    Error::Schema {
        document,
        reason: reason.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    use serde_json::{json, Value};

    use super::{
        canonical_metadata_bytes, decode_checksum, git_source_matches, parse_package,
        validate_command_directories, BuildGraph, Metadata, Package, PackageSource,
        OWNED_LOCK_DOCUMENTS,
    };

    fn script_unit(mode: &str, dependencies: &[usize]) -> super::OwnedUnit {
        serde_json::from_value(json!({
            "pkg_id": "registry+https://example.test#index@1.0.0",
            "target": {"kind": ["custom-build"], "crate_types": ["bin"],
                "name": "build-script-build", "src_path": "/fixture/build.rs", "edition": "2021"},
            "profile": {"name": "dev", "opt_level": "0", "debuginfo": 0,
                "debug_assertions": true, "overflow_checks": true},
            "platform": null, "mode": mode, "features": [],
            "dependencies": dependencies.iter().map(|index| json!({"index": index})).collect::<Vec<_>>(),
            "is_std": false
        })).expect("script unit fixture decodes")
    }

    #[test]
    fn script_compiler_follows_edges_even_when_features_are_identical() {
        let mut units = vec![
            script_unit("build", &[]),
            script_unit("build", &[]),
            script_unit("run-custom-build", &[0]),
            script_unit("run-custom-build", &[1]),
        ];
        units[3].platform = Some("aarch64-apple-darwin".into());
        assert_eq!(
            super::script_compiler(&units, &units[2]).expect("host edge"),
            0
        );
        assert_eq!(
            super::script_compiler(&units, &units[3]).expect("target edge"),
            1
        );
        units[2].dependencies[0].index = 1;
        units[3].dependencies[0].index = 0;
        assert_eq!(
            super::script_compiler(&units, &units[2]).expect("swapped host edge"),
            1
        );
        assert_eq!(
            super::script_compiler(&units, &units[3]).expect("swapped target edge"),
            0
        );
    }

    #[test]
    fn script_compiler_rejects_missing_ambiguous_and_non_host_edges() {
        let mut units = vec![script_unit("build", &[]), script_unit("build", &[])];
        for dependencies in [&[][..], &[0, 1][..], &[2][..]] {
            assert!(
                super::script_compiler(&units, &script_unit("run-custom-build", dependencies))
                    .is_err()
            );
        }
        units[0].platform = Some("aarch64-apple-darwin".into());
        assert!(super::script_compiler(&units, &script_unit("run-custom-build", &[0])).is_err());
        units[0].platform = None;
        units[0].pkg_id = "different-package".into();
        assert!(super::script_compiler(&units, &script_unit("run-custom-build", &[0])).is_err());
    }

    static FIXTURE_ID: AtomicU64 = AtomicU64::new(1);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "rawr-unit-{name}-{}-{}",
                std::process::id(),
                FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).expect("fixture root can be created");
            fs::write(
                root.join("Cargo.toml"),
                "[package]\nname = \"same\"\nversion = \"1.0.0\"\n",
            )
            .expect("fixture manifest can be written");
            Self(fs::canonicalize(root).expect("fixture root canonicalizes"))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn metadata(packages: impl IntoIterator<Item = Package>) -> Metadata {
        Metadata::fixture_packages(packages)
    }

    #[test]
    fn metadata_identity_and_features_borrow_the_existing_package_map_entries() {
        let package = |id: &str| Package {
            id: id.into(),
            name: id.into(),
            version: "0.1.0".into(),
            manifest: PathBuf::from(format!("/{id}/Cargo.toml")),
            root: PathBuf::from(format!("/{id}")).into(),
            source: PackageSource::Path {
                cargo_id: format!("path+file:///{id}").into(),
            },
            features: Some(Box::default()),
            pinned: None,
        };
        let mut metadata = metadata([package("z-root"), package("a-root")]);

        assert_eq!(metadata.root_id().expect("first root exists"), "a-root");
        let (package_id, package) = metadata
            .packages
            .get_key_value("z-root")
            .expect("shared package identity exists");
        assert!(
            Arc::ptr_eq(package_id, &package.id),
            "the package table key and retained package share one exact PackageId allocation",
        );
        metadata
            .packages
            .get_mut("z-root")
            .expect("feature package exists")
            .features = Some(vec![Box::<str>::from("shared")].into_boxed_slice());
        assert_eq!(
            metadata
                .packages
                .get("z-root")
                .and_then(|package| package.features.as_deref()),
            Some([Box::<str>::from("shared")].as_slice()),
            "feature authority lives on the package row whose map key already owns its ID",
        );
        metadata.selected.insert("selected".into(), 1);
        metadata.declared.insert("declared".into(), 0);
        assert_eq!(
            metadata
                .package_id(*metadata.selected.get("selected").expect("selected ordinal"))
                .expect("selected package exists"),
            "z-root"
        );
        assert_eq!(
            metadata
                .package_id(*metadata.declared.get("declared").expect("declared ordinal"))
                .expect("declared package exists"),
            "a-root"
        );
        metadata.root = 1;
        assert_eq!(metadata.root_id().expect("second root exists"), "z-root");
        metadata.root = 2;
        assert!(metadata.root_id().is_err());
    }

    #[test]
    fn registry_shorthand_and_cargo_canonical_requirement_are_semantic_equals() {
        let shorthand = semver::VersionReq::parse("1").expect("test requirement parses");
        let canonical = semver::VersionReq::parse("^1").expect("Cargo form parses");
        assert_eq!(shorthand, canonical);
    }

    #[test]
    fn git_source_id_requires_prefix_url_and_exact_requested_revision() {
        let revision = "23f021145eff7dfd420e8f3739b742e902568678";
        let source = format!("git+https://example.invalid/repo?rev={revision}#{revision}");
        let rev = super::config::GitReference::Rev(revision.into());
        assert!(git_source_matches(
            &source,
            "https://example.invalid/repo",
            &rev
        ));
        assert!(!git_source_matches(
            source.strip_prefix("git+").expect("prefix exists"),
            "https://example.invalid/repo",
            &rev
        ));
    }

    /// A branch, a tag, a short rev or no reference at all match the source id
    /// Cargo prints for them, whichever commit Cargo locked after `#`.
    #[test]
    fn git_source_id_matches_each_reference_cargo_accepts() {
        let url = "https://example.invalid/repo";
        let locked = "23f021145eff7dfd420e8f3739b742e902568678";
        for (source, reference) in [
            (
                format!("git+{url}?branch=main#{locked}"),
                super::config::GitReference::Branch("main".into()),
            ),
            (
                format!("git+{url}?tag=v1.0.0#{locked}"),
                super::config::GitReference::Tag("v1.0.0".into()),
            ),
            (
                format!("git+{url}?rev=23f0211#{locked}"),
                super::config::GitReference::Rev("23f0211".into()),
            ),
            (
                format!("git+{url}#{locked}"),
                super::config::GitReference::DefaultBranch,
            ),
            (
                format!("git+{url}?branch=main"),
                super::config::GitReference::Branch("main".into()),
            ),
        ] {
            assert!(git_source_matches(&source, url, &reference), "{source}");
        }
        assert!(!git_source_matches(
            &format!("git+{url}?branch=main#{locked}"),
            url,
            &super::config::GitReference::Tag("main".into()),
        ));
        assert!(!git_source_matches(
            &format!("git+{url}?branch=main#{locked}"),
            url,
            &super::config::GitReference::DefaultBranch,
        ));
    }

    #[test]
    fn registry_lock_join_uses_full_name_version_source_identity() {
        let first_root = Fixture::new("registry-one");
        let second_root = Fixture::new("registry-two");
        let first_source = "registry+https://one.invalid/index";
        let second_source = "registry+https://two.invalid/index";
        let first_id = format!("{first_source}#same@1.0.0");
        let second_id = format!("{second_source}#same@1.0.0");
        let metadata = metadata([
            Package::fixture(
                &first_id,
                "same",
                "1.0.0",
                first_root.0.clone(),
                PackageSource::Registry {
                    cargo_id: first_source.into(),
                    checksum: None,
                },
            ),
            Package::fixture(
                &second_id,
                "same",
                "1.0.0",
                second_root.0.clone(),
                PackageSource::Registry {
                    cargo_id: second_source.into(),
                    checksum: None,
                },
            ),
        ]);
        let lock = format!(
            "version = 4\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{first_source}\"\nchecksum = \"{}\"\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{second_source}\"\nchecksum = \"{}\"\n",
            "11".repeat(32),
            "22".repeat(32),
        );
        let limits = super::Limits::standard();
        let mut allocation = super::Allocation::begin(&limits);
        let bound = metadata
            .bind_lock(lock.as_bytes(), &limits, &mut allocation)
            .expect("full source identity disambiguates equal name/version packages");
        assert!(matches!(
            bound.package(&first_id).map(Package::source),
            Some(PackageSource::Registry { checksum: Some(value), .. }) if *value == [0x11; 32]
        ));
        assert!(matches!(
            bound.package(&second_id).map(Package::source),
            Some(PackageSource::Registry { checksum: Some(value), .. }) if *value == [0x22; 32]
        ));
    }

    #[test]
    fn lock_dom_is_owned_once_while_binding() {
        let fixture = Fixture::new("registry-lock-budget");
        let source = "registry+https://one.invalid/index";
        let id = format!("{source}#same@1.0.0");
        let lock = format!(
            "version = 4\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"{}\"\n",
            "11".repeat(32),
        );
        OWNED_LOCK_DOCUMENTS.with(|owned| owned.set(0));
        let package = Package::fixture(
            &id,
            "same",
            "1.0.0",
            fixture.0.clone(),
            PackageSource::Registry {
                cargo_id: source.into(),
                checksum: None,
            },
        );
        let limits = super::Limits::standard();
        let mut allocation = super::Allocation::begin(&limits);
        metadata([package])
            .bind_lock(lock.as_bytes(), &limits, &mut allocation)
            .expect("the lock binds");
        assert_eq!(OWNED_LOCK_DOCUMENTS.with(std::cell::Cell::get), 1);
    }

    #[test]
    fn registry_lock_join_rejects_missing_malformed_mismatched_or_ambiguous_checksum() {
        let fixture = Fixture::new("registry-negative");
        let source = "registry+https://one.invalid/index";
        let id = format!("{source}#same@1.0.0");
        let package = || {
            Package::fixture(
                &id,
                "same",
                "1.0.0",
                fixture.0.clone(),
                PackageSource::Registry {
                    cargo_id: source.into(),
                    checksum: Some([0x11; 32]),
                },
            )
        };
        for lock in [
            format!(
                "version = 4\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{source}\"\n"
            ),
            format!(
                "version = 4\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"not-a-checksum\"\n"
            ),
            format!(
                "version = 4\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"{}\"\n",
                "22".repeat(32)
            ),
            format!(
                "version = 4\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"{}\"\n\n[[package]]\nname = \"same\"\nversion = \"1.0.0\"\nsource = \"{source}\"\nchecksum = \"{}\"\n",
                "11".repeat(32),
                "11".repeat(32),
            ),
        ] {
            let limits = super::Limits::standard();
            let mut allocation = super::Allocation::begin(&limits);
            assert!(metadata([package()])
                .bind_lock(lock.as_bytes(), &limits, &mut allocation)
                .is_err());
        }
        assert!(decode_checksum("not-a-checksum").is_none());
    }

    #[test]
    fn metadata_package_source_shape_rejects_source_mismatch_and_inexact_git_oid() {
        let fixture = Fixture::new("source-shape");
        let manifest = fixture.0.join("Cargo.toml");
        let mismatched = json!({
            "id": "registry+https://two.invalid/index#same@1.0.0",
            "name": "same",
            "version": "1.0.0",
            "manifest_path": manifest,
            "source": "registry+https://one.invalid/index",
            "checksum": null,
        });
        assert!(parse_package(&mismatched).is_err());

        let inexact = json!({
            "id": "git+https://example.invalid/repo#same@1.0.0",
            "name": "same",
            "version": "1.0.0",
            "manifest_path": fixture.0.join("Cargo.toml"),
            "source": "git+https://example.invalid/repo#abc",
            "checksum": null,
        });
        assert!(parse_package(&inexact).is_err());
    }

    #[test]
    fn path_metadata_reconstructs_the_real_cargo_package_id_shape_exactly() {
        let fixture = Fixture::new("path-source-shape");
        let source_base = format!("path+file://{}", fixture.0.display());
        let package = |id: String, name: &str, version: &str, source: Value, checksum: Value| {
            json!({
                "id": id,
                "name": name,
                "version": version,
                "manifest_path": fixture.0.join("Cargo.toml"),
                "source": source,
                "checksum": checksum,
            })
        };
        let valid = package(
            format!("{source_base}#same@1.0.0"),
            "same",
            "1.0.0",
            Value::Null,
            Value::Null,
        );
        parse_package(&valid).expect("Cargo's real path metadata shape seals");

        let compact_root = fixture.0.join("same");
        fs::create_dir(&compact_root).expect("compact path package root is created");
        fs::write(
            compact_root.join("Cargo.toml"),
            "[package]\nname='same'\nversion='1.0.0'\n",
        )
        .expect("compact path manifest is written");
        let compact_source = format!("path+file://{}", compact_root.display());
        let compact = json!({
            "id": format!("{compact_source}#1.0.0"),
            "name": "same",
            "version": "1.0.0",
            "manifest_path": compact_root.join("Cargo.toml"),
            "source": Value::Null,
            "checksum": Value::Null,
        });
        parse_package(&compact).expect("Cargo's compact basename-matched path shape seals");

        for invalid in [
            package(
                "path+file:///not-the-package#same@1.0.0".into(),
                "same",
                "1.0.0",
                Value::Null,
                Value::Null,
            ),
            package(
                format!("{source_base}#other@1.0.0"),
                "same",
                "1.0.0",
                Value::Null,
                Value::Null,
            ),
            package(
                format!("{source_base}#same@2.0.0"),
                "same",
                "1.0.0",
                Value::Null,
                Value::Null,
            ),
            package(
                format!("{source_base}#same"),
                "same",
                "1.0.0",
                Value::Null,
                Value::Null,
            ),
            package(
                format!("{source_base}#1.0.0"),
                "same",
                "1.0.0",
                Value::Null,
                Value::Null,
            ),
            package(
                format!("{source_base}#same@1.0.0"),
                "same",
                "1.0.0",
                Value::String("registry+https://example.invalid/index".into()),
                Value::Null,
            ),
            package(
                format!("{source_base}#same@1.0.0"),
                "same",
                "1.0.0",
                Value::Null,
                Value::String("11".repeat(32)),
            ),
        ] {
            assert!(parse_package(&invalid).is_err());
        }
    }

    #[test]
    fn registry_metadata_reconstructs_the_real_cargo_package_id_shape_exactly() {
        let fixture = Fixture::new("registry-source-shape");
        let source = "registry+https://github.com/rust-lang/crates.io-index";
        let package = |id: String, name: &str, version: &str, source: &str, checksum: Value| {
            json!({
                "id": id,
                "name": name,
                "version": version,
                "manifest_path": fixture.0.join("Cargo.toml"),
                "source": source,
                "checksum": checksum,
            })
        };
        let valid = package(
            format!("{source}#same@1.0.0"),
            "same",
            "1.0.0",
            source,
            Value::String("11".repeat(32)),
        );
        parse_package(&valid).expect("Cargo's real registry metadata shape seals");

        for invalid in [
            package(
                "registry+https://other.invalid/index#same@1.0.0".into(),
                "same",
                "1.0.0",
                source,
                Value::Null,
            ),
            package(
                format!("{source}#other@1.0.0"),
                "same",
                "1.0.0",
                source,
                Value::Null,
            ),
            package(
                format!("{source}#same@2.0.0"),
                "same",
                "1.0.0",
                source,
                Value::Null,
            ),
            package(
                format!("{source}#same@1.0.0"),
                "same",
                "1.0.0",
                source,
                Value::String("not-a-checksum".into()),
            ),
        ] {
            assert!(parse_package(&invalid).is_err());
        }
    }

    #[test]
    fn publication_replay_uses_the_same_exact_package_identity_parser() {
        let fixture = Fixture::new("publication-package-id");
        let source = "registry+https://github.com/rust-lang/crates.io-index";
        let id = format!("{source}#same@1.0.0");
        let value = json!({
            "id": id,
            "name": "same",
            "version": "1.0.0",
            "manifest_path": fixture.0.join("Cargo.toml"),
            "source": source,
            "checksum": "11".repeat(32),
        });
        let initial = parse_package(&value).expect("initial metadata package identity seals");
        let publication = parse_package(&value).expect("publication replay package identity seals");
        assert_eq!(initial, publication);

        let mut drifted = value;
        drifted["id"] = Value::String(format!("{source}#same@1.0.1"));
        assert!(parse_package(&drifted).is_err());
    }

    #[test]
    fn git_metadata_reconstructs_the_real_cargo_package_id_shape_exactly() {
        let fixture = Fixture::new("git-source-shape");
        let oid = "23f021145eff7dfd420e8f3739b742e902568678";
        let source_base =
            "git+https://example.invalid/repo?rev=23f021145eff7dfd420e8f3739b742e902568678";
        let source = format!("{source_base}#{oid}");
        let package = |id: String, name: &str, version: &str, source: String, checksum: Value| {
            json!({
                "id": id,
                "name": name,
                "version": version,
                "manifest_path": fixture.0.join("Cargo.toml"),
                "source": source,
                "checksum": checksum,
            })
        };
        let valid = package(
            format!("{source_base}#same@1.0.0"),
            "same",
            "1.0.0",
            source.clone(),
            Value::Null,
        );
        parse_package(&valid).expect("Cargo's real Git metadata shape seals");
        let compact_source_base =
            "git+https://example.invalid/same?rev=23f021145eff7dfd420e8f3739b742e902568678";
        let compact = package(
            format!("{compact_source_base}#1.0.0"),
            "same",
            "1.0.0",
            format!("{compact_source_base}#{oid}"),
            Value::Null,
        );
        parse_package(&compact).expect("Cargo's repository-named compact Git PackageId seals");

        let negatives = [
            package(
                "git+https://other.invalid/repo#same@1.0.0".into(),
                "same",
                "1.0.0",
                source.clone(),
                Value::Null,
            ),
            package(
                format!("{source_base}#other@1.0.0"),
                "same",
                "1.0.0",
                source.clone(),
                Value::Null,
            ),
            package(
                format!("{source_base}#same@2.0.0"),
                "same",
                "1.0.0",
                source.clone(),
                Value::Null,
            ),
            package(
                format!("{source}#same@1.0.0"),
                "same",
                "1.0.0",
                source.clone(),
                Value::Null,
            ),
            package(
                format!("{source_base}#same@1.0.0"),
                "same",
                "1.0.0",
                source.clone(),
                Value::String("11".repeat(32)),
            ),
            package(
                format!("{source_base}#same@1.0.0"),
                "same",
                "1.0.0",
                format!("{source_base}#abc"),
                Value::Null,
            ),
            package(
                format!("{source_base}#same@1.0.0"),
                "same",
                "1.0.0",
                format!("{source_base}#{}", "g".repeat(40)),
                Value::Null,
            ),
        ];
        for invalid in negatives {
            assert!(parse_package(&invalid).is_err());
        }
    }

    fn git_package(fixture: &Fixture, name: &str, id: &str, source: &str) -> Value {
        json!({
            "id": id,
            "name": name,
            "version": if name == "reqwest-eventsource" { "0.6.0" } else { "0.1.0" },
            "manifest_path": fixture.0.join("Cargo.toml"),
            "source": source,
            "checksum": null,
        })
    }

    #[test]
    fn git_branch_with_a_slash_matches_the_id_cargo_encodes() {
        let fixture = Fixture::new("git-slash-branch");
        let oid = "356e2f61827b193bd5ab389c38059bcc2eed90aa";
        let location = "git+https://github.com/romnn/reqwest-eventsource";
        let package = |id: &str| {
            git_package(
                &fixture,
                "reqwest-eventsource",
                id,
                &format!("{location}?branch=feat/reqwest-0.13#{oid}"),
            )
        };
        parse_package(&package(&format!(
            "{location}?branch=feat%2Freqwest-0.13#0.6.0"
        )))
        .expect("Cargo's real id for a branch with a slash seals");
        for invalid in [
            format!("{location}?branch=feat/reqwest-0.13#0.6.0"),
            format!("{location}?branch=feat%2freqwest-0.13#0.6.0"),
            format!("{location}?branch=feat%2Freqwest-0.13#reqwest-eventsource@0.6.0"),
            format!("{location}?tag=feat%2Freqwest-0.13#0.6.0"),
            format!("{location}#0.6.0"),
        ] {
            assert!(parse_package(&package(&invalid)).is_err(), "{invalid}");
        }
    }

    /// Records from `cargo metadata` (cargo 59800466c) for one repository
    /// pinned three ways.
    #[test]
    fn git_references_match_the_ids_cargo_writes_for_them() {
        let fixture = Fixture::new("git-references");
        let oid = "5840933c0840b827dbf124b0cdc450a963515515";
        for (source, id) in [
            (
                "git+file:///scratch/dep?branch=feat/x+y@z%1,é",
                "git+file:///scratch/dep?branch=feat%2Fx%2By%40z%251%2C%C3%A9#0.1.0",
            ),
            (
                "git+file:///scratch/dep.git?tag=v1/2&q=r",
                "git+file:///scratch/dep.git?tag=v1%2F2%26q%3Dr#dep@0.1.0",
            ),
            (
                "git+file:///scratch/dep/?rev=5840933c0840",
                "git+file:///scratch/dep/?rev=5840933c0840#dep@0.1.0",
            ),
            (
                "git+https://example.invalid/dep?branch=a b",
                "git+https://example.invalid/dep?branch=a+b#0.1.0",
            ),
            (
                "git+https://example.invalid/dep",
                "git+https://example.invalid/dep#0.1.0",
            ),
        ] {
            parse_package(&git_package(
                &fixture,
                "dep",
                id,
                &format!("{source}#{oid}"),
            ))
            .unwrap_or_else(|error| panic!("{id} seals: {error}"));
        }
        for (source, id) in [
            (
                "git+file:///scratch/dep.git?tag=v1/2",
                "git+file:///scratch/dep.git?tag=v1%2F2#0.1.0",
            ),
            (
                "git+file:///scratch/dep/?rev=5840933c0840",
                "git+file:///scratch/dep/?rev=5840933c0840#0.1.0",
            ),
            (
                "git+file:///scratch/dep?branch=x",
                "git+file:///scratch/dep?branch=x#dep@0.1.0",
            ),
            (
                "git+file:///scratch/dep?commit=x",
                "git+file:///scratch/dep?commit=x#0.1.0",
            ),
        ] {
            assert!(
                parse_package(&git_package(
                    &fixture,
                    "dep",
                    id,
                    &format!("{source}#{oid}")
                ))
                .is_err(),
                "{id}"
            );
        }
    }

    #[test]
    fn a_package_id_that_does_not_match_names_the_package_and_cargo_metadata() {
        let fixture = Fixture::new("git-id-error");
        let source = "git+https://github.com/romnn/reqwest-eventsource?branch=feat/reqwest-0.13";
        let package = git_package(
            &fixture,
            "reqwest-eventsource",
            &format!("{source}#0.6.0"),
            &format!("{source}#{}", "1".repeat(40)),
        );
        let error = parse_package(&package).expect_err("an unencoded id is not Cargo's");
        assert_eq!(
            error.to_string(),
            "internal error: rawr misread `cargo metadata` output: package \
             `reqwest-eventsource` has id \
             `git+https://github.com/romnn/reqwest-eventsource?branch=feat/reqwest-0.13#0.6.0`, \
             but Cargo writes \
             `git+https://github.com/romnn/reqwest-eventsource?branch=feat%2Freqwest-0.13#0.6.0` \
             for its source. This is a rawr bug"
        );
    }

    #[test]
    fn metadata_directories_bind_distinct_layout_outputs_without_weakening_legacy() {
        let target = Path::new("/fixture/target/final");
        let build = Path::new("/fixture/build/final");
        let value = json!({
            "target_directory": target,
            "build_directory": build,
        });
        let object = value.as_object().expect("directory fixture is an object");
        super::validate_command_directory_pair(object, target, build)
            .expect("distinct assigned directories match");
        assert!(validate_command_directories(object, target).is_err());
        for (actual_target, actual_build, field) in [
            (build, build, "Cargo target directory"),
            (target, target, "Cargo build directory"),
        ] {
            let value = json!({
                "target_directory": actual_target,
                "build_directory": actual_build,
            });
            let error = super::validate_command_directory_pair(
                value.as_object().expect("drift fixture is an object"),
                target,
                build,
            )
            .expect_err("either directory changing rejects");
            assert!(matches!(error, crate::Error::ResolutionDrift {
                command: "metadata", field: actual,
            } if actual == field));
        }
    }

    #[test]
    fn canonical_unit_and_metadata_forms_are_equality_authority() {
        let initial = BuildGraph {
            _allocation: super::JsonAllocation::empty(),
            canonical: super::digest(b"a"),
            artifacts: Box::default(),
            scripts: Box::default(),
            #[cfg(feature = "rustc-driver")]
            extraction: Box::default(),
        };
        let drifted = BuildGraph {
            _allocation: super::JsonAllocation::empty(),
            canonical: super::digest(b"b"),
            artifacts: Box::default(),
            scripts: Box::default(),
            #[cfg(feature = "rustc-driver")]
            extraction: Box::default(),
        };
        assert!(!initial.equals(&drifted));

        let kinds = |kinds: Value| {
            json!({
                "target_directory": "/fixture/target",
                "build_directory": "/fixture/target",
                "resolve": {
                    "root": null,
                    "nodes": [{
                        "id": "a",
                        "dependencies": ["b"],
                        "deps": [{ "name": "b", "pkg": "b", "dep_kinds": kinds }],
                        "features": [],
                    }],
                },
            })
        };
        let normal = json!({ "kind": null, "target": null });
        let build = json!({ "kind": "build", "target": null });
        assert_eq!(
            canonical_metadata_bytes(kinds(json!([normal, build, normal, build])))
                .expect("the metadata Cargo prints while writing its lock canonicalizes"),
            canonical_metadata_bytes(kinds(json!([build, normal])))
                .expect("the metadata Cargo prints from its lock canonicalizes"),
        );

        let resolution = json!({
            "target_directory": "/fixture/resolution-target",
            "build_directory": "/fixture/resolution-target",
        });
        let authoritative = json!({
            "target_directory": "/fixture/authoritative-target",
            "build_directory": "/fixture/authoritative-target",
        });
        validate_command_directories(
            resolution
                .as_object()
                .expect("the metadata fixture is an object"),
            Path::new("/fixture/resolution-target"),
        )
        .expect("both resolution command directories match exactly");
        validate_command_directories(
            authoritative
                .as_object()
                .expect("the metadata fixture is an object"),
            Path::new("/fixture/authoritative-target"),
        )
        .expect("both authoritative command directories match exactly");
        assert_eq!(
            canonical_metadata_bytes(resolution).expect("the resolution metadata canonicalizes"),
            canonical_metadata_bytes(authoritative)
                .expect("the authoritative metadata canonicalizes")
        );

        let mismatch = json!({
            "target_directory": "/fixture/authoritative-target",
            "build_directory": "/fixture/other-build-target",
        });
        let error = validate_command_directories(
            mismatch
                .as_object()
                .expect("the mismatched metadata fixture is an object"),
            Path::new("/fixture/authoritative-target"),
        )
        .expect_err("an independently redirected build directory rejects");
        assert!(format!("{error}").contains("Cargo build directory"));
    }
}
