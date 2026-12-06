//! A held facade as the runtime reads it (`host::Source`).

use super::{outline, Held};
use crate::host;
use crate::host::source::{Group, Inside, Kind};
use crate::Shared;
use std::collections::BTreeSet;

impl host::Source for Held {
    fn root(&self) -> &host::path::Path {
        Held::root(self)
    }

    fn is_path_crate(&self) -> bool {
        Held::is_path_crate(self)
    }

    fn fingerprint(&self) -> &host::facade::Fingerprint {
        Held::fingerprint(self)
    }

    fn reexports(&self) -> &[(host::path::Path, host::path::Path)] {
        Held::reexports(self)
    }

    fn type_count(&self) -> usize {
        Held::type_count(self)
    }

    fn group_count(&self) -> usize {
        Held::group_count(self)
    }

    fn dependencies(&self) -> BTreeSet<host::facade::Dependency> {
        Held::dependencies(self)
    }

    fn type_at(&self, index: usize) -> &host::type_def::Definition {
        Held::type_at(self, index)
    }

    fn group_at(&self, index: usize) -> &Group {
        Held::group_at(self, index)
    }

    fn module(&self, path: &host::path::Path) -> bool {
        Held::module(self, path)
    }

    fn type_index(&self, path: &host::path::Path) -> Option<usize> {
        Held::type_index(self, path)
    }

    fn items(&self, path: &host::path::Path) -> Option<&[host::item::Definition]> {
        Held::items(self, path)
    }

    fn family(&self, path: &host::path::Path) -> Option<&host::family::Pending> {
        Held::family(self, path)
    }

    fn alias(
        &self,
        path: &host::path::Path,
        kinds: &dyn Fn(Kind) -> bool,
    ) -> Option<&(host::path::Path, host::path::Path)> {
        Held::alias(self, path, kinds)
    }

    fn through_alias(
        &self,
        path: &host::path::Path,
        kinds: &dyn Fn(Kind) -> bool,
    ) -> Option<host::path::Path> {
        Held::through_alias(self, path, kinds)
    }

    fn trait_header(&self, path: &host::path::Path) -> Option<&host::facade::TraitHeader> {
        Held::trait_header(self, path)
    }

    fn trait_headers(&self) -> Vec<&host::facade::TraitHeader> {
        Held::trait_headers(self)
    }

    fn impl_headers(&self, identity: &[u8; 32]) -> Vec<&host::facade::ImplHeader> {
        Held::impl_headers(self, identity)
    }

    fn derive(&self, path: &host::path::Path) -> bool {
        Held::derive(self, path)
    }

    fn identity_types(&self, identity: &host::type_def::import::Identity) -> Vec<usize> {
        Held::identity_types(self, identity)
    }

    fn type_path(&self, index: usize) -> host::path::Path {
        Held::type_path(self, index)
    }

    fn type_is_at(&self, index: usize, path: &host::path::Path) -> bool {
        Held::type_is_at(self, index, path)
    }

    fn declares_type(&self, path: &str) -> bool {
        Held::declares_type(self, path)
    }

    fn inside(&self, module: &host::path::Path) -> Inside {
        Held::inside(self, module)
    }

    fn members(&self, owner: &host::path::Path) -> Vec<&host::item::Definition> {
        Held::members(self, owner)
    }

    fn functions_named(&self, name: &str) -> Vec<&host::item::Definition> {
        Held::functions_named(self, name)
    }

    fn selected(&self, fingerprint: &[u8; 32]) -> Vec<&host::item::Definition> {
        Held::selected(self, fingerprint)
    }

    fn structural(&self, fingerprint: &[u8; 32]) -> Vec<&host::type_def::Definition> {
        Held::structural(self, fingerprint)
    }

    fn export(
        &self,
        identity: &host::type_def::import::Identity,
    ) -> Option<host::type_def::Export> {
        Held::export(self, identity)
    }

    fn outline(&self, facades: &[&dyn host::Source]) -> host::outline::Outline {
        let held = self.siblings(facades);
        outline::outline(&held.iter().collect::<Vec<_>>())
    }

    fn outline_key(&self, facades: &[&dyn host::Source]) -> host::outline::Key {
        let held = self.siblings(facades);
        outline::key(&held.iter().collect::<Vec<_>>())
    }

    #[cfg(test)]
    fn built(&self) -> usize {
        Held::built(self)
    }
}

impl Held {
    /// The facades of this one's image at the roots of `facades`, in
    /// their order.
    ///
    /// # Panics
    ///
    /// Panics if this image holds no facade at one of their roots: a
    /// registry's held facades come from one runner image.
    fn siblings(&self, facades: &[&dyn host::Source]) -> Vec<Held> {
        facades
            .iter()
            .map(|facade| {
                let index = self
                    .plan
                    .facades
                    .iter()
                    .position(|held| held.root == *facade.root())
                    .expect("a registry's held facades come from one runner image");
                Held {
                    plan: Shared::clone(&self.plan),
                    index,
                }
            })
            .collect()
    }
}
