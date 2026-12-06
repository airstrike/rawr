//! The compile API: compiling source for an [`Engine`] and running it.

#[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
use std::path::PathBuf;

#[cfg(any(not(target_family = "wasm"), not(target_os = "unknown")))]
use crate::api::files;

use crate::package::eval;
use crate::parser::ParseResult;
use crate::resolve::compile;
use crate::tokenizer::Token;
use crate::types::dynamic::Variant;
use crate::{diagnostic, parse, program, Engine, Scope, AST};

/// Compiles source for an [`Engine`], whose host types, functions and
/// options it compiles against, and runs what it compiled there.
///
/// ```
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// use rawr::package::Compiler;
/// use rawr::Engine;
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
}

impl<'engine> Compiler<'engine> {
    /// A compiler for `engine`.
    #[must_use]
    pub const fn new(engine: &'engine Engine) -> Self {
        Self { engine }
    }

    /// The engine this compiler compiles for.
    #[must_use]
    pub const fn engine(&self) -> &'engine Engine {
        self.engine
    }

    /// Compile `scripts`, joined, at `optimization_level`, its constants
    /// propagated from `scope`, with an error that keeps no report.
    pub(crate) fn compile_scripts_with_scope_raw<S: AsRef<str>>(
        &self,
        scope: Option<&Scope>,
        scripts: impl AsRef<[S]>,
        optimization_level: crate::OptimizationLevel,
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
    /// use rawr::Engine;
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
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions. This allows functions
    /// to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// # {
    /// use rawr::package::Compiler;
    /// use rawr::{Engine, Scope, OptimizationLevel};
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
    /// [`OptimizationLevel::Full`][crate::OptimizationLevel::Full].
    ///
    /// ## Note
    ///
    /// All strings are simply parsed one after another with nothing inserted in between, not even a
    /// newline or space.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions. This allows functions
    /// to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// # {
    /// use rawr::package::Compiler;
    /// use rawr::{Engine, Scope, OptimizationLevel};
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
    /// use rawr::Engine;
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
    /// use rawr::{Engine, Scope, OptimizationLevel};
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
    /// [`crate::layer::Facts::of_unit`]) compiles the same parse.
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
            unit,
            (source.identity(), source.text()),
            (Some(&Scope::new()), self.engine.optimization_level()),
        )
        .map(program::Executable::into_hosted_ast)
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
            unit,
            (source.identity(), source.text()),
            (Some(&Scope::new()), self.engine.optimization_level()),
        )
        .map(program::Executable::into_ast_with_positions)
    }

    /// Evaluate a string as a script, returning the result value or an error.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr::Engine;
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
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr::{Engine, Scope};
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
    /// use rawr::Engine;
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
    /// use rawr::{Engine, Scope};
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
    /// use rawr::Engine;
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
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr::{Engine, Scope};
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
    /// use rawr::Engine;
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
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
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
    /// use rawr::{Engine, Scope, OptimizationLevel};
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
    /// use rawr::Engine;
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
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr::{Engine, Scope};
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
    /// use rawr::Engine;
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
    /// If not [`OptimizationLevel::None`][crate::OptimizationLevel::None], constants defined within
    /// the scope are propagated throughout the script _including_ functions.
    ///
    /// This allows functions to be optimized based on dynamic global constants.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # fn main() -> Result<(), rawr::package::eval::Error> {
    /// use rawr::package::Compiler;
    /// use rawr::{Engine, Scope};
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
    ) -> Result<(AST, program::signatures::Signatures), compile::Error> {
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
        evidence: Option<crate::diagnostic::Source>,
        optimization_level: crate::OptimizationLevel,
    ) -> Result<program::Executable, compile::Error> {
        let source = scripts
            .as_ref()
            .iter()
            .fold(String::new(), |mut source, script| {
                source.push_str(script.as_ref());
                source
            });
        let unit = self.engine.parse_unit(&source)?;
        let identity = evidence
            .as_ref()
            .map_or("<script>", crate::diagnostic::Source::identity);
        crate::package::compile::one_file(
            self.engine,
            unit,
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
                    Some(format!("found {}", crate::parser::item::found(&token)))
                }
                _ => None,
            };
            first = false;
            if let Some(found) = statement {
                return Err(crate::parser::item::unexpected(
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
