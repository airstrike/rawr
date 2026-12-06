//! Module that defines the public evaluation API of [`Engine`].

use crate::eval::Caches;
use crate::{Engine, RawrResultOf, Scope, AST};

impl Engine {
    /// Evaluate an [`AST`].
    #[inline(always)]
    pub fn run_ast(&self, ast: &AST) -> RawrResultOf<()> {
        self.run_ast_with_scope(&mut Scope::new(), ast)
    }
    /// Evaluate an [`AST`] with own scope.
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
