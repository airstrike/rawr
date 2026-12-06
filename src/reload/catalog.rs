//! One intact executable awaiting its native runtime binding.

use rawr_runtime::{host, program};
use std::fmt;

/// One intact executable with the native boundary it needs.
pub(crate) struct Catalog {
    executable: crate::program::Executable,
    dependencies: Box<[host::facade::Dependency]>,
    projections: Box<[host::projection::Site]>,
}

// A candidate is made only by a rust-import build.
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
impl Catalog {
    /// A generation of any program, a plain one (a `main` run once) included.
    pub(crate) fn from_executable(executable: crate::program::Executable) -> Self {
        let dependencies = executable.host_dependencies().into();
        let mut projections = executable.projection_requirements().to_vec();
        projections.sort();
        projections.dedup();
        Self {
            executable,
            dependencies,
            projections: projections.into_boxed_slice(),
        }
    }

    /// This catalog's program as a refusal reads it, of `facts`.
    #[cfg(feature = "rust-import")]
    pub(crate) fn next<'a>(
        &'a self,
        facts: rawr_runtime::island::Facts<'a>,
    ) -> rawr_runtime::island::Next<'a> {
        let executable = &self.executable;
        rawr_runtime::island::Next::new(facts, executable.ast(), executable.items())
            .with_machines(executable.machines())
            .with_asynchronous(executable.asynchronous())
    }

    /// Return the immutable executable generation owned by this catalog.
    pub(crate) const fn generation(&self) -> program::GenerationId {
        self.executable.generation()
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn top_level_ast(&self) -> rawr_runtime::AST {
        self.executable.ast().clone()
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn retain_imported(
        &self,
        receipt: crate::package::import::runner::account::support::Completed,
    ) {
        receipt.require(self.executable.kept());
    }

    /// Authorize the executable against the engine that compiled it and
    /// bind it to exact native facade implementations.
    pub(crate) fn bind(
        self,
        engine: &rawr_runtime::Shared<rawr_runtime::Engine>,
        runtime: host::runtime::Registry,
    ) -> Result<super::bound::BoundCatalog, super::installation::Error> {
        let authority = crate::program::Authority::new(engine, self.executable)
            .map_err(super::installation::Error::Origin)?;
        runtime
            .validate(
                &self.dependencies,
                authority.runtime_requirements(),
                &self.projections,
            )
            .map_err(super::installation::Error::Runtime)?;
        Ok(super::bound::BoundCatalog::new(
            authority,
            rawr_runtime::Shared::new(runtime),
        ))
    }
}

impl fmt::Debug for Catalog {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Catalog")
            .field("executable", &"<private>")
            .finish()
    }
}

#[cfg(all(test, feature = "rust-import"))]
mod top_level_tests {
    #[test]
    fn retained_ast_preserves_statements_without_evaluating_them() {
        let engine = rawr_runtime::Engine::new();
        let executable = crate::package::Compiler::new(&engine)
            .compile_executable("fn answer() -> i64 { 42 } panic!(\"top-level sentinel\");")
            .unwrap();
        let ordinary = executable.ast().clone();
        let catalog = super::Catalog::from_executable(executable);
        let ast = catalog.top_level_ast();
        assert_eq!(
            ast.iter_functions().count(),
            ordinary.iter_functions().count()
        );
        for retained in [&ast, &ordinary] {
            let error = engine
                .eval_ast::<rawr_runtime::Dynamic>(retained)
                .unwrap_err();
            assert!(error.to_string().contains("top-level sentinel"), "{error}");
        }
    }
}
