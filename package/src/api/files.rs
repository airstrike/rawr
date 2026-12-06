//! Module that defines the public file-based API of [`Engine`].
#![cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]

use crate::{eval, Compiler};
use rawr_runtime::types::dynamic::Variant;
use rawr_runtime::Engine;
use std::path::Path;

/// Read the contents of a file into a string, without its shebang line.
pub(crate) fn read(path: impl AsRef<Path>) -> Result<String, eval::Error> {
    let path = path.as_ref();
    let mut contents =
        std::fs::read_to_string(path).map_err(|error| eval::Error::read(path, error))?;
    if contents.starts_with("#!") {
        match contents.find('\n') {
            Some(n) => {
                contents.drain(0..n).count();
            }
            None => contents.clear(),
        }
    }
    Ok(contents)
}

/// Evaluate a script file, returning the result value or an error.
///
/// Not available under `WASM`.
///
/// # Example
///
/// ```no_run
/// # fn main() -> Result<(), rawr_package::eval::Error> {
/// let result = rawr_package::eval_file::<i64>("script.rs")?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns the file's read failure, its compile failure or its run's.
#[inline]
pub fn eval_file<T: Variant + Clone>(path: impl AsRef<Path>) -> Result<T, eval::Error> {
    let contents = read(path)?;
    Compiler::new(&Engine::new()).eval::<T>(&contents)
}

/// Evaluate a file.
///
/// Not available under `WASM`.
///
/// # Example
///
/// ```no_run
/// # fn main() -> Result<(), rawr_package::eval::Error> {
/// rawr_package::run_file("script.rs")?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns the file's read failure, its compile failure or its run's.
#[inline]
pub fn run_file(path: impl AsRef<Path>) -> Result<(), eval::Error> {
    let contents = read(path)?;
    Compiler::new(&Engine::new()).run(&contents)
}
