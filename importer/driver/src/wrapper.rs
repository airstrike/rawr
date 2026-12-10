//! The driver as rawr's own rustc wrapper (D866): `rawr-import-driver
//! RUSTC ARGUMENTS..`, as Cargo runs a `RUSTC_WRAPPER`. A unit of one of
//! the generated crates [`record::ROOTS`] names is checked in this process,
//! and its native instances of marked generics are recorded beside its
//! artifact ([`walk`]), with what its native code uses of the marked
//! modules ([`used`]); every other unit, and every query Cargo makes of
//! rustc, runs rustc itself, so dependencies build exactly as Cargo builds
//! them and the shared cache is untouched. A unit whose package's build
//! script the project's build ran is compiled with that run's output in
//! place of the nightly's ([`script`], D609.4).

#[path = "wrapper/calls.rs"]
mod calls;
#[path = "wrapper/identity.rs"]
mod identity;
#[path = "wrapper/rule_c.rs"]
mod rule_c;
#[path = "wrapper/script.rs"]
mod script;
#[path = "wrapper/used.rs"]
mod used;
#[path = "wrapper/walk.rs"]
mod walk;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustc_middle::ty::TyCtxt;
use rustc_span::Symbol;

use crate::record;

/// Whether the driver was started as a wrapper: its first argument is the
/// rustc Cargo would have run, never one of the driver's own modes.
pub(crate) fn wraps(arguments: &[String]) -> bool {
    arguments
        .get(1)
        .is_some_and(|first| !first.starts_with("--"))
}

/// Run the compilation `arguments` (the driver, then rustc and its
/// arguments) asks for.
pub(crate) fn run(arguments: &[String]) -> Result<ExitCode, String> {
    let compiler = &capped(&arguments[1..]);
    if let Some(out) = measured(compiler) {
        return measure(compiler, out);
    }
    let Some(unit) = unit(compiler) else {
        return pass(compiler);
    };
    let script = script::Replay::of(compiler)?;
    let recorded = named(record::ROOTS, &unit.manifest);
    let called = calls::named(&unit.manifest);
    if !recorded && called.is_none() && script.is_none() {
        return pass(compiler);
    }
    let arguments = script
        .as_ref()
        .map_or_else(|| compiler.to_vec(), |script| script.arguments(compiler));
    // A record depends on this driver; a replay doesn't.
    let driver = (recorded || called.is_some())
        .then(env::current_exe)
        .and_then(Result::ok);
    check(
        &arguments,
        Checked {
            artifact: unit.artifact,
            recorded,
            called,
            script,
            driver,
            result: None,
        },
    )
}

/// The file a canonical copy's package directory holds its pin in,
/// `rawr_location::canonical::PIN_FILE`, which the driver doesn't link.
const PIN_FILE: &str = ".rawr-pinned";

/// `compiler` with `--cap-lints=allow` when it compiles a package that is
/// rawr's canonical copy of a registry or git package (D1126.1), one whose
/// directory holds its pin. Cargo caps the lints of every package that is
/// not a path package, so a lint a newer rustc denies never fails a
/// dependency's build. A copy is a path package to Cargo, so its lints
/// stay uncapped unless the wrapper caps them as Cargo caps the
/// original's.
fn capped(compiler: &[String]) -> Vec<String> {
    let mut compiler = compiler.to_vec();
    let copy = env::var_os("CARGO_MANIFEST_DIR")
        .is_some_and(|directory| Path::new(&directory).join(PIN_FILE).is_file());
    let given = compiler
        .iter()
        .any(|argument| argument.starts_with("--cap-lints"));
    if copy && !given && compiler.iter().any(|argument| argument == "--crate-name") {
        compiler.push("--cap-lints=allow".to_owned());
    }
    compiler
}

/// A unit Cargo asks rustc to compile: its manifest directory and the
/// `.rmeta` its records go beside.
struct Unit {
    manifest: PathBuf,
    artifact: PathBuf,
}

/// The unit `compiler` compiles, or none for a query Cargo makes of rustc.
fn unit(compiler: &[String]) -> Option<Unit> {
    if compiler
        .iter()
        .any(|argument| argument.starts_with("--print"))
    {
        return None;
    }
    let manifest = env::var("CARGO_MANIFEST_DIR").ok()?;
    let manifest = fs::canonicalize(&manifest).unwrap_or_else(|_| PathBuf::from(manifest));
    let value = |flag: &str| {
        compiler
            .iter()
            .position(|argument| argument == flag)
            .and_then(|index| compiler.get(index + 1))
    };
    let name = value("--crate-name")?;
    let directory = value("--out-dir")?;
    let extra = compiler
        .iter()
        .find_map(|argument| argument.strip_prefix("extra-filename="))
        .unwrap_or("");
    Some(Unit {
        manifest,
        artifact: Path::new(directory).join(format!("lib{name}{extra}.rmeta")),
    })
}

/// Whether the variable `roots` names `manifest` among its lines.
fn named(roots: &str, manifest: &Path) -> bool {
    env::var(roots).is_ok_and(|roots| roots.lines().any(|root| Path::new(root) == manifest))
}

/// The file D1125.8's measurement of rule C goes to (`rule_c`), when
/// `RAWR_RULE_C` names one and `compiler` compiles a package Cargo was
/// asked for.
fn measured(compiler: &[String]) -> Option<PathBuf> {
    let out = env::var_os(rule_c::OUT)?;
    env::var_os("CARGO_PRIMARY_PACKAGE")?;
    if compiler
        .iter()
        .any(|argument| argument.starts_with("--print"))
        || !compiler.iter().any(|argument| argument == "--crate-name")
    {
        return None;
    }
    Some(PathBuf::from(out))
}

/// Compile the unit in this process and write rule C's measurement of it
/// to `out`.
fn measure(compiler: &[String], out: PathBuf) -> Result<ExitCode, String> {
    let mut callbacks = Measuring { out, result: None };
    let exit = rustc_driver::catch_with_exit_code(|| {
        crate::compat::compiler_entrypoint(compiler, &mut callbacks);
    });
    match callbacks.result {
        Some(Err(error)) => Err(error),
        Some(Ok(())) | None => Ok(exit),
    }
}

/// The compiler callbacks of a measured unit.
struct Measuring {
    out: PathBuf,
    result: Option<Result<(), String>>,
}

impl rustc_driver::Callbacks for Measuring {
    fn after_analysis<'tcx>(
        &mut self,
        _compiler: &rustc_interface::interface::Compiler,
        tcx: TyCtxt<'tcx>,
    ) -> rustc_driver::Compilation {
        self.result = Some(
            fs::write(&self.out, rule_c::measured(tcx))
                .map_err(|error| format!("writing {}: {error}", self.out.display())),
        );
        rustc_driver::Compilation::Stop
    }
}

/// Run rustc itself, as Cargo would have.
fn pass(compiler: &[String]) -> Result<ExitCode, String> {
    let mut command = std::process::Command::new(&compiler[0]);
    command.args(&compiler[1..]);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let error = command.exec();
        Err(format!("running `{}`: {error}", compiler[0]))
    }
    #[cfg(not(unix))]
    {
        let status = command
            .status()
            .map_err(|error| format!("running `{}`: {error}", compiler[0]))?;
        Ok(u8::try_from(status.code().unwrap_or(1)).map_or(ExitCode::FAILURE, ExitCode::from))
    }
}

/// Check the unit in this process, and write what `checked` asks of it
/// beside its artifact.
fn check(compiler: &[String], mut checked: Checked) -> Result<ExitCode, String> {
    let exit = rustc_driver::catch_with_exit_code(|| {
        crate::compat::compiler_entrypoint(compiler, &mut checked);
    });
    match checked.result {
        Some(Err(error)) => Err(error),
        Some(Ok(())) | None => Ok(exit),
    }
}

/// The compiler callbacks of a unit checked in this process: a generated
/// crate whose native instances are recorded (D866), a crate whose calls
/// are recorded (D1131.1), a unit given its project's build-script output
/// (D609.4), or any of them together, in one check (D1132.3).
struct Checked {
    artifact: PathBuf,
    recorded: bool,
    /// The variable that names this unit's calls, when they are recorded.
    called: Option<String>,
    /// The build-script output the unit takes in place of the nightly's.
    script: Option<script::Replay>,
    /// This driver, a file the unit's fingerprint depends on, so a new
    /// driver checks the unit again.
    driver: Option<PathBuf>,
    result: Option<Result<(), String>>,
}

impl rustc_driver::Callbacks for Checked {
    fn after_crate_root_parsing(
        &mut self,
        compiler: &rustc_interface::interface::Compiler,
        _krate: &mut rustc_ast::Crate,
    ) -> rustc_driver::Compilation {
        // Cargo checks the unit again when the record's roots or this
        // driver change, as it does for clippy's arguments. A recorded
        // unit's calls are tracked by its own entry only, so naming
        // another crate checks no other unit again.
        let mut tracked = compiler.sess.env_depinfo.lock();
        if self.recorded {
            let roots = env::var(record::ROOTS).unwrap_or_default();
            tracked.insert((Symbol::intern(record::ROOTS), Some(Symbol::intern(&roots))));
        }
        if let Some(called) = &self.called {
            tracked.insert((Symbol::intern(called), Some(Symbol::intern("1"))));
        }
        if let Some((entry, value)) = self.script.as_ref().map(script::Replay::tracked) {
            tracked.insert((Symbol::intern(entry), Some(Symbol::intern(value))));
        }
        drop(tracked);
        if let Some(driver) = self.driver.as_deref().and_then(Path::to_str) {
            compiler
                .sess
                .file_depinfo
                .lock()
                .insert(Symbol::intern(driver));
        }
        rustc_driver::Compilation::Continue
    }

    fn after_analysis<'tcx>(
        &mut self,
        _compiler: &rustc_interface::interface::Compiler,
        tcx: TyCtxt<'tcx>,
    ) -> rustc_driver::Compilation {
        let mut result = Ok(());
        if self.recorded {
            result = write(tcx, &self.artifact);
        }
        if result.is_ok() && self.called.is_some() {
            let calls = record::calls_beside(&self.artifact);
            result = fs::write(&calls, calls::recorded(tcx))
                .map_err(|error| format!("writing {}: {error}", calls.display()));
        }
        if result.is_ok()
            && let Some(script) = &self.script
        {
            result = script.note();
        }
        self.result = Some(result);
        rustc_driver::Compilation::Continue
    }
}

fn write(tcx: TyCtxt<'_>, artifact: &Path) -> Result<(), String> {
    let instances = walk::instances(tcx)?;
    record::Record::new(instances)
        .write(artifact)
        .map_err(|error| format!("writing the record beside {}: {error}", artifact.display()))?;
    used::uses(tcx)
        .write(artifact)
        .map_err(|error| format!("writing the uses beside {}: {error}", artifact.display()))
}
