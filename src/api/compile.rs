//! Module that defines the public compilation API of [`Engine`].

use crate::parser::{ParseResult, ParseState};
use crate::resolve::compile;
use crate::tokenizer::Token;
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

    /// The body of [`Compiler::compile_unit`](crate::package::Compiler::compile_unit).
    pub(crate) fn compile_unit(
        &self,
        unit: crate::parse::Unit,
        source: crate::diagnostic::Source,
    ) -> Result<AST, compile::Error> {
        crate::package::compile::one_file(
            self,
            unit,
            (source.identity(), source.text()),
            (Some(&Scope::new()), self.optimization_level()),
        )
        .map(program::Executable::into_hosted_ast)
    }

    /// The body of [`Compiler::compile_unit_with_positions`](crate::package::Compiler::compile_unit_with_positions).
    pub(crate) fn compile_unit_with_positions(
        &self,
        unit: crate::parse::Unit,
        source: crate::diagnostic::Source,
    ) -> Result<(AST, program::Positions), compile::Error> {
        crate::package::compile::one_file(
            self,
            unit,
            (source.identity(), source.text()),
            (Some(&Scope::new()), self.optimization_level()),
        )
        .map(program::Executable::into_ast_with_positions)
    }

    /// The body of [`Compiler::compile_executable`](crate::package::Compiler::compile_executable).
    #[inline(always)]
    pub(crate) fn compile_executable(
        &self,
        script: impl AsRef<str>,
    ) -> Result<program::Executable, compile::Error> {
        self.compile_executable_with_scope(&Scope::new(), script)
    }

    /// The body of [`Compiler::compile_executable_with_scope`](crate::package::Compiler::compile_executable_with_scope).
    #[inline(always)]
    pub(crate) fn compile_executable_with_scope(
        &self,
        scope: &Scope,
        script: impl AsRef<str>,
    ) -> Result<program::Executable, compile::Error> {
        self.compile_executable_scripts_with_scope_raw(
            Some(scope),
            &[script],
            None,
            self.optimization_level(),
        )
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

    /// The body of [`Compiler::compile`](crate::package::Compiler::compile).
    #[inline(always)]
    pub(crate) fn compile(&self, script: impl AsRef<str>) -> Result<AST, compile::Error> {
        self.compile_with_scope(&Scope::new(), script)
    }
    /// The body of [`Compiler::compile_with_scope`](crate::package::Compiler::compile_with_scope).
    #[inline(always)]
    pub(crate) fn compile_with_scope(
        &self,
        scope: &Scope,
        script: impl AsRef<str>,
    ) -> Result<AST, compile::Error> {
        self.compile_scripts_with_scope(scope, &[script])
    }
    /// The body of [`Compiler::compile_scripts_with_scope`](crate::package::Compiler::compile_scripts_with_scope).
    #[inline(always)]
    pub(crate) fn compile_scripts_with_scope<S: AsRef<str>>(
        &self,
        scope: &Scope,
        scripts: impl AsRef<[S]>,
    ) -> Result<AST, compile::Error> {
        self.compile_scripts_named(scope, scripts, "<script>")
    }

    /// Compile scripts whose error, if any, prints as rustc prints it, with
    /// `identity` naming the source.
    pub(crate) fn compile_scripts_named<S: AsRef<str>>(
        &self,
        scope: &Scope,
        scripts: impl AsRef<[S]>,
        identity: &str,
    ) -> Result<AST, compile::Error> {
        let compiled =
            self.compile_scripts_with_scope_raw(Some(scope), &scripts, self.optimization_level());

        compiled.map_err(|error| {
            let text: String = scripts.as_ref().iter().map(AsRef::as_ref).collect();
            error.rendered(identity, &text)
        })
    }
    /// Join a list of strings and compile into an [`AST`] using own scope at a specific optimization level.
    ///
    /// ## Constants Propagation
    ///
    /// If not [`OptimizationLevel::None`][`crate::OptimizationLevel::None`], constants defined within the scope are propagated
    /// throughout the script _including_ functions. This allows functions to be optimized based on
    /// dynamic global constants.
    #[inline]
    pub(crate) fn compile_scripts_with_scope_raw<S: AsRef<str>>(
        &self,
        scope: Option<&Scope>,
        scripts: impl AsRef<[S]>,
        optimization_level: crate::OptimizationLevel,
    ) -> Result<AST, compile::Error> {
        self.compile_executable_scripts_with_scope_raw(scope, scripts, None, optimization_level)
            .map(|executable| {
                self.freeze_exports(executable.host_dependencies());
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
            self.optimization_level(),
        )
        .map(|executable| {
            self.freeze_exports(executable.host_dependencies());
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
        let unit = self.parse_unit(&source)?;
        let identity = evidence
            .as_ref()
            .map_or("<script>", crate::diagnostic::Source::identity);
        crate::package::compile::one_file(
            self,
            unit,
            (identity, &source),
            (scope, optimization_level),
        )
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
    /// The body of [`Compiler::compile_expression`](crate::package::Compiler::compile_expression).
    #[inline(always)]
    pub(crate) fn compile_expression(
        &self,
        script: impl AsRef<str>,
    ) -> Result<AST, compile::Error> {
        self.compile_expression_with_scope(&Scope::new(), script)
    }
    /// The body of [`Compiler::compile_expression_with_scope`](crate::package::Compiler::compile_expression_with_scope).
    #[inline]
    pub(crate) fn compile_expression_with_scope(
        &self,
        scope: &Scope,
        script: impl AsRef<str>,
    ) -> Result<AST, compile::Error> {
        self.expression_only(script.as_ref())?;
        self.compile_scripts_with_scope_raw(Some(scope), [script], self.optimization_level())
    }

    /// Refuse a script that is not one expression: a statement ends with
    /// `;` or starts with `let`, as rustc reports where it wants an
    /// expression.
    fn expression_only(&self, script: &str) -> ParseResult<()> {
        let scripts = [script];
        let (stream, _) = self.lex(&scripts);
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
