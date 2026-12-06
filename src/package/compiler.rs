//! The compile API: compiling source for an [`Engine`] and running it.

#[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
use std::path::PathBuf;

#[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
use crate::api::files;

use crate::package::eval;
use crate::resolve::compile;
use rawr_runtime::parser::ParseResult;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::types::dynamic::Variant;
use rawr_runtime::{diagnostic, parse, Engine, Scope, AST};

/// Compiles source for an [`Engine`], whose host types, functions and
/// options it compiles against, and runs what it compiled there.
///
/// ```
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// use rawr::package::Compiler;
/// use rawr_runtime::Engine;
///
/// let engine = Engine::new();
/// let compiler = Compiler::new(&engine);
/// assert_eq!(compiler.eval::<i64>("40 + 2")?, 42);
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Compiler<'engine> {
    engine: &'engine Engine,
    /// The native metadata a runner's compiles lower against, which a
    /// use its carrier doesn't cover is refused by.
    #[cfg(feature = "rust-import")]
    native: Option<&'engine crate::package::import::runner::account::Native>,
}

impl<'engine> Compiler<'engine> {
    /// A compiler for `engine`, lending no native metadata: a runner's
    /// compiler is its [`resident::Owner`](crate::package::import::resident::Owner)'s.
    #[must_use]
    pub const fn new(engine: &'engine Engine) -> Self {
        Self {
            engine,
            #[cfg(feature = "rust-import")]
            native: None,
        }
    }

    /// The engine this compiler compiles for.
    #[must_use]
    pub const fn engine(&self) -> &'engine Engine {
        self.engine
    }

    /// This compiler, lending `native`, the native metadata its engine's
    /// generated bindings were installed from.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub(crate) const fn lending(
        self,
        native: Option<&'engine crate::package::import::runner::account::Native>,
    ) -> Self {
        Self { native, ..self }
    }

    /// The native metadata its compiles lower against, when it lends one.
    #[cfg(feature = "rust-import")]
    pub(crate) const fn native(
        &self,
    ) -> Option<&'engine crate::package::import::runner::account::Native> {
        self.native
    }

    /// Compile `scripts`, joined, at `optimization_level`, its constants
    /// propagated from `scope`, with an error that keeps no report.
    pub(crate) fn compile_scripts_with_scope_raw<S: AsRef<str>>(
        &self,
        scope: Option<&Scope>,
        scripts: impl AsRef<[S]>,
        optimization_level: rawr_runtime::OptimizationLevel,
    ) -> Result<AST, compile::Error> {
        self.compile_executable_scripts_with_scope_raw(scope, scripts, None, optimization_level)
            .map(|executable| {
                self.engine.freeze_exports(executable.host_dependencies());
                // A runtime error in this program is at the script's own text,
                // in the walker and in anything compiled from the AST.
                let positions = executable.positions();
                let mut ast = executable.into_hosted_ast();
                crate::resolve::lower_nominal::relocate(&mut ast, &mut |position| {
                    positions.located(position)
                });
                ast
            })
    }

    /// Compile a string into an [`AST`], which can be used later for evaluation.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// // Compile a script to an AST and store it for later evaluation
    /// let ast = Compiler::new(&engine).compile("40 + 2")?;
    ///
    /// for _ in 0..42 {
    ///     assert_eq!(engine.eval_ast::<i64>(&ast)?, 42);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile(&self, script: impl AsRef<str>) -> Result<AST, compile::Error> {
        self.compile_with_scope(&Scope::new(), script)
    }

    /// Compile a string into an [`AST`] using own scope, which can be used later for evaluation.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions. This allows functions
    /// to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// # {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope, OptimizationLevel};
    ///
    /// let mut engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push_constant("x", 42_i64);   // 'x' is a constant
    ///
    /// // Compile a script to an AST and store it for later evaluation.
    /// // Notice that `Full` optimization is on, so constants are folded
    /// // into function calls and operators.
    /// let ast = Compiler::new(&engine).compile_with_scope(&mut scope,
    ///             "if x > 40 { x } else { 0 }"    // all 'x' are replaced with 42
    /// )?;
    ///
    /// // Normally this would have failed because no scope is passed into the 'eval_ast'
    /// // call and so the variable 'x' does not exist.  Here, it passes because the script
    /// // has been optimized and all references to 'x' are already gone.
    /// assert_eq!(engine.eval_ast::<i64>(&ast)?, 42);
    /// # }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile_with_scope(
        &self,
        scope: &Scope,
        script: impl AsRef<str>,
    ) -> Result<AST, compile::Error> {
        self.compile_scripts_with_scope(scope, &[script])
    }

    /// When passed a list of strings, first join the strings into one large script, and then
    /// compile them into an [`AST`] using own scope, which can be used later for evaluation.
    ///
    /// The scope is useful for passing constants into the script for optimization when using
    /// [`OptimizationLevel::Full`][rawr_runtime::OptimizationLevel::Full].
    ///
    /// ## Note
    ///
    /// All strings are simply parsed one after another with nothing inserted in between, not even a
    /// newline or space.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions. This allows functions
    /// to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// # {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope, OptimizationLevel};
    ///
    /// let mut engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push_constant("x", 42_i64);   // 'x' is a constant
    ///
    /// // Compile a script made up of script segments to an AST and store it for later evaluation.
    /// // Notice that `Full` optimization is on, so constants are folded
    /// // into function calls and operators.
    /// let ast = Compiler::new(&engine).compile_scripts_with_scope(&mut scope, &[
    ///             "if x > 40",            // all 'x' are replaced with 42
    ///             "{ x } el",
    ///             "se { 0 }"              // segments do not need to be valid scripts!
    /// ])?;
    ///
    /// // Normally this would have failed because no scope is passed into the 'eval_ast'
    /// // call and so the variable 'x' does not exist.  Here, it passes because the script
    /// // has been optimized and all references to 'x' are already gone.
    /// assert_eq!(engine.eval_ast::<i64>(&ast)?, 42);
    /// # }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile_scripts_with_scope<S: AsRef<str>>(
        &self,
        scope: &Scope,
        scripts: impl AsRef<[S]>,
    ) -> Result<AST, compile::Error> {
        self.compile_scripts_named(scope, scripts, "<script>")
    }

    /// Compile a string containing an expression into an [`AST`],
    /// which can be used later for evaluation.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// // Compile a script to an AST and store it for later evaluation
    /// let ast = Compiler::new(&engine).compile_expression("40 + 2")?;
    ///
    /// for _ in 0..42 {
    ///     assert_eq!(engine.eval_ast::<i64>(&ast)?, 42);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile_expression(&self, script: impl AsRef<str>) -> Result<AST, compile::Error> {
        self.compile_expression_with_scope(&Scope::new(), script)
    }

    /// Compile a string containing an expression into an [`AST`] using own scope,
    /// which can be used later for evaluation.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// # {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope, OptimizationLevel};
    ///
    /// let mut engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push_constant("x", 10_i64);   // 'x' is a constant
    ///
    /// // Compile a script to an AST and store it for later evaluation.
    /// let ast = Compiler::new(&engine).compile_expression_with_scope(&mut scope,
    ///             "2 + (x + x) * 2"    // all 'x' are replaced with 10
    /// )?;
    ///
    /// // Normally this would have failed because no scope is passed into the 'eval_ast'
    /// // call and so the variable 'x' does not exist.  Here, it passes because the script
    /// // has been optimized and all references to 'x' are already gone.
    /// assert_eq!(engine.eval_ast::<i64>(&ast)?, 42);
    /// # }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile_expression_with_scope(
        &self,
        scope: &Scope,
        script: impl AsRef<str>,
    ) -> Result<AST, compile::Error> {
        self.expression_only(script.as_ref())?;
        self.compile_scripts_with_scope_raw(Some(scope), [script], self.engine.optimization_level())
    }

    /// Compile source into an opaque authority-eligible executable bundle.
    ///
    /// Unlike a bare [`AST`], this bundle retains the stable resolved metadata
    /// paired with the exact lowering produced from the same transformation.
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile_executable(
        &self,
        script: impl AsRef<str>,
    ) -> Result<crate::program::Executable, compile::Error> {
        self.compile_executable_with_scope(&Scope::new(), script)
    }

    /// Compile source into an executable bundle using constants from a scope.
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    pub fn compile_executable_with_scope(
        &self,
        scope: &Scope,
        script: impl AsRef<str>,
    ) -> Result<crate::program::Executable, compile::Error> {
        self.compile_executable_scripts_with_scope_raw(
            Some(scope),
            &[script],
            None,
            self.engine.optimization_level(),
        )
    }

    /// Compile one in-memory source this Engine already parsed (with
    /// [`Engine::parse_unit`]), naming its diagnostics by `source`: a host
    /// that judged the program from that parse (its
    /// [`crate::layer::Facts::of_unit`]) compiles the same parse, in its
    /// configuration: no feature and no target option holds.
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    #[doc(hidden)]
    pub fn compile_unit(
        &self,
        unit: parse::Unit,
        source: diagnostic::Source,
    ) -> Result<AST, compile::Error> {
        crate::package::compile::one_file(
            self.engine,
            (unit, &rawr_runtime::features::Enabled::default()),
            (source.identity(), source.text()),
            (Some(&Scope::new()), self.engine.optimization_level()),
        )
        .map(crate::program::Executable::into_hosted_ast)
    }

    /// [`Compiler::compile_unit`], with the [`crate::program::Positions`] that map a
    /// runtime error's position back to `source`.
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure.
    #[doc(hidden)]
    pub fn compile_unit_with_positions(
        &self,
        unit: parse::Unit,
        source: diagnostic::Source,
    ) -> Result<(AST, crate::program::Positions), compile::Error> {
        crate::package::compile::one_file(
            self.engine,
            (unit, &rawr_runtime::features::Enabled::default()),
            (source.identity(), source.text()),
            (Some(&Scope::new()), self.engine.optimization_level()),
        )
        .map(crate::program::Executable::into_ast_with_positions)
    }

    /// Evaluate a string as a script, returning the result value or an error.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// assert_eq!(Compiler::new(&engine).eval::<i64>("40 + 2")?, 42);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure or its run's failure.
    pub fn eval<T: Variant + Clone>(&self, script: &str) -> Result<T, eval::Error> {
        self.eval_with_scope(&mut Scope::new(), script)
    }

    /// Evaluate a string as a script with own scope, returning the result value or an error.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope};
    ///
    /// let engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push("x", 40_i64);
    ///
    /// assert_eq!(Compiler::new(&engine).eval_with_scope::<i64>(&mut scope, "x += 2; x")?, 42);
    /// assert_eq!(Compiler::new(&engine).eval_with_scope::<i64>(&mut scope, "x += 2; x")?, 44);
    ///
    /// // The variable in the scope is modified
    /// assert_eq!(scope.get_value::<i64>("x").expect("variable x should exist"), 44);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure or its run's failure.
    pub fn eval_with_scope<T: Variant + Clone>(
        &self,
        scope: &mut Scope,
        script: &str,
    ) -> Result<T, eval::Error> {
        let ast = self.compile_scripts_with_scope_raw(
            Some(scope),
            [script],
            self.engine.optimization_level(),
        )?;
        Ok(self.engine.eval_ast_with_scope(scope, &ast)?)
    }

    /// Evaluate a string containing an expression, returning the result value or an error.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// assert_eq!(Compiler::new(&engine).eval_expression::<i64>("40 + 2")?, 42);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure or its run's failure.
    pub fn eval_expression<T: Variant + Clone>(&self, script: &str) -> Result<T, eval::Error> {
        self.eval_expression_with_scope(&mut Scope::new(), script)
    }

    /// Evaluate a string containing an expression with own scope, returning the result value or an error.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope};
    ///
    /// let engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push("x", 40_i64);
    ///
    /// assert_eq!(Compiler::new(&engine).eval_expression_with_scope::<i64>(&mut scope, "x + 2")?, 42);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure or its run's failure.
    pub fn eval_expression_with_scope<T: Variant + Clone>(
        &self,
        scope: &mut Scope,
        script: &str,
    ) -> Result<T, eval::Error> {
        let ast = self.compile_expression_with_scope(scope, script)?;
        Ok(self.engine.eval_ast_with_scope(scope, &ast)?)
    }

    /// Evaluate a string as a script.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// Compiler::new(&engine).run(r#"println!("{}", 40 + 2);"#)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure or its run's failure.
    pub fn run(&self, script: &str) -> Result<(), eval::Error> {
        self.run_with_scope(&mut Scope::new(), script)
    }

    /// Evaluate a string as a script with own scope.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope};
    ///
    /// let engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push("x", 40_i64);
    ///
    /// Compiler::new(&engine).run_with_scope(&mut scope, r#"x += 2; println!("{x}");"#)?;
    ///
    /// // The variable in the scope is modified
    /// assert_eq!(scope.get_value::<i64>("x").expect("variable x should exist"), 42);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the source's compile failure or its run's failure.
    pub fn run_with_scope(&self, scope: &mut Scope, script: &str) -> Result<(), eval::Error> {
        let ast = self.compile_scripts_with_scope_raw(
            Some(scope),
            [script],
            self.engine.optimization_level(),
        )?;
        Ok(self.engine.run_ast_with_scope(scope, &ast)?)
    }

    #[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
    /// Compile a script file into an [`AST`], which can be used later for evaluation.
    ///
    /// Not available under `WASM`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// // Compile a script file to an AST and store it for later evaluation.
    /// // Notice that a PathBuf is required which can easily be constructed from a string.
    /// let ast = Compiler::new(&engine).compile_file("script.rs".into())?;
    ///
    /// for _ in 0..42 {
    ///     engine.eval_ast::<i64>(&ast)?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the file's read failure or its compile failure.
    pub fn compile_file(&self, path: PathBuf) -> Result<AST, eval::Error> {
        self.compile_file_with_scope(&Scope::new(), path)
    }

    #[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
    /// Compile a script file into an [`AST`] using own scope, which can be used later for evaluation.
    ///
    /// Not available under `WASM`.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// # {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope, OptimizationLevel};
    ///
    /// let mut engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push_constant("x", 42_i64);   // 'x' is a constant
    ///
    /// // Compile a script to an AST and store it for later evaluation.
    /// // Notice that a PathBuf is required which can easily be constructed from a string.
    /// let ast = Compiler::new(&engine).compile_file_with_scope(&scope, "script.rs".into())?;
    ///
    /// let result = engine.eval_ast::<i64>(&ast)?;
    /// # }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the file's read failure or its compile failure.
    pub fn compile_file_with_scope(
        &self,
        scope: &Scope,
        path: PathBuf,
    ) -> Result<AST, eval::Error> {
        let contents = files::read(&path)?;
        let mut ast = self.compile_scripts_named(scope, [contents], &path.to_string_lossy())?;
        ast.set_source(path.to_string_lossy().as_ref());
        Ok(ast)
    }

    #[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
    /// Evaluate a script file, returning the result value or an error.
    ///
    /// Not available under `WASM`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// // Notice that a PathBuf is required which can easily be constructed from a string.
    /// let result = Compiler::new(&engine).eval_file::<i64>("script.rs".into())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the file's read failure, its compile failure or its run's failure.
    pub fn eval_file<T: Variant + Clone>(&self, path: PathBuf) -> Result<T, eval::Error> {
        let contents = files::read(path)?;
        self.eval::<T>(&contents)
    }

    #[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
    /// Evaluate a script file with own scope, returning the result value or an error.
    ///
    /// Not available under `WASM`.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope};
    ///
    /// let engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push("x", 42_i64);
    ///
    /// // Notice that a PathBuf is required which can easily be constructed from a string.
    /// let result = Compiler::new(&engine).eval_file_with_scope::<i64>(&mut scope, "script.rs".into())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the file's read failure, its compile failure or its run's failure.
    pub fn eval_file_with_scope<T: Variant + Clone>(
        &self,
        scope: &mut Scope,
        path: PathBuf,
    ) -> Result<T, eval::Error> {
        let contents = files::read(path)?;
        self.eval_with_scope(scope, &contents)
    }

    #[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
    /// Evaluate a file.
    ///
    /// Not available under `WASM`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::Engine;
    ///
    /// let engine = Engine::new();
    ///
    /// // Notice that a PathBuf is required which can easily be constructed from a string.
    /// Compiler::new(&engine).run_file("script.rs".into())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the file's read failure, its compile failure or its run's failure.
    pub fn run_file(&self, path: PathBuf) -> Result<(), eval::Error> {
        let contents = files::read(path)?;
        self.run(&contents)
    }

    #[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
    /// Evaluate a file with own scope.
    ///
    /// Not available under `WASM`.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][rawr_runtime::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr_runtime::{Engine, Scope};
    ///
    /// let engine = Engine::new();
    ///
    /// // Create initialized scope
    /// let mut scope = Scope::new();
    /// scope.push("x", 42_i64);
    ///
    /// // Notice that a PathBuf is required which can easily be constructed from a string.
    /// Compiler::new(&engine).run_file_with_scope(&mut scope, "script.rs".into())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the file's read failure, its compile failure or its run's failure.
    pub fn run_file_with_scope(&self, scope: &mut Scope, path: PathBuf) -> Result<(), eval::Error> {
        let contents = files::read(path)?;
        self.run_with_scope(scope, &contents)
    }

    /// Compile scripts whose error, if any, prints as rustc prints it, with
    /// `identity` naming the source.
    fn compile_scripts_named<S: AsRef<str>>(
        &self,
        scope: &Scope,
        scripts: impl AsRef<[S]>,
        identity: &str,
    ) -> Result<AST, compile::Error> {
        let compiled = self.compile_scripts_with_scope_raw(
            Some(scope),
            &scripts,
            self.engine.optimization_level(),
        );

        compiled.map_err(|error| {
            let text: String = scripts.as_ref().iter().map(AsRef::as_ref).collect();
            error.rendered(identity, &text)
        })
    }

    /// Compile one script into its hosted [`AST`] and the typed signatures
    /// of its free functions, for [`Script`](crate::Script). An error prints
    /// as rustc prints it, with `identity` naming the source.
    pub(crate) fn compile_script(
        &self,
        text: &str,
        identity: &str,
    ) -> Result<(AST, crate::program::signatures::Signatures), compile::Error> {
        self.compile_executable_scripts_with_scope_raw(
            None,
            [text],
            None,
            self.engine.optimization_level(),
        )
        .map(|executable| {
            self.engine.freeze_exports(executable.host_dependencies());
            let positions = executable.positions();
            let (mut ast, signatures) = executable.into_hosted_parts();
            crate::resolve::lower_nominal::relocate(&mut ast, &mut |position| {
                positions.located(position)
            });
            (ast, signatures)
        })
        .map_err(|error| error.rendered(identity, text))
    }

    fn compile_executable_scripts_with_scope_raw<S: AsRef<str>>(
        &self,
        scope: Option<&Scope>,
        scripts: impl AsRef<[S]>,
        evidence: Option<rawr_runtime::diagnostic::Source>,
        optimization_level: rawr_runtime::OptimizationLevel,
    ) -> Result<crate::program::Executable, compile::Error> {
        let source = scripts
            .as_ref()
            .iter()
            .fold(String::new(), |mut source, script| {
                source.push_str(script.as_ref());
                source
            });
        // A script is a source outside any Cargo package.
        let features = crate::project::cargo::outside_package();
        let unit = self.engine.parse_unit_with(&source, &features)?;
        let identity = evidence
            .as_ref()
            .map_or("<script>", rawr_runtime::diagnostic::Source::identity);
        crate::package::compile::one_file(
            self.engine,
            (unit, &features),
            (identity, &source),
            (scope, optimization_level),
        )
    }

    /// Refuse a script that is not one expression: a statement ends with
    /// `;` or starts with `let`, as rustc reports where it wants an
    /// expression.
    fn expression_only(&self, script: &str) -> ParseResult<()> {
        let scripts = [script];
        let (stream, _) = self.engine.lex(&scripts);
        let mut depth = 0_usize;
        let mut first = true;
        for (token, position) in stream {
            let statement = match token {
                Token::EOF => break,
                Token::LeftParen | Token::LeftBracket | Token::LeftBrace | Token::MapStart => {
                    depth += 1;
                    None
                }
                Token::RightParen | Token::RightBracket | Token::RightBrace => {
                    depth = depth.saturating_sub(1);
                    None
                }
                Token::SemiColon if depth == 0 => Some("found `;`".to_owned()),
                Token::Let if first => Some("found `let` statement".to_owned()),
                // An item is not an expression: `fn f() {}`, `const X: i64 = 1;`.
                Token::Fn | Token::Const | Token::Reserved(_) | Token::Identifier(_)
                    if first && starts_item(&token) =>
                {
                    Some(format!(
                        "found {}",
                        rawr_runtime::parser::item::found(&token)
                    ))
                }
                _ => None,
            };
            first = false;
            if let Some(found) = statement {
                return Err(rawr_runtime::parser::item::unexpected(
                    format!("expected expression, {found}"),
                    "expected expression",
                    None,
                    &token,
                    position,
                ));
            }
        }
        Ok(())
    }

    /// Compile one immutable runner snapshot without consulting live files.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    pub fn compile_package_snapshot(
        &self,
        snapshot: &crate::package::snapshot::Snapshot,
    ) -> Result<AST, crate::package::Error> {
        crate::package::compile::snapshot(*self, snapshot)
    }

    /// Compile one immutable snapshot as a run compiles it, with the
    /// [`crate::program::Positions`] that place its steps in its files: a runner
    /// lowers it against its retained native surface and refuses a use its
    /// carrier doesn't cover where the use is written, and a program with
    /// no dependencies compiles as `rawr run` compiles it. A source whose
    /// text `parses` holds the parse of is read from it, and nothing the
    /// compile does is kept.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    pub fn compile_package_snapshot_with_positions(
        &self,
        snapshot: &crate::package::snapshot::Snapshot,
        parses: Option<&crate::package::Parses>,
    ) -> Result<(AST, crate::program::Positions), crate::package::Error> {
        crate::package::compile::snapshot_with_positions(*self, snapshot, parses)
    }

    /// Compile one immutable snapshot as `rawr run` compiles a program with
    /// no dependencies, with the [`crate::program::Positions`] that place its
    /// steps in its files. A source whose text `parses` holds the parse of
    /// is read from it, and nothing the compile does is kept.
    #[cfg(not(feature = "rust-import"))]
    #[doc(hidden)]
    pub fn compile_package_snapshot_with_positions(
        &self,
        snapshot: &crate::package::snapshot::Snapshot,
        parses: Option<&crate::package::Parses>,
    ) -> Result<(AST, crate::program::Positions), crate::package::Error> {
        let mut answers = crate::project::cargo::Answers::new();
        match parses {
            Some(parses) => crate::package::Graph::load_snapshot_reading(
                self.engine,
                snapshot,
                parses,
                &mut answers,
            ),
            None => crate::package::Graph::load_snapshot(self.engine, snapshot, &mut answers),
        }
        .and_then(|graph| self.compile_package_with_positions(graph))
        .map(|(ast, _, positions)| (ast, positions))
    }

    /// A reload generation of any program, a plain one (no application or
    /// previews, a `main` run once) included, retaining the same program for
    /// top-level evaluation before the generation is bound. A compile lent
    /// `cache`, a runner's, reads what earlier compiles kept there and
    /// keeps its own work there.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    pub fn compile_package_snapshot_generation_with_top_level(
        &self,
        snapshot: &crate::package::snapshot::Snapshot,
        cache: Option<&mut crate::package::import::resident::Cache>,
    ) -> Result<(crate::reload::Candidate, AST), crate::package::Error> {
        crate::package::compile::snapshot_generation_plain(*self, snapshot, cache)
            .map(crate::reload::Candidate::with_top_level)
    }

    /// Compile one discovered static package graph into an executable bundle.
    /// What Cargo answers is kept in `answers`.
    pub fn compile_package_executable(
        &self,
        target: &crate::project::Target,
        answers: &mut crate::project::cargo::Answers,
    ) -> Result<crate::program::Executable, crate::package::Error> {
        crate::package::compile::executable(self.engine, target, answers)
    }

    /// Compile one loaded package graph to run as a program: its [`AST`]
    /// (the top level), and the script name of the entry package's
    /// `fn main`, when it has one, to call after it.
    pub fn compile_package(
        &self,
        graph: crate::package::Graph,
    ) -> Result<(AST, Option<rawr_runtime::ImmutableString>), crate::package::Error> {
        self.compile_package_with_positions(graph)
            .map(|(ast, main, _)| (ast, main))
    }

    /// [`Compiler::compile_package`], with the [`crate::program::Positions`] that map
    /// a runtime error's position back to the entry source.
    #[doc(hidden)]
    pub fn compile_package_with_positions(
        &self,
        graph: crate::package::Graph,
    ) -> Result<
        (
            AST,
            Option<rawr_runtime::ImmutableString>,
            crate::program::Positions,
        ),
        crate::package::Error,
    > {
        let (executable, ..) =
            crate::package::compile::executable_from_graph(self.engine, graph, false)?;
        let main = executable
            .items()
            .find(|item| {
                let key = item.key();
                item.kind() == rawr_runtime::item::Kind::Function
                    && key.package() == executable.package()
                    && key.modules().is_empty()
                    && key.name() == "main"
            })
            .map(|item| rawr_runtime::naming::private_function_name(item.key()));
        let (ast, positions) = executable.into_ast_with_positions();
        Ok((ast, main, positions))
    }

    /// Compile one loaded package graph for its tests, as `rustc --test`
    /// builds a crate: its [`AST`] (the top level), its `#[test]`
    /// functions sorted by name, as libtest runs them, and the
    /// [`crate::program::Positions`] that map a runtime error's position back to
    /// its source. The engine builds with `cfg(test)` holding when it was
    /// [set to](Engine::set_test) and loaded the graph so.
    #[doc(hidden)]
    pub fn compile_package_tests(
        &self,
        graph: crate::package::Graph,
    ) -> Result<(AST, Box<[crate::package::Test]>, crate::program::Positions), crate::package::Error>
    {
        let declared = crate::package::test::Declared::of(&graph);
        let (executable, ..) =
            crate::package::compile::executable_from_graph(self.engine, graph, false)?;
        let tests = crate::package::test::Declared::compiled_in(declared, &executable);
        let (ast, positions) = executable.into_ast_with_positions();
        Ok((ast, tests, positions))
    }
}

/// Evaluate a string as a script, returning the result value or an error.
///
/// # Example
///
/// ```
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// let result: i64 = rawr_runtime::eval("40 + 2")?;
///
/// assert_eq!(result, 42);
/// # Ok(())
/// # }
/// ```
#[inline(always)]
pub fn eval<T: Variant + Clone>(script: &str) -> Result<T, eval::Error> {
    Compiler::new(&Engine::new()).eval(script)
}

/// Evaluate a string as a script.
///
/// # Example
///
/// ```
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// rawr::run(r#"println!("{}", 40 + 2);"#)?;
/// # Ok(())
/// # }
/// ```
#[inline(always)]
pub fn run(script: &str) -> Result<(), eval::Error> {
    Compiler::new(&Engine::new()).run(script)
}

/// Whether `token` starts an item, which is not an expression.
fn starts_item(token: &Token) -> bool {
    match token {
        Token::Fn | Token::Const => true,
        Token::Reserved(word) | Token::Identifier(word) => matches!(
            word.as_str(),
            "struct" | "enum" | "impl" | "trait" | "use" | "mod" | "static" | "type" | "pub"
        ),
        _ => false,
    }
}
