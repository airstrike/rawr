//! The universe runner: one runner built ahead of time that serves every
//! program whose native calls it covers, as `?play` runs snippets (#434,
//! #436).
//!
//! It names each script type by its index in the program's definition
//! order (`__RawrScript0`, `__RawrScript1`, ..), so the runner names no
//! script type and two programs that differ only in their type names run
//! on one binary. A module with its own `main` is a program of its own
//! there, and counts its types from zero, so one runner serves each of
//! the programs it holds as it serves a snippet that is one of them
//! (#1000). A project's runner names script types as the program does,
//! so `type_name` and iced's window title are the program's (D594).
//!
//! The setting is one per process. `rawr-import` takes it from
//! `RAWR_UNIVERSE_RUNNER=1` when it builds the runner; the generated runner
//! sets it itself before it compiles a program, so both compile the
//! program alike.
//!
//! The browser's universe is also built a second time with its debugger
//! (D1071): `RAWR_UNIVERSE_DEBUGGER=1` gives every runner this process
//! builds rawr's `browser-debugger` feature, which runs each program the
//! universe loads in a browser under a debugger the page asks. The
//! feature is in the runner's manifest, so a runner with it is never one
//! built without it.
//!
//! A caller may take each runner elsewhere ([`delivery`]).

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(target_arch = "wasm32"))]
pub mod delivery;

static UNIVERSE: AtomicBool = AtomicBool::new(false);

static DEBUGGER: AtomicBool = AtomicBool::new(false);

/// The variable that makes `rawr-import` build a universe runner.
pub const VARIABLE: &str = "RAWR_UNIVERSE_RUNNER";

/// The variable that gives each runner rawr's browser debugger.
pub const DEBUGGER_VARIABLE: &str = "RAWR_UNIVERSE_DEBUGGER";

/// Make this process compile programs as a universe runner does.
pub fn set() {
    UNIVERSE.store(true, Ordering::Relaxed);
}

/// Whether this process compiles programs as a universe runner does.
#[must_use]
pub fn enabled() -> bool {
    UNIVERSE.load(Ordering::Relaxed)
}

/// Give each runner this process builds rawr's browser debugger.
pub fn debug() {
    DEBUGGER.store(true, Ordering::Relaxed);
}

/// Whether each runner this process builds has rawr's browser debugger.
#[must_use]
pub fn debugged() -> bool {
    DEBUGGER.load(Ordering::Relaxed)
}
