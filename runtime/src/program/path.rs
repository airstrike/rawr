//! Canonical package- and module-qualified declaration paths.

use crate::ImmutableString;
use std::fmt;

/// The canonical path shared by stable semantic keys.
#[derive(Clone, Debug, Eq, Ord, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct Path {
    package: ImmutableString,
    /// Shared, so a copy of a value that holds its type's path, as each
    /// struct value does, makes no new slice.
    #[cfg_attr(feature = "rust-import", serde(with = "shared_modules"))]
    modules: crate::Shared<[ImmutableString]>,
    name: ImmutableString,
    /// For an item declared in a block, its place among the module's block
    /// items of its name, from 1: two bodies' `struct Point` are two items.
    /// A path never prints it, as rustc's `type_name` names both
    /// `main::Point`.
    #[cfg_attr(feature = "rust-import", serde(default))]
    block: Option<u32>,
}

impl fmt::Display for Path {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.package)?;

        for module in self.modules.iter() {
            write!(formatter, "::{module}")?;
        }

        write!(formatter, "::{}", self.name)
    }
}

/// Paths compare part by part, as their text does. Most compares are of
/// clones of one path, as a value's type and its pattern's, whose parts
/// are shared, so each part is first compared by where it is.
impl PartialEq for Path {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &ImmutableString, b: &ImmutableString| a.ptr_eq(b) || a == b;
        self.block == other.block
            && same(&self.name, &other.name)
            && same(&self.package, &other.package)
            && (crate::Shared::ptr_eq(&self.modules, &other.modules)
                || self.modules == other.modules)
    }
}

/// The parts in their order, as `PartialEq` compares them.
impl std::hash::Hash for Path {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.package.hash(state);
        self.modules.hash(state);
        self.name.hash(state);
        self.block.hash(state);
    }
}

impl Path {
    pub(crate) fn new(
        package: ImmutableString,
        modules: Box<[ImmutableString]>,
        name: ImmutableString,
    ) -> Self {
        Self {
            package,
            modules: modules.into(),
            name,
            block: None,
        }
    }

    /// This path for the `block`th block item of its name in its module.
    pub(crate) fn in_block(self, block: Option<u32>) -> Self {
        Self { block, ..self }
    }

    /// The path's place among its module's block items of its name.
    pub(crate) const fn block(&self) -> Option<u32> {
        self.block
    }

    pub(crate) fn package(&self) -> &str {
        &self.package
    }

    pub(crate) fn modules(&self) -> &[ImmutableString] {
        &self.modules
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

/// A path's modules written and read as the sequence they are.
#[cfg(feature = "rust-import")]
mod shared_modules {
    use crate::ImmutableString;

    pub(super) fn serialize<S: serde::Serializer>(
        modules: &crate::Shared<[ImmutableString]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&**modules, serializer)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<crate::Shared<[ImmutableString]>, D::Error> {
        let modules: Box<[ImmutableString]> = serde::Deserialize::deserialize(deserializer)?;
        Ok(modules.into())
    }
}

#[cfg(test)]
mod tests {
    use super::Path;

    /// A copy of a path, as each copy of a struct value makes of its
    /// type's, shares its modules rather than copying them, and is the same
    /// path.
    #[test]
    fn a_copied_path_shares_its_modules() {
        let path = Path::new(
            "app".into(),
            vec!["ui".into(), "layout".into()].into(),
            "Node".into(),
        );
        let copy = path.clone();
        assert!(crate::Shared::ptr_eq(&path.modules, &copy.modules));
        assert_eq!(
            (copy.to_string(), copy),
            ("app::ui::layout::Node".to_string(), path)
        );
    }
}
