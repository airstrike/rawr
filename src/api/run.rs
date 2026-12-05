//! Module that defines the public evaluation API of [`Engine`].

use crate::eval::Caches;
use crate::package::{eval, Compiler};
use crate::{Engine, RawrResultOf, Scope, AST};

impl Engine {
    /// The body of [`Compiler::run`](crate::package::Compiler::run).
    #[inline(always)]
    pub(crate) fn run(&self, script: &str) -> Result<(), eval::Error> {
        self.run_with_scope(&mut Scope::new(), script)
    }
    /// The body of [`Compiler::run_with_scope`](crate::package::Compiler::run_with_scope).
    #[inline]
    pub(crate) fn run_with_scope(
        &self,
        scope: &mut Scope,
        script: &str,
    ) -> Result<(), eval::Error> {
        let ast =
            self.compile_scripts_with_scope_raw(Some(scope), [script], self.optimization_level())?;
        Ok(self.run_ast_with_scope(scope, &ast)?)
    }
    /// Evaluate an [`AST`].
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
    /// let ast = Compiler::new(&engine).compile(r#"println!("{}", 40 + 2);"#)?;
    ///
    /// // Evaluate it
    /// engine.run_ast(&ast)?;
    /// # Ok(())
    /// # }
    /// ```
    #[inline(always)]
    pub fn run_ast(&self, ast: &AST) -> RawrResultOf<()> {
        self.run_ast_with_scope(&mut Scope::new(), ast)
    }
    /// Evaluate an [`AST`] with own scope.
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
    /// // Compile a script to an AST and store it for later evaluation
    /// let ast = Compiler::new(&engine).compile_with_scope(&scope, "x += 2; x")?;
    ///
    /// // Evaluate it
    /// engine.run_ast_with_scope(&mut scope, &ast)?;
    ///
    /// // The variable in the scope is modified
    /// assert_eq!(scope.get_value::<i64>("x").expect("variable x should exist"), 42);
    /// # Ok(())
    /// # }
    /// ```
    #[inline]
    pub fn run_ast_with_scope(&self, scope: &mut Scope, ast: &AST) -> RawrResultOf<()> {
        let caches = &mut Caches::new();
        let global = &mut self.new_global_runtime_state();
        self.bind_exports(ast, global)?;
        global.source = ast.source_raw().cloned();

        global.lib.push(ast.shared_lib().clone());
        global.lib.push(ast.shared_support().clone());

        let _ = self.eval_global_statements(global, caches, scope, ast.statements(), true)?;

        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            global.debugger_mut().status = crate::eval::DebuggerStatus::Terminate;
            let node = &crate::ast::Stmt::Noop(crate::Position::NONE);
            self.dbg(global, caches, scope, None, node)?;
        }

        Ok(())
    }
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
