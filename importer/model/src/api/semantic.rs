//! Complete API content separated from the current extraction derivation.

use serde::ser::{SerializeSeq as _, SerializeStruct as _};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;

use super::{Error, Result};
use rawr_import_vocabulary::hex::Written;

/// The exact aggregate metadata/unit/completion digests remain in the raw
/// Context and current resolution owner. This view retains their semantic
/// toolchain, selection, universe and exact final-lock authorities explicitly.
pub struct Context<'graph>(pub &'graph super::Context);

/// The attempt correlation and the artifact's physical bytes (`digest`,
/// `length`) are derivation evidence: a proc-macro dylib is not
/// bit-reproducible across build directories. The crate's `crate_hash`
/// (SVH) is derivation evidence too: it folds in every function body, so an
/// edit that leaves the extracted body unchanged would otherwise change the
/// API's semantics; what the API says about the crate is its extracted body,
/// and the crate is named by its `stable_crate_id`.
pub struct Invocations<'graph>(pub &'graph [super::Invocation]);

struct Invocation<'graph>(&'graph super::Invocation);

impl Serialize for Context<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let context = self.0;
        let mut value = serializer.serialize_struct("SemanticContext", 14)?;
        value.serialize_field("semantic_schema", &4_u32)?;
        value.serialize_field("graph_schema", &context.graph_schema)?;
        value.serialize_field("probe_schema", &context.probe_schema)?;
        value.serialize_field("canonicalizer", &context.canonicalizer)?;
        value.serialize_field("toolchain_channel", &context.toolchain_channel)?;
        value.serialize_field("compiler_commit", &context.compiler_commit)?;
        value.serialize_field("cargo_commit", &context.cargo_commit)?;
        value.serialize_field("host", &context.host)?;
        value.serialize_field("target", &context.target)?;
        value.serialize_field("profile", &context.profile)?;
        value.serialize_field(
            "resolution_universe",
            &Written(&context.resolution_universe),
        )?;
        value.serialize_field("final_lock", &context.final_lock.as_ref().map(Written))?;
        let unassociated = context.final_lock.is_none().then_some((
            Written(&context.metadata),
            Written(&context.build_unit),
            Written(&context.resolution_proof),
        ));
        value.serialize_field("unassociated_derivation", &unassociated)?;
        value.serialize_field("selections", &Selections(&context.selections))?;
        value.end()
    }
}

/// The selections as the API's semantics name them. A selection Rawr links
/// for itself, with no library role, is named by its package name and
/// version alone: its source is the host directory of the Rawr build that
/// resolved it, which moves with every Rawr build while no extracted crate's
/// API changes. A library's package id is kept whole.
struct Selections<'graph>(&'graph [super::Selection]);

struct Selection<'graph>(&'graph super::Selection);

impl Serialize for Selections<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut values = serializer.serialize_seq(Some(self.0.len()))?;
        for selection in self.0 {
            values.serialize_element(&Selection(selection))?;
        }
        values.end()
    }
}

impl Serialize for Selection<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let selection = self.0;
        let library = selection.roles.iter().any(|role| **role == *super::LIBRARY);
        let package_id = match selection.package_id.rsplit_once('#') {
            Some((_, name)) if !library => name,
            _ => &selection.package_id,
        };
        let mut value = serializer.serialize_struct("SemanticSelection", 3)?;
        value.serialize_field("alias", &selection.alias)?;
        value.serialize_field("package_id", package_id)?;
        value.serialize_field("roles", &selection.roles)?;
        value.end()
    }
}

impl Serialize for Invocations<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut values = serializer.serialize_seq(Some(self.0.len()))?;
        for invocation in self.0 {
            values.serialize_element(&Invocation(invocation))?;
        }
        values.end()
    }
}

impl Serialize for Invocation<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let invocation = self.0;
        let mut value = serializer.serialize_struct("SemanticInvocation", 16)?;
        value.serialize_field("package_id", &invocation.package_id)?;
        value.serialize_field("root_aliases", &invocation.root_aliases)?;
        value.serialize_field("target", &invocation.target)?;
        value.serialize_field("target_kind", &invocation.target_kind)?;
        value.serialize_field("crate_types", &invocation.crate_types)?;
        value.serialize_field("crate_name", &invocation.crate_name)?;
        value.serialize_field("edition", &invocation.edition)?;
        value.serialize_field("compilation", &invocation.compilation)?;
        value.serialize_field("host", &invocation.host)?;
        value.serialize_field("selected_target", &invocation.selected_target)?;
        value.serialize_field("features", &invocation.features)?;
        value.serialize_field("artifact", &Artifact(&invocation.artifact))?;
        value.serialize_field("compiler_commit", &invocation.compiler_commit)?;
        value.serialize_field("unit_key", &invocation.unit_key)?;
        value.serialize_field("dependencies", &invocation.dependencies)?;
        value.serialize_field("sysroot", &invocation.sysroot)?;
        value.end()
    }
}

struct Artifact<'graph>(&'graph super::Artifact);

impl Serialize for Artifact<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut value = serializer.serialize_struct("SemanticArtifact", 2)?;
        value.serialize_field("profile", &self.0.profile)?;
        value.serialize_field("stable_crate_id", &self.0.stable_crate_id)?;
        value.end()
    }
}

/// The stored body stays borrowed while the current owner replaces its
/// header, and while the selected ledger reads the entries it keeps.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sections<'body> {
    schema: Option<u32>,
    #[serde(borrow)]
    context: &'body RawValue,
    #[serde(borrow)]
    invocations: &'body RawValue,
    #[serde(borrow)]
    definitions: &'body RawValue,
    #[serde(borrow)]
    rejected: Option<&'body RawValue>,
    #[serde(borrow)]
    implementations: &'body RawValue,
    #[serde(borrow)]
    scalar_predicate_proofs: &'body RawValue,
    #[serde(borrow)]
    support: Option<&'body RawValue>,
    /// The public bindings and the roots, which the body holds in place
    /// of paths (D1207.2).
    #[serde(borrow)]
    bindings: Option<&'body RawValue>,
    #[serde(borrow)]
    roots: Option<&'body RawValue>,
    /// The table of the re-export hops the body names by key
    /// (`keyed::Tables`).
    #[serde(borrow)]
    reexports: Option<&'body RawValue>,
    /// The table of the units the body names by key (`keyed::Tables`).
    #[serde(borrow)]
    units: Option<&'body RawValue>,
}

struct Current<'value> {
    sections: &'value Sections<'value>,
    context: &'value super::Context,
    invocations: &'value [super::Invocation],
}

impl Serialize for Current<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let body = self.sections;
        let fields = 5
            + usize::from(body.schema.is_some())
            + usize::from(body.rejected.is_some())
            + usize::from(body.support.is_some())
            + usize::from(body.bindings.is_some())
            + usize::from(body.roots.is_some())
            + usize::from(body.reexports.is_some())
            + usize::from(body.units.is_some());
        let mut value = serializer.serialize_struct("RawCanonical", fields)?;
        if let Some(schema) = body.schema {
            value.serialize_field("schema", &schema)?;
        }
        value.serialize_field("context", self.context)?;
        value.serialize_field("invocations", self.invocations)?;
        value.serialize_field("definitions", body.definitions)?;
        if let Some(rejected) = body.rejected {
            value.serialize_field("rejected", rejected)?;
        }
        value.serialize_field("implementations", body.implementations)?;
        value.serialize_field("scalar_predicate_proofs", body.scalar_predicate_proofs)?;
        if let Some(support) = body.support {
            value.serialize_field("support", support)?;
        }
        if let Some(bindings) = body.bindings {
            value.serialize_field("bindings", bindings)?;
        }
        if let Some(roots) = body.roots {
            value.serialize_field("roots", roots)?;
        }
        if let Some(reexports) = body.reexports {
            value.serialize_field("reexports", reexports)?;
        }
        if let Some(units) = body.units {
            value.serialize_field("units", units)?;
        }
        value.end()
    }
}

impl<'body> Sections<'body> {
    /// The sections of the stored semantic `bytes`.
    pub(super) fn of(bytes: &'body [u8]) -> Result<Self> {
        serde_json::from_slice(bytes).map_err(|error| Error::Extraction {
            code: "semantic-api-sections",
            reason: error.to_string().into_boxed_str(),
        })
    }

    /// The schema the body's head names.
    pub(super) const fn schema(&self) -> Option<u32> {
        self.schema
    }

    /// The body's definitions, as written.
    #[must_use]
    pub const fn definitions(&self) -> &'body RawValue {
        self.definitions
    }

    /// The body's implementations, as written.
    #[must_use]
    pub const fn implementations(&self) -> &'body RawValue {
        self.implementations
    }

    /// The table of the re-export hops the body names by key
    /// (`keyed::Tables`).
    #[must_use]
    pub const fn reexports(&self) -> Option<&'body RawValue> {
        self.reexports
    }

    /// The table of the units the body names by key (`keyed::Tables`).
    #[must_use]
    pub const fn units(&self) -> Option<&'body RawValue> {
        self.units
    }
}

/// The current encoding of the stored semantic `sections` under `context`
/// and `invocations`, with the schema its head names.
pub(super) fn current(
    sections: &Sections<'_>,
    context: &super::Context,
    invocations: &[super::Invocation],
    account: &mut super::Account,
) -> Result<(Vec<u8>, Option<u32>)> {
    require(sections.context.get().as_bytes(), &Context(context))?;
    require(
        sections.invocations.get().as_bytes(),
        &Invocations(invocations),
    )?;
    let schema = sections.schema;
    let current = encode(
        &Current {
            sections,
            context,
            invocations,
        },
        account,
    )?;
    Ok((current, schema))
}

/// Whether the current encoding of the stored semantic `sections` under
/// `context` and `invocations` ([`current`]) is exactly `expected`'s runs
/// of bytes, in order: compared as it is written, and held nowhere.
///
/// # Errors
///
/// [`Error::Extraction`] when the stored head names another context or
/// other invocations, as [`current`] gives.
pub(super) fn is_current(
    sections: &Sections<'_>,
    context: &super::Context,
    invocations: &[super::Invocation],
    expected: [&[u8]; 2],
) -> Result<bool> {
    require(sections.context.get().as_bytes(), &Context(context))?;
    require(
        sections.invocations.get().as_bytes(),
        &Invocations(invocations),
    )?;
    let mut exact = Exact {
        expected,
        matches: true,
    };
    let written = serde_json::to_writer(
        &mut exact,
        &Current {
            sections,
            context,
            invocations,
        },
    );
    Ok(written.is_ok() && exact.matches && exact.expected.iter().all(|run| run.is_empty()))
}

/// What is left of the runs of bytes an encoding must write, in order.
struct Exact<'expected> {
    expected: [&'expected [u8]; 2],
    matches: bool,
}

impl std::io::Write for Exact<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut written = bytes;
        for run in &mut self.expected {
            let length = written.len().min(run.len());
            let (wanted, rest) = run.split_at(length);
            let (given, after) = written.split_at(length);
            self.matches &= wanted == given;
            *run = rest;
            written = after;
        }
        self.matches &= written.is_empty();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn require(expected: &[u8], value: &impl Serialize) -> Result<()> {
    let mut exact = super::ExactCanonical {
        expected,
        offset: 0,
        matches: true,
    };
    serde_json::to_writer(&mut exact, value).map_err(|error| Error::Extraction {
        code: "semantic-api-association",
        reason: error.to_string().into_boxed_str(),
    })?;
    if !exact.matches || exact.offset != expected.len() {
        return Err(Error::Extraction {
            code: "semantic-api-association",
            reason: "current compiler header differs from stored API semantics".into(),
        });
    }
    Ok(())
}

/// Rawr's home as a semantic encoding spells a path under it: the JSON
/// string bytes of `<home>/`. The nightly's build-script outputs live
/// there, so the package ids,
/// spans and paths of an API name it. The rawr half is shared per machine
/// (D1153.1), so what an API means leaves the home out: the same crates
/// mean the same on any home.
pub struct Home(Option<Box<[u8]>>);

/// What a path under rawr's home is named in an API's meaning.
const HOME: &[u8] = b"$RAWR_HOME/";

impl Home {
    /// A home that names nothing: what a graph that names no path under
    /// any home means is its encoding's SHA-256.
    #[must_use]
    pub const fn none() -> Self {
        Self(None)
    }

    /// The home at `home`. A home no JSON string spells names nothing.
    #[must_use]
    pub fn at(home: &std::path::Path) -> Self {
        let mut spelled = home.as_os_str().to_owned();
        spelled.push(std::path::MAIN_SEPARATOR_STR);
        let spelled = spelled
            .to_str()
            .and_then(|text| serde_json::to_string(text).ok())
            .and_then(|json| Some(json.get(1..json.len().checked_sub(1)?)?.as_bytes().into()));
        Self(spelled)
    }

    /// What the semantic encoding given in `parts`, in order, means: its
    /// SHA-256 with each path under this home named [`HOME`]. A path lies
    /// within one part, since each part is whole JSON values.
    pub fn fingerprint<'a>(&self, parts: impl IntoIterator<Item = &'a [u8]>) -> super::Fingerprint {
        use sha2::{Digest as _, Sha256};
        let mut digest = Sha256::new();
        let finder = self.0.as_deref().map(memchr::memmem::Finder::new);
        for part in parts {
            let Some(finder) = &finder else {
                digest.update(part);
                continue;
            };
            let mut start = 0;
            for found in finder.find_iter(part) {
                digest.update(&part[start..found]);
                digest.update(HOME);
                start = found + finder.needle().len();
            }
            digest.update(&part[start..]);
        }
        super::Fingerprint(digest.finalize().into())
    }
}

/// Encode one semantic API document, whatever its size, in one pass: a
/// large program's API is never refused (no resource gating).
/// `account.bytes` records the encoded size.
pub(crate) fn encode(value: &impl Serialize, account: &mut super::Account) -> Result<Vec<u8>> {
    let output = encode_once(value)?;
    admit(output.len(), account)?;
    Ok(output)
}

/// Encode `value` in one pass, without recording it: the caller records
/// the documents it composes from it.
pub fn encode_once(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut output = Fallible {
        output: Vec::new(),
        failed: None,
    };
    let result = serde_json::to_writer(&mut output, value);
    if let Some(source) = output.failed {
        return Err(Error::Allocation {
            operation: "semantic API encoding",
            source,
        });
    }
    result.map_err(|error| Error::Extraction {
        code: "semantic-api-encoding",
        reason: error.to_string().into_boxed_str(),
    })?;
    Ok(output.output)
}

/// Record one composed semantic document of `length` bytes as `measure` does.
pub(crate) fn admit(length: usize, account: &mut super::Account) -> Result<()> {
    account.charge(1, length)
}

/// A buffer whose growth is fallible, so an allocator failure is an
/// `Error::Allocation` rather than an abort.
struct Fallible {
    output: Vec<u8>,
    failed: Option<std::collections::TryReserveError>,
}

impl std::io::Write for Fallible {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        if let Err(error) = self.output.try_reserve(buffer.len()) {
            self.failed = Some(error);
            return Err(std::io::Error::other("semantic API allocation failed"));
        }
        self.output.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn artifact_bytes_and_crate_hash_do_not_change_semantics_but_crate_identity_does() {
        let semantic = |digest: &str, crate_hash: &str, stable_crate_id: &str| {
            let invocation: super::super::Invocation = serde_json::from_value(serde_json::json!({
                "package_id": "p", "root_aliases": [], "target": "t", "target_kind": "proc-macro",
                "crate_types": ["proc-macro"], "crate_name": "m", "edition": "2021",
                "compilation": "c", "host": "h", "selected_target": "s", "features": [],
                "artifact": {"length": digest.len(), "digest": digest, "profile": "dev",
                    "crate_hash": crate_hash, "stable_crate_id": stable_crate_id},
                "compiler_commit": "x", "unit_correlation": digest, "unit_key": "u",
                "dependencies": [], "sysroot": [],
            }))
            .expect("the invocation decodes");
            serde_json::to_vec(&super::Invocations(&[invocation])).expect("semantics encode")
        };
        assert_eq!(semantic("a", "h1", "i"), semantic("bb", "h1", "i"));
        // A body edit changes the SVH, not what the extracted API says.
        assert_eq!(semantic("a", "h1", "i"), semantic("a", "h2", "i"));
        assert_ne!(semantic("a", "h1", "i"), semantic("a", "h1", "j"));
    }

    /// The same crates mean the same on any rawr home: a package id and
    /// span under the home name it, and the meaning names it
    /// `$RAWR_HOME` (D1153.1). A path outside the home still counts.
    #[test]
    fn an_apis_meaning_leaves_out_rawrs_home() {
        use std::path::Path;
        let encoding = |home: &str, outside: &str| {
            format!(
                r#"{{"package_id":"path+file://{home}/canonical/semver-1.0.0-a1/#semver@1.0.0","span":{{"file":"{home}/canonical/semver-1.0.0-a1/src/lib.rs"}},"other":"{outside}/src/lib.rs"}}"#
            )
        };
        let meaning = |home: &str, outside: &str| {
            let encoding = encoding(home, outside);
            let (head, body) = encoding.split_at(encoding.find(",\"span\"").unwrap());
            super::Home::at(Path::new(home)).fingerprint([head.as_bytes(), body.as_bytes()])
        };
        assert_eq!(
            meaning("/homes/one", "/project"),
            meaning("/homes/two/deeper", "/project")
        );
        assert_ne!(
            meaning("/homes/one", "/project"),
            meaning("/homes/one", "/elsewhere")
        );
        // A home that is a prefix of another directory's name is not it.
        assert_ne!(
            meaning("/homes/one", "/homes/one-other"),
            meaning("/homes/two", "/homes/two-other")
        );
    }
}
