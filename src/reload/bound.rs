//! Execution through exact launch-bound authority.

use rawr_runtime::{host, program, Shared};
#[cfg(feature = "rust-import")]
use rawr_runtime::{item, Dynamic};
use std::fmt;

/// A catalog whose complete native runtime boundary is proven.
pub struct BoundCatalog {
    authority: crate::program::Authority,
    runtime: Shared<host::runtime::Registry>,
}

impl BoundCatalog {
    pub(crate) fn new(
        authority: crate::program::Authority,
        runtime: Shared<host::runtime::Registry>,
    ) -> Self {
        Self { authority, runtime }
    }

    /// Call the root package's `fn main` once. `None` when the package has
    /// no `main`.
    #[doc(hidden)]
    pub fn invoke_main(&self) -> Option<Result<rawr_runtime::Dynamic, program::Error>> {
        self.invoke_root("main", &mut [])
    }

    /// Call the root package's function `name` with `args`, from its
    /// crate root. `None` when the package has no such function. A `&mut`
    /// parameter the call changes is changed in `args`.
    #[doc(hidden)]
    pub fn invoke_root(
        &self,
        name: &str,
        args: &mut [rawr_runtime::Dynamic],
    ) -> Option<Result<rawr_runtime::Dynamic, program::Error>> {
        let package = self.authority.package();
        let function = self.authority.items().find(|item| {
            let key = item.key();
            item.kind() == rawr_runtime::item::Kind::Function
                && key.package() == package
                && key.modules().is_empty()
                && key.name() == name
        })?;
        Some(
            self.authority
                .invoke_bound(function, args, self.runtime.clone()),
        )
    }

    /// The program, for its top level's evaluation.
    #[cfg(feature = "rust-import")]
    pub(crate) const fn authority(&self) -> &crate::program::Authority {
        &self.authority
    }

    /// Return the immutable generation.
    #[must_use]
    pub fn generation(&self) -> program::GenerationId {
        self.authority.generation()
    }

    /// The runtime the program's witnesses are issued by.
    #[cfg(feature = "rust-import")]
    pub(crate) const fn runtime(&self) -> &Shared<host::runtime::Registry> {
        &self.runtime
    }
}

#[cfg(feature = "rust-import")]
impl program::Bound for BoundCatalog {
    fn generation(&self) -> program::GenerationId {
        self.authority.generation()
    }

    fn package(&self) -> &str {
        self.authority.package()
    }

    fn model(&self) -> &program::model::Model {
        self.authority.model()
    }

    fn schemas(&self) -> &program::schema::Manifest {
        self.authority.schemas()
    }

    fn items(&self) -> Box<dyn ExactSizeIterator<Item = &item::Value> + '_> {
        Box::new(self.authority.items())
    }

    fn runtime(&self) -> &Shared<host::runtime::Registry> {
        &self.runtime
    }

    fn libraries(&self) -> [&rawr_runtime::SharedModule; 2] {
        self.authority.libraries()
    }

    fn kept_statics(&self) -> std::collections::BTreeSet<rawr_runtime::ImmutableString> {
        self.authority.kept_statics()
    }

    fn machine_body(&self, key: &item::Key) -> Option<u64> {
        self.authority.machine_body(key)
    }

    fn in_async_fn(&self, step: &item::Key) -> bool {
        self.authority.in_async_fn(step)
    }

    fn rebind(&self, retained: &item::Value) -> Result<item::Value, program::Error> {
        self.authority.rebind(retained)
    }

    fn invoke(
        &self,
        item: &item::Value,
        arguments: &mut [Dynamic],
    ) -> Result<Dynamic, program::Error> {
        self.authority
            .invoke_bound(item, arguments, self.runtime.clone())
    }

    fn next_item(
        &self,
        value: &mut Dynamic,
    ) -> Result<Option<Dynamic>, Box<rawr_runtime::EvalAltResult>> {
        self.authority.next_item(value, self.runtime.clone())
    }
}

impl fmt::Debug for BoundCatalog {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BoundCatalog")
            .field("generation", &self.generation())
            .finish_non_exhaustive()
    }
}
