//! The project build's output of a build script, put in place of the
//! nightly's own when a unit of its package compiles (D609.4). A script
//! that asks its toolchain what it supports (proc-macro2's span probes,
//! slotmap's `nightly`, libm's optimization level and target features)
//! gives the nightly other `cfg`s and `rustc-env` values than the
//! project's stable toolchain, so the nightly's table of the crate would
//! differ from the one the project's build compiles. The unit is
//! compiled with the project's `cfg`s and values instead.
//!
//! Every unit given an entry tracks it, so another output compiles it
//! again, and a note beside the script's run says what the compile took
//! ([`crate::record::replayed_beside`]): rawr reads Cargo's message of the
//! run as the compile took it, and a run with no note was compiled before
//! its entry was given. The nightly's run still writes `OUT_DIR`, whose
//! files are compared as before. A variable only the nightly's run sets
//! can't be taken away from rustc, so such a unit takes the nightly's
//! output and its table stays with the project.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::record;

/// The features `compiler`, a unit's rustc arguments, enables: each
/// `--cfg feature=".."` Cargo passes, as its build script saw them.
fn features(compiler: &[String]) -> Vec<String> {
    let mut features = Vec::new();
    let mut rest = compiler.iter();
    while let Some(argument) = rest.next() {
        let cfg = match argument.strip_prefix("--cfg") {
            Some("") => rest.next().map(String::as_str),
            Some(joined) => joined.strip_prefix('='),
            None => None,
        };
        if let Some(feature) = cfg
            .and_then(|cfg| cfg.strip_prefix("feature="))
            .and_then(|value| value.strip_prefix('"'))
            .and_then(|value| value.strip_suffix('"'))
        {
            features.push(feature.to_owned());
        }
    }
    features
}

/// A unit given the project's output of its package's build script.
pub(super) struct Replay {
    entry: String,
    value: String,
    nightly: record::Script,
    /// The project's output when the unit takes it: none when the run gave
    /// the same, or when the project's can't replace the run's.
    project: Option<record::Script>,
    note: PathBuf,
}

impl Replay {
    /// The entry of the unit Cargo compiles in this process, by its
    /// package and the features `compiler`'s `--cfg feature=".."`s enable:
    /// the project's output its [`record::script_entry`] carries, with each
    /// value under
    /// `OUT_DIR` in the unit's own `OUT_DIR`. A note an earlier compile left
    /// beside the run goes first, so the note always tells this compile.
    ///
    /// # Errors
    ///
    /// The earlier note can't be removed, or the entry isn't a script.
    pub(super) fn of(compiler: &[String]) -> Result<Option<Self>, String> {
        let Some(out_dir) = env::var_os("OUT_DIR").map(PathBuf::from) else {
            return Ok(None);
        };
        let Some(note) = record::replayed_beside(&out_dir) else {
            return Ok(None);
        };
        match fs::remove_file(&note) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("removing {}: {error}", note.display())),
        }
        let (Ok(name), Ok(version)) = (env::var("CARGO_PKG_NAME"), env::var("CARGO_PKG_VERSION"))
        else {
            return Ok(None);
        };
        let entry = record::script_entry(&name, &version, &features(compiler));
        let Ok(value) = env::var(&entry) else {
            return Ok(None);
        };
        let mut project = serde_json::from_str::<record::Script>(&value)
            .map_err(|error| format!("reading {entry}: {error}"))?;
        let Some(nightly) = ran(&out_dir) else {
            return Ok(None);
        };
        for (_, value) in &mut project.env {
            *value = within(value, &out_dir);
        }
        let unset = nightly
            .env
            .iter()
            .any(|(name, _)| !project.env.iter().any(|(kept, _)| kept == name));
        let project = (!unset && !same(&nightly, &project)).then_some(project);
        Ok(Some(Self {
            entry,
            value,
            nightly,
            project,
            note,
        }))
    }

    /// `compiler`'s arguments, with the nightly run's `cfg`s taken out and
    /// the project's put in, and each of the project's values set as the
    /// unit's environment for `env!` and `option_env!`, when the unit takes
    /// the project's output.
    pub(super) fn arguments(&self, compiler: &[String]) -> Vec<String> {
        let Some(project) = &self.project else {
            return compiler.to_vec();
        };
        let mut taken = self.nightly.cfgs.clone();
        let mut arguments = Vec::with_capacity(compiler.len() + 2 * project.cfgs.len());
        let mut rest = compiler.iter();
        while let Some(argument) = rest.next() {
            if argument == "--cfg" {
                let cfg = rest.next();
                if let Some(index) = cfg.and_then(|cfg| taken.iter().position(|own| own == cfg)) {
                    taken.swap_remove(index);
                    continue;
                }
                arguments.push(argument.clone());
                arguments.extend(cfg.cloned());
                continue;
            }
            arguments.push(argument.clone());
        }
        for cfg in &project.cfgs {
            arguments.extend(["--cfg".to_owned(), cfg.clone()]);
        }
        if !project.env.is_empty() {
            arguments.push("-Zunstable-options".to_owned());
        }
        for (name, value) in &project.env {
            arguments.extend(["--env-set".to_owned(), format!("{name}={value}")]);
        }
        arguments
    }

    /// The variable the unit tracks in its env dep-info, and its value.
    pub(super) fn tracked(&self) -> (&str, &str) {
        (&self.entry, &self.value)
    }

    /// Note beside the script's run the output the unit was compiled with.
    ///
    /// # Errors
    ///
    /// The note can't be written.
    pub(super) fn note(&self) -> Result<(), String> {
        let taken = self.project.as_ref().unwrap_or(&self.nightly);
        let bytes = serde_json::to_vec(taken).map_err(|error| error.to_string())?;
        fs::write(&self.note, bytes)
            .map_err(|error| format!("writing {}: {error}", self.note.display()))
    }
}

/// The `cfg`s and `rustc-env` values the build-script run whose `OUT_DIR`
/// is `out_dir` gave, from the `output` Cargo saved beside it, in both of
/// Cargo's spellings (`cargo:` and `cargo::`).
fn ran(out_dir: &Path) -> Option<record::Script> {
    let output = fs::read_to_string(out_dir.parent()?.join("output")).ok()?;
    let mut script = record::Script {
        cfgs: Vec::new(),
        env: Vec::new(),
    };
    for line in output.lines() {
        let Some(instruction) = line
            .strip_prefix("cargo::")
            .or_else(|| line.strip_prefix("cargo:"))
        else {
            continue;
        };
        let Some((key, value)) = instruction.split_once('=') else {
            continue;
        };
        match key {
            "rustc-cfg" => script.cfgs.push(value.to_owned()),
            "rustc-env" => {
                if let Some((name, value)) = value.split_once('=') {
                    script.env.push((name.to_owned(), value.to_owned()));
                }
            }
            _ => {}
        }
    }
    Some(script)
}

/// Whether two outputs give a unit the same `cfg`s and values, in any
/// order.
fn same(left: &record::Script, right: &record::Script) -> bool {
    let sorted = |script: &record::Script| {
        let mut cfgs = script.cfgs.clone();
        cfgs.sort_unstable();
        let mut env = script.env.clone();
        env.sort_unstable();
        (cfgs, env)
    };
    sorted(left) == sorted(right)
}

/// `value` with a leading `$OUT_DIR` read as `out_dir`.
fn within(value: &str, out_dir: &Path) -> String {
    match value.strip_prefix("$OUT_DIR") {
        Some("") => out_dir.display().to_string(),
        Some(rest) if rest.starts_with('/') => format!("{}{rest}", out_dir.display()),
        _ => value.to_owned(),
    }
}
