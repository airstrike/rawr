//! Module that defines the public compilation API of [`Engine`].

use crate::parser::{ParseResult, ParseState};
use crate::{program, Engine, Scope, Shared, AST};

impl Engine {
    /// Compile one immutable runner snapshot without consulting live files.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    pub fn compile_package_snapshot(
        &self,
        snapshot: &crate::package::snapshot::Snapshot,
    ) -> Result<AST, crate::package::Error> {
        crate::package::compile::snapshot(self, snapshot)
    }

    /// Compile one immutable snapshot as a run compiles it, with the
    /// [`program::Positions`] that place its steps in its files: a runner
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
    ) -> Result<(AST, program::Positions), crate::package::Error> {
        crate::package::compile::snapshot_with_positions(self, snapshot, parses)
    }

    /// Compile one immutable snapshot as `rawr run` compiles a program with
    /// no dependencies, with the [`program::Positions`] that place its
    /// steps in its files. A source whose text `parses` holds the parse of
    /// is read from it, and nothing the compile does is kept.
    #[cfg(not(feature = "rust-import"))]
    #[doc(hidden)]
    pub fn compile_package_snapshot_with_positions(
        &self,
        snapshot: &crate::package::snapshot::Snapshot,
        parses: Option<&crate::package::Parses>,
    ) -> Result<(AST, program::Positions), crate::package::Error> {
        let mut answers = crate::project::cargo::Answers::new();
        match parses {
            Some(parses) => {
                crate::package::Graph::load_snapshot_reading(self, snapshot, parses, &mut answers)
            }
            None => crate::package::Graph::load_snapshot(self, snapshot, &mut answers),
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
        crate::package::compile::snapshot_generation_plain(self, snapshot, cache)
            .map(crate::reload::Candidate::with_top_level)
    }

    /// Compile one discovered static package graph into an executable bundle.
    /// What Cargo answers is kept in `answers`.
    pub fn compile_package_executable(
        &self,
        target: &crate::project::Target,
        answers: &mut crate::project::cargo::Answers,
    ) -> Result<program::Executable, crate::package::Error> {
        crate::package::compile::executable(self, target, answers)
    }

    /// Compile one loaded package graph to run as a program: its [`AST`]
    /// (the top level), and the script name of the entry package's
    /// `fn main`, when it has one, to call after it.
    pub fn compile_package(
        &self,
        graph: crate::package::Graph,
    ) -> Result<(AST, Option<crate::ImmutableString>), crate::package::Error> {
        self.compile_package_with_positions(graph)
            .map(|(ast, main, _)| (ast, main))
    }

    /// [`Engine::compile_package`], with the [`program::Positions`] that map
    /// a runtime error's position back to the entry source.
    #[doc(hidden)]
    pub fn compile_package_with_positions(
        &self,
        graph: crate::package::Graph,
    ) -> Result<(AST, Option<crate::ImmutableString>, program::Positions), crate::package::Error>
    {
        let (executable, ..) = crate::package::compile::executable_from_graph(self, graph, false)?;
        let main = executable
            .items()
            .find(|item| {
                let key = item.key();
                item.kind() == crate::item::Kind::Function
                    && key.package() == executable.package()
                    && key.modules().is_empty()
                    && key.name() == "main"
            })
            .map(|item| crate::naming::private_function_name(item.key()));
        let (ast, positions) = executable.into_ast_with_positions();
        Ok((ast, main, positions))
    }

    /// Compile one loaded package graph for its tests, as `rustc --test`
    /// builds a crate: its [`AST`] (the top level), its `#[test]`
    /// functions sorted by name, as libtest runs them, and the
    /// [`program::Positions`] that map a runtime error's position back to
    /// its source. The engine builds with `cfg(test)` holding when it was
    /// [set to](Engine::set_test) and loaded the graph so.
    #[doc(hidden)]
    pub fn compile_package_tests(
        &self,
        graph: crate::package::Graph,
    ) -> Result<(AST, Box<[crate::package::Test]>, program::Positions), crate::package::Error> {
        let declared = crate::package::test::Declared::of(&graph);
        let (executable, ..) = crate::package::compile::executable_from_graph(self, graph, false)?;
        let tests = crate::package::test::Declared::compiled_in(declared, &executable);
        let (ast, positions) = executable.into_ast_with_positions();
        Ok((ast, tests, positions))
    }

    /// Bind one intact executable bundle to the exact host engine that compiled it.
    ///
    /// The authority adopts the executable's existing generation. The bundle
    /// is consumed as a whole; callers cannot replace its stable metadata,
    /// AST, or compiler-support section independently.
    #[must_use = "authorization failures must be handled"]
    pub fn authorize(
        self: &Shared<Self>,
        executable: program::Executable,
    ) -> Result<program::Authority, program::Error> {
        program::Authority::new(self.clone(), executable)
    }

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
