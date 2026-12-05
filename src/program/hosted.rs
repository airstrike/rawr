//! What a program compiled by [`Compiler::compile`](crate::package::Compiler::compile)
//! needs from its engine's exported items (D43 as D494 item 15 scopes it to
//! embedders).
//!
//! The program is its own generation. On its first evaluation it is bound
//! against its exact facade dependencies: an engine of another origin, a
//! missing facade, a changed fingerprint or a missing binding fails before
//! any callback runs. Later evaluations reuse the binding.

use crate::future::facade;
use crate::host;
use crate::{EvalAltResult, Position, Shared};

type OnceCell<T> = once_cell::sync::OnceCell<T>;

/// A compiled program's exact host requirements and, once evaluated, its
/// bound runtime generation.
pub(crate) struct Hosted {
    origin: super::origin::Origin,
    dependencies: Box<[host::facade::Dependency]>,
    requirements: Box<[host::runtime::Requirement]>,
    projections: Box<[host::projection::Site]>,
    bound: OnceCell<Shared<host::runtime::Registry>>,
}

impl Hosted {
    pub(crate) fn new(
        origin: super::origin::Origin,
        dependencies: Box<[host::facade::Dependency]>,
        requirements: Box<[host::runtime::Requirement]>,
        projections: Box<[host::projection::Site]>,
    ) -> Self {
        Self {
            origin,
            dependencies,
            requirements,
            projections,
            bound: OnceCell::new(),
        }
    }

    /// Whether `registry` binds each of this program's facades,
    /// requirements and projections: the check its first evaluation makes
    /// before any callback runs, and code a debugger evaluates makes
    /// against the paused generation's registry.
    pub(crate) fn validate(
        &self,
        registry: &host::runtime::Registry,
    ) -> Result<(), host::runtime::Error> {
        registry.validate(&self.dependencies, &self.requirements, &self.projections)
    }

    /// This program's runtime generation of `engine`'s registry, bound on
    /// first use. An engine that exports nothing binds a program that names
    /// only std's types and the core's future to a registry of its own
    /// (`std_facade`, `future::facade`). `None` when the program names
    /// anything else, which leaves each host call to report its missing
    /// binding.
    pub(crate) fn bind(
        &self,
        engine: &crate::Engine,
    ) -> Result<Option<Shared<host::runtime::Registry>>, Box<EvalAltResult>> {
        let failed = |error: &dyn std::fmt::Display| -> Box<EvalAltResult> {
            EvalAltResult::ErrorRuntime(error.to_string().into(), Position::NONE).into()
        };
        let validate = |registry: &host::runtime::Registry| {
            self.validate(registry).map_err(|error| failed(&error))
        };
        let Some(registry) = engine.host_runtime.as_ref() else {
            let names = |root: &str| {
                self.dependencies
                    .iter()
                    .any(|dependency| dependency.root() == root)
            };
            if self.dependencies.iter().any(|dependency| {
                ![crate::std_facade::ROOT, facade::ROOT].contains(&dependency.root())
            }) {
                return Ok(None);
            }
            // Every build's std facade and core future are the same, so any
            // engine's program binds to them.
            let bound = self.bound.get_or_try_init(|| {
                let mut registry = host::runtime::Registry::new();
                if names(facade::ROOT) {
                    let runtime = facade::runtime().map_err(|error| failed(&error))?;
                    registry.install(runtime).map_err(|error| failed(&error))?;
                }
                validate(&registry)?;
                Ok::<_, Box<EvalAltResult>>(Shared::new(registry))
            })?;
            return Ok(Some(bound.clone()));
        };
        if engine.origin() != self.origin {
            return Err(EvalAltResult::ErrorRuntime(
                "this program was compiled by another engine; compile it with the engine that runs it"
                    .into(),
                Position::NONE,
            )
            .into());
        }
        let bound = self.bound.get_or_try_init(|| {
            validate(registry)?;
            Ok::<_, Box<EvalAltResult>>(Shared::new(registry.next_generation()))
        })?;
        Ok(Some(bound.clone()))
    }
}

impl crate::Engine {
    /// Freeze the exports when a compiled program depends on one of them.
    pub(crate) fn freeze_exports(&self, dependencies: &[host::facade::Dependency]) {
        if let Some(registry) = &self.host_runtime
            && dependencies.iter().any(|dependency| {
                dependency.root() != crate::std_facade::ROOT && registry.contains(dependency.root())
            })
        {
            self.exports_frozen
                .store(true, core::sync::atomic::Ordering::Release);
        }
    }

    /// Bind `ast`'s exported items for one evaluation, unless the caller
    /// bound a runtime already (an application launch).
    pub(crate) fn bind_exports(
        &self,
        ast: &crate::AST,
        global: &mut crate::eval::GlobalRuntimeState,
    ) -> Result<(), Box<EvalAltResult>> {
        if global.host_runtime.is_none()
            && let Some(hosted) = ast.host()
        {
            global.host_runtime = hosted.bind(self)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for Hosted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hosted")
            .field("dependencies", &self.dependencies)
            .finish_non_exhaustive()
    }
}
