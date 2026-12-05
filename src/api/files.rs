//! Module that defines the public file-based API of [`Engine`].
#![cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]

use crate::package::{eval, Compiler};
use crate::types::dynamic::Variant;
use crate::{Engine, Scope, AST};
use std::path::{Path, PathBuf};

impl Engine {
    /// Read the contents of a file into a string, without its shebang line.
    fn read_file(path: impl AsRef<Path>) -> Result<String, eval::Error> {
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
    /// The body of [`Compiler::compile_file`](crate::package::Compiler::compile_file).
    #[inline(always)]
    pub(crate) fn compile_file(&self, path: PathBuf) -> Result<AST, eval::Error> {
        self.compile_file_with_scope(&Scope::new(), path)
    }
    /// The body of [`Compiler::compile_file_with_scope`](crate::package::Compiler::compile_file_with_scope).
    #[inline]
    pub(crate) fn compile_file_with_scope(
        &self,
        scope: &Scope,
        path: PathBuf,
    ) -> Result<AST, eval::Error> {
        let contents = Self::read_file(&path)?;
        let mut ast = self.compile_scripts_named(scope, [contents], &path.to_string_lossy())?;
        ast.set_source(path.to_string_lossy().as_ref());
        Ok(ast)
    }
    /// The body of [`Compiler::eval_file`](crate::package::Compiler::eval_file).
    #[inline]
    pub(crate) fn eval_file<T: Variant + Clone>(&self, path: PathBuf) -> Result<T, eval::Error> {
        let contents = Self::read_file(path)?;
        Compiler::new(self).eval::<T>(&contents)
    }
    /// The body of [`Compiler::eval_file_with_scope`](crate::package::Compiler::eval_file_with_scope).
    #[inline]
    pub(crate) fn eval_file_with_scope<T: Variant + Clone>(
        &self,
        scope: &mut Scope,
        path: PathBuf,
    ) -> Result<T, eval::Error> {
        let contents = Self::read_file(path)?;
        Compiler::new(self).eval_with_scope(scope, &contents)
    }
    /// The body of [`Compiler::run_file`](crate::package::Compiler::run_file).
    #[inline]
    pub(crate) fn run_file(&self, path: PathBuf) -> Result<(), eval::Error> {
        let contents = Self::read_file(path)?;
        Compiler::new(self).run(&contents)
    }
    /// The body of [`Compiler::run_file_with_scope`](crate::package::Compiler::run_file_with_scope).
    #[inline]
    pub(crate) fn run_file_with_scope(
        &self,
        scope: &mut Scope,
        path: PathBuf,
    ) -> Result<(), eval::Error> {
        let contents = Self::read_file(path)?;
        Compiler::new(self).run_with_scope(scope, &contents)
    }
}

/// Evaluate a script file, returning the result value or an error.
///
/// Not available under `WASM`.
///
/// # Example
///
/// ```no_run
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// let result = rawr::eval_file::<i64>("script.rs")?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns the file's read failure, its compile failure or its run's.
#[inline]
pub fn eval_file<T: Variant + Clone>(path: impl AsRef<Path>) -> Result<T, eval::Error> {
    let contents = Engine::read_file(path)?;
    Compiler::new(&Engine::new()).eval::<T>(&contents)
}

/// Evaluate a file.
///
/// Not available under `WASM`.
///
/// # Example
///
/// ```no_run
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// rawr::run_file("script.rs")?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns the file's read failure, its compile failure or its run's.
#[inline]
pub fn run_file(path: impl AsRef<Path>) -> Result<(), eval::Error> {
    let contents = Engine::read_file(path)?;
    Compiler::new(&Engine::new()).run(&contents)
}
