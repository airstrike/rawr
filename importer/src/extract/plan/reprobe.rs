//! The probe of a grown demand over the artifacts an earlier probe of the
//! same build read (#1618).
//!
//! A demand round of one build changes only what the probe extracts. The
//! driver grows each selected crate's table in the reuse directory with the
//! units the new demand reaches, and the staged tables then replay the
//! demand as shared bindings: no harness, no build, no copy and no bundle.
//! The probe reads the sealed bundle's artifacts the earlier plan names;
//! its protocol sidecars are not kept, since the tables answer the demand.
//!
//! The bound plan is kept beside the staged plans under the build it is
//! of, so a later process whose demand grew runs it again too, for the
//! crates whose tables lack a unit, rather than building the harness
//! (#2755). A kept plan whose artifacts changed or went fails its run,
//! and the demand is probed the ordinary way.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::cargo;
use crate::process::{self, Program};
use crate::{Error, Result};

/// The file beside the staged plans that keeps a project's latest bound
/// probe plan. Its name starts with a dot, so retiring staged entries
/// passes it by.
const KEPT: &str = ".reprobe";

/// One bound probe plan of a build, which a later demand runs again.
pub(crate) struct Reprobe {
    plan: Box<[u8]>,
    reuse: PathBuf,
}

/// A kept [`Reprobe`] as its file holds it, under the build it is of.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Kept<Plan> {
    build: String,
    reuse: PathBuf,
    plan: Plan,
}

impl Reprobe {
    /// The plan `plan` bound, whose tables the driver keeps in `reuse`.
    pub(super) fn of(plan: &[u8], reuse: &Path) -> Self {
        Self {
            plan: plan.into(),
            reuse: reuse.to_path_buf(),
        }
    }

    /// Keep this plan in `staged`, the project's staged tables, as the
    /// latest of the build `build` names; it replaces the one kept
    /// before. Best effort: a plan not kept leaves a later process to
    /// probe the ordinary way.
    pub(crate) fn keep(&self, staged: &Path, build: &[u8; 32]) {
        let Ok(plan) = std::str::from_utf8(&self.plan) else {
            return;
        };
        let Ok(plan) = RawValue::from_string(plan.to_owned()) else {
            return;
        };
        let kept = Kept {
            build: crate::extract::engine::hex(build),
            reuse: self.reuse.clone(),
            plan,
        };
        let Ok(bytes) = serde_json::to_vec(&kept) else {
            return;
        };
        let temporary = staged.join(format!("{KEPT}.{}", std::process::id()));
        let _ = fs::create_dir_all(staged)
            .and_then(|()| fs::write(&temporary, &bytes))
            .and_then(|()| fs::rename(&temporary, staged.join(KEPT)));
    }

    /// The plan `staged` keeps for the build `build` names: none when it
    /// keeps another build's, or one an older plan schema wrote.
    pub(crate) fn kept(staged: &Path, build: &[u8; 32]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Schema {
            schema: u32,
        }
        let bytes = fs::read(staged.join(KEPT)).ok()?;
        let kept = serde_json::from_slice::<Kept<Box<RawValue>>>(&bytes).ok()?;
        if kept.build != crate::extract::engine::hex(build) {
            return None;
        }
        let schema = serde_json::from_str::<Schema>(kept.plan.get()).ok()?;
        (schema.schema == super::PLAN_SCHEMA).then(|| Self {
            plan: kept.plan.get().as_bytes().into(),
            reuse: kept.reuse,
        })
    }

    /// Run the probe again in `directory`, for `demand`: the driver grows
    /// the tables of the reuse directory, and the sidecars it writes go.
    /// `crates`, by unit correlation, are the selected crates it extracts
    /// when only some lack a unit; none extracts every crate of the plan.
    pub(crate) fn run(
        &self,
        native: &impl process::ProductionReplay,
        demand: &[cargo::DemandPath],
        crates: Option<&[Box<str>]>,
        directory: &Path,
        limits: &cargo::Limits,
    ) -> Result<()> {
        let plan = self.bound(demand, crates)?;
        let io = |operation: &'static str, path: &Path| {
            let path = path.to_path_buf();
            move |source| Error::Io {
                operation,
                path,
                source,
            }
        };
        let _ = fs::remove_dir_all(directory);
        let protocol = directory.join(super::PROTOCOL_DIRECTORY);
        fs::create_dir_all(&protocol).map_err(io("create reprobe directory", &protocol))?;
        let plan_file = directory.join(super::PLAN_FILE);
        let source = directory.join(super::PROBE_SOURCE_FILE);
        fs::write(&plan_file, plan).map_err(io("write reprobe plan", &plan_file))?;
        fs::write(&source, super::PROBE_SOURCE).map_err(io("write reprobe source", &source))?;
        let arguments = vec![
            "--probe".into(),
            native.rustc().as_os_str().to_owned(),
            plan_file.into_os_string(),
            protocol.into_os_string(),
            source.into_os_string(),
            self.reuse.as_os_str().to_owned(),
        ];
        let environment = process::driver_library(native.rustc(), &[])
            .into_iter()
            .collect();
        let command = process::Command::probe(arguments, directory.to_path_buf(), environment)?;
        crate::progress::probed();
        native
            .run(&command, limits.process_limits())?
            .checked(Program::Driver)?;
        let _ = fs::remove_dir_all(directory);
        Ok(())
    }

    /// The plan's bytes for `demand`, its entries narrowed to `crates`
    /// when some are named. A narrowing that leaves no entry is refused:
    /// the plan is of other crates, and the probe would grow nothing.
    fn bound(&self, demand: &[cargo::DemandPath], crates: Option<&[Box<str>]>) -> Result<Vec<u8>> {
        let invalid = |reason: String| Error::Extraction {
            code: "reprobe-plan",
            reason: reason.into_boxed_str(),
        };
        let mut plan = serde_json::from_slice::<serde_json::Value>(&self.plan)
            .map_err(|error| invalid(error.to_string()))?;
        let fields = plan
            .as_object_mut()
            .ok_or_else(|| invalid("the plan is not an object".into()))?;
        // As the plan's own encoding has it: an empty demand is omitted.
        if demand.is_empty() {
            fields.remove("demand");
        } else {
            fields.insert(
                "demand".into(),
                serde_json::to_value(demand).map_err(|error| invalid(error.to_string()))?,
            );
        }
        if let Some(crates) = crates {
            let entries = fields
                .get_mut("entries")
                .and_then(serde_json::Value::as_array_mut)
                .ok_or_else(|| invalid("the plan has no entries".into()))?;
            entries.retain(|entry| {
                entry
                    .get("unit_correlation")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|correlation| {
                        crates.iter().any(|named| named.as_ref() == correlation)
                    })
            });
            if entries.is_empty() {
                return Err(invalid("the plan names none of the crates".into()));
            }
            // The driver retires no other crate's table, which the staged
            // entries of the crates left out name.
            fields.insert("narrowed".into(), serde_json::Value::Bool(true));
        }
        serde_json::to_vec(&plan).map_err(|error| invalid(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::Reprobe;

    fn scratch(name: &str) -> PathBuf {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-reprobe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn plan(schema: u32) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema": schema,
            "entries": [
                {"unit_correlation": "aa", "crate_name": "first"},
                {"unit_correlation": "bb", "crate_name": "second"},
            ],
            "demand": [],
        }))
        .unwrap()
    }

    /// A later process reads the plan its build kept, and no other build's
    /// (#2755).
    #[test]
    fn a_kept_plan_is_read_again_for_its_build_alone() {
        let staged = scratch("kept");
        let reuse = staged.join("reuse");
        let build = [7; 32];
        Reprobe::of(&plan(super::super::PLAN_SCHEMA), &reuse).keep(&staged, &build);
        let kept = Reprobe::kept(&staged, &build).expect("the build's own plan is kept");
        assert_eq!(kept.reuse, reuse, "the plan grows the same tables");
        let read = serde_json::from_slice::<serde_json::Value>(&kept.plan).unwrap();
        assert_eq!(read["entries"][1]["crate_name"], "second");
        assert!(
            Reprobe::kept(&staged, &[8; 32]).is_none(),
            "another build's demand reads no plan of this build"
        );
        Reprobe::of(&plan(super::super::PLAN_SCHEMA - 1), &reuse).keep(&staged, &build);
        assert!(
            Reprobe::kept(&staged, &build).is_none(),
            "a plan an older schema wrote is not run"
        );
        let _ = fs::remove_dir_all(&staged);
    }

    /// The plan run again extracts only the crates whose tables lack a
    /// unit, and a plan of none of them is refused.
    #[test]
    fn a_reprobe_narrows_to_the_crates_that_lack_units() {
        let reprobe = Reprobe::of(&plan(super::super::PLAN_SCHEMA), &PathBuf::from("reuse"));
        let narrowed = reprobe.bound(&[], Some(&["bb".into()])).unwrap();
        let narrowed = serde_json::from_slice::<serde_json::Value>(&narrowed).unwrap();
        let entries = narrowed["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "only the lacking crate is probed");
        assert_eq!(entries[0]["unit_correlation"], "bb");
        assert!(
            narrowed.get("demand").is_none(),
            "an empty demand is omitted"
        );
        let whole = reprobe.bound(&[], None).unwrap();
        let whole = serde_json::from_slice::<serde_json::Value>(&whole).unwrap();
        assert_eq!(whole["entries"].as_array().unwrap().len(), 2);
        assert!(
            reprobe.bound(&[], Some(&["cc".into()])).is_err(),
            "a plan of other crates grows nothing"
        );
    }
}
