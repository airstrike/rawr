//! A facade a runner's image holds, as the runtime's registries read it:
//! each entry built the first time a lookup reaches it (#1518). The image
//! and its building are rawr-package's (`host::image`), which fills this
//! trait object; the registry, the facade definition and the runtime
//! registry hold it.

use std::fmt;

use crate::func::SendSync;
use crate::host;
use crate::host::outline;

/// One facade of a runner's image, which the compiler's registry, its
/// facade definition and the runtime's builder share.
pub trait Source: fmt::Debug + SendSync {
    /// The facade's root.
    fn root(&self) -> &host::path::Path;

    /// Whether it is the facade of one of the project's path packages,
    /// which a save may change while the project runs (#1735).
    fn is_path_crate(&self) -> bool;

    /// The proof of the facade's contract, which its image's generator
    /// digested.
    fn fingerprint(&self) -> &host::facade::Fingerprint;

    /// The modules the facade reaches at another path, each with the path
    /// they are held at, sorted.
    fn reexports(&self) -> &[(host::path::Path, host::path::Path)];

    /// The impls of another crate's types the facade's crate writes: each
    /// one's segment and the identity of the type its items extend, sorted
    /// (D1209.2-3).
    fn extensions(&self) -> &[host::facade::Extension] {
        &[]
    }

    /// How many types the facade holds, at each of their paths.
    fn type_count(&self) -> usize;

    /// How many paths the facade holds items at.
    fn group_count(&self) -> usize;

    /// The crate types the facade's items name that another table holds,
    /// each with the parameter count its items give it, in identity order
    /// (D1212.2).
    fn foreign(&self) -> Vec<host::facade::Foreign>;

    /// The type at `index`, built the first time it is asked for.
    fn type_at(&self, index: usize) -> &host::type_def::Definition;

    /// The items at the path at `index`, built the first time they are
    /// asked for.
    fn group_at(&self, index: usize) -> &Group;

    /// Whether the facade holds the module at `path`.
    fn module(&self, path: &host::path::Path) -> bool;

    /// The index of the type at `path`.
    fn type_index(&self, path: &host::path::Path) -> Option<usize>;

    /// The items a lookup of `path` finds, when the facade holds some there
    /// apart from a family.
    fn items(&self, path: &host::path::Path) -> Option<&[host::item::Definition]>;

    /// The family of distinct imported methods at `path`.
    fn family(&self, path: &host::path::Path) -> Option<&host::family::Pending>;

    /// The re-export at `path` and what it names, when it is of a kind
    /// `kinds` takes.
    fn alias(
        &self,
        path: &host::path::Path,
        kinds: &dyn Fn(Kind) -> bool,
    ) -> Option<&(host::path::Path, host::path::Path)>;

    /// `path` through the first re-export, in path order, of a kind `kinds`
    /// takes that is `path` or lies above it: the shortest.
    fn through_alias(
        &self,
        path: &host::path::Path,
        kinds: &dyn Fn(Kind) -> bool,
    ) -> Option<host::path::Path>;

    /// The trait header at `path`, when it resolves.
    fn trait_header(&self, path: &host::path::Path) -> Option<&host::facade::TraitHeader>;

    /// Each trait header that resolves, in the facade's order.
    fn trait_headers(&self) -> Vec<&host::facade::TraitHeader>;

    /// The impls of the trait `identity` that resolve, in the facade's
    /// order.
    fn impl_headers(&self, identity: &[u8; 32]) -> Vec<&host::facade::ImplHeader>;

    /// Whether the facade has the derive macro at `path`.
    fn derive(&self, path: &host::path::Path) -> bool;

    /// The indices of the facade's types of `identity`: those at paths
    /// through no crate's hidden segment first, each part in path order.
    fn identity_types(&self, identity: &host::type_def::import::Identity) -> Vec<usize>;

    /// How many type parameters the facade's types of `identity` declare,
    /// read without building one; `None` when it holds none.
    fn type_parameters(&self, identity: &host::type_def::import::Identity) -> Option<usize>;

    /// The path of the type at `index`.
    fn type_path(&self, index: usize) -> host::path::Path;

    /// Whether the type at `index` is at the qualified `path`.
    fn type_is_at(&self, index: usize, path: &host::path::Path) -> bool;

    /// Whether the facade declares a crate type at the qualified `path`.
    fn declares_type(&self, path: &str) -> bool;

    /// The paths directly inside `module` the facade holds something at.
    fn inside(&self, module: &host::path::Path) -> Inside;

    /// The items directly under `owner`, as a type's methods, in path
    /// order.
    fn members(&self, owner: &host::path::Path) -> Vec<&host::item::Definition>;

    /// The facade's free functions named `name`, in path order.
    fn functions_named(&self, name: &str) -> Vec<&host::item::Definition>;

    /// The facade's items and its families' methods of the selector
    /// `fingerprint`: the items in path order, then the methods.
    fn selected(&self, fingerprint: &[u8; 32]) -> Vec<&host::item::Definition>;

    /// The facade's types whose constructor, field or variant has the
    /// selector `fingerprint`, in path order.
    fn structural(&self, fingerprint: &[u8; 32]) -> Vec<&host::type_def::Definition>;

    /// The runner image that holds the facade.
    fn image(&self) -> crate::Shared<dyn Image>;

    /// The facade's index in its image, as [`Image::outline`] takes it.
    fn index(&self) -> usize;

    /// How many of the facade's entries have been built.
    fn built(&self) -> usize;
}

/// A runner's image, which holds every facade a registry holds: a
/// registry refuses a facade of another image (`host::Error::ForeignImage`).
pub trait Image: fmt::Debug + SendSync {
    /// The outline of the image's facades at `facades`, a program's own,
    /// each its [`Source::index`].
    fn outline(&self, facades: &[usize]) -> outline::Outline;

    /// The key of the outline of `facades`, as [`Image::outline`] takes
    /// them.
    fn outline_key(&self, facades: &[usize]) -> outline::Key;
}

/// What a facade re-exports at a path that is no module of its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// A builtin type, as `markdown::Uri` is `String`.
    Builtin,
    /// A std item, as `time::Duration` is `std::time::Duration`.
    Std,
    /// One of the facade's enum variants, as `Center` is
    /// `alignment::Alignment::Center`.
    Variant,
}

/// What lies directly inside one module of a held facade.
#[derive(Default)]
pub struct Inside {
    pub(crate) modules: Vec<host::path::Path>,
    pub(crate) types: Vec<host::path::Path>,
    pub(crate) items: Vec<host::path::Path>,
    pub(crate) aliases: Vec<(host::path::Path, Kind)>,
}

impl Inside {
    /// What lies directly inside one module: its modules, its types, its
    /// items and its re-exports, the last each with its kind.
    pub fn new(
        modules: Vec<host::path::Path>,
        types: Vec<host::path::Path>,
        items: Vec<host::path::Path>,
        aliases: Vec<(host::path::Path, Kind)>,
    ) -> Self {
        Self {
            modules,
            types,
            items,
            aliases,
        }
    }
}

/// The items at one path: those a lookup finds, or a family of distinct
/// imported methods awaiting a call's evidence (`host::family`).
pub struct Group {
    items: Box<[host::item::Definition]>,
    family: Option<host::family::Pending>,
}

impl Group {
    /// The items a lookup finds.
    pub fn ordinary(items: Box<[host::item::Definition]>) -> Self {
        Self {
            items,
            family: None,
        }
    }

    /// The family of distinct imported methods at the path.
    pub fn pending(family: host::family::Pending) -> Self {
        Self {
            items: Box::default(),
            family: Some(family),
        }
    }

    /// The items a lookup of the group's path finds, in fingerprint order.
    pub fn items(&self) -> &[host::item::Definition] {
        &self.items
    }

    /// The distinct imported methods at the path, when they await a call's
    /// evidence.
    pub fn family(&self) -> Option<&host::family::Pending> {
        self.family.as_ref()
    }
}
