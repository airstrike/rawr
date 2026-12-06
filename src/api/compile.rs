//! Module that defines the public compilation API of [`Engine`].

use crate::parser::{ParseResult, ParseState};
use crate::{Engine, Scope, AST};

impl Engine {
    /// Parse the lowered program text the evaluator runs. Only text the
    /// compiler generated reaches this parser; user input is checked as Rust.
    pub(crate) fn compile_legacy_script_with_scope_raw(
        &self,
        scope: Option<&Scope>,
        script: &str,
        optimization_level: crate::OptimizationLevel,
    ) -> ParseResult<AST> {
        let scripts = [script];
        let (stream, tc) = self.lex(&scripts);

        let input = &mut stream.peekable();
        let lib = &mut <_>::default();
        let state = ParseState::new(scope, input, tc.clone(), lib);
        let mut _ast = self.parse(state, optimization_level)?;
        #[cfg(feature = "metadata")]
        {
            let global_comments = &tc.borrow().global_comments;
            _ast.doc = global_comments.into();
        }
        Ok(_ast)
    }

    /// Parse `script`, a piece of a lowered program's text that starts at
    /// `at` in it, as [`compile_legacy_script_with_scope_raw`] parses the
    /// whole: its statements and its functions' module, each at the whole
    /// text's positions (#1877).
    ///
    /// [`compile_legacy_script_with_scope_raw`]: Self::compile_legacy_script_with_scope_raw
    #[cfg(feature = "rust-import")]
    pub(crate) fn compile_legacy_piece(
        &self,
        scope: Option<&Scope>,
        script: &str,
        at: crate::Position,
        optimization_level: crate::OptimizationLevel,
    ) -> ParseResult<(crate::ast::StmtBlockContainer, crate::SharedModule)> {
        let (stream, tc) = self.lex_at(script, at);
        let input = &mut stream.peekable();
        let lib = &mut <_>::default();
        let state = ParseState::new(scope, input, tc, lib);
        self.parse_parts(state, optimization_level)
    }
}
