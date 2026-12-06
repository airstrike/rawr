//! A crate's `#[test]` functions run in the generation published on this
//! thread, each called as a call from native code into script code, as
//! the libtest binary `cargo test` builds runs them (#1653).

use std::path::{Path, PathBuf};

use super::harness;
use super::Test;
use crate::reload;
use rawr_runtime::{diagnostic, program, Dynamic, EvalAltResult};

/// The tests of the generation published on this thread, whose files are
/// named from `root`, the package's.
struct Published {
    root: PathBuf,
}

impl harness::Tests for Published {
    fn call(&mut self, test: &Test) -> Result<Dynamic, Box<EvalAltResult>> {
        let _entry = rawr_runtime::future::entry();
        let missing = || rawr_runtime::future::error(format!("no test `{}`", test.name()));
        let program = rawr_runtime::island::program().ok_or_else(missing)?;
        let package = program.package();
        let function = program
            .items()
            .find(|item| item.key().package() == package && test.names(item.key()))
            .ok_or_else(missing)?;
        program
            .invoke(function, &mut [])
            .map_err(|error| match error {
                program::Error::Evaluation { error, .. } => error,
                error => rawr_runtime::future::error(error.to_string()),
            })
    }

    fn located(&self, error: &EvalAltResult) -> diagnostic::Report {
        diagnostic::located(error).unwrap_or_else(|| {
            diagnostic::Report::error(
                diagnostic::code::ENVIRONMENT_DIAGNOSTIC,
                rawr_runtime::future::message(error),
            )
            .finish()
        })
    }

    fn named<'path>(&self, path: &'path Path) -> &'path Path {
        path.strip_prefix(&self.root).unwrap_or(path)
    }
}

/// Run `tests`, those of `generation`, which is published on this thread,
/// as libtest runs those `options` selects. The status is libtest's.
#[must_use]
pub fn run(tests: &[Test], options: &harness::Options, generation: &reload::Generation) -> u8 {
    let root = generation.source().entry_package().root().to_path_buf();
    harness::run(tests, options, &mut Published { root })
}
