//! Exact internal Rawr dependency and package-profile authority.

use std::path::{Path, PathBuf};

use toml_edit::{value, DocumentMut, Item, Table};

use super::config;
use super::unit;
use super::{formatted, read_bounded, resolved_directory, Selection};
use crate::{Error, Result};

/// The `opt-level` of the `rawr` crate in a project's runner. `Some(3)`
/// makes the compiler and interpreter inside the runner fast, and costs
/// about 30 s more on a project's first `rawr run`. `None` builds it with
/// the project's own profile, like any other dependency.
pub(crate) const RAWR_OPT_LEVEL: Option<i64> = Some(3);

const SCHEMA: u32 = 1;
const PACKAGE: &str = "rawr";
const FEATURE: &str = "std";

#[cfg(test)]
std::thread_local! {
    static OWNED_SEEDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OWNED_RECIPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Rawr-root evidence transformed before the final Cargo manifest exists.
pub(crate) struct Seed {
    root: PathBuf,
    version: Box<str>,
    /// Rawr's own `[patch]` table (paths absolute), the patches its
    /// facade's framework revision genuinely needs.
    patch: Option<Item>,
}

/// Exact Cargo metadata transformed into the sealed internal-build recipe.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Recipe {
    package_id: Box<str>,
    source: Box<str>,
    root: PathBuf,
    version: Box<str>,
}

impl Seed {
    pub(crate) fn transform(root: &Path) -> Result<Self> {
        let root = resolved_directory("internal Rawr root", root)?;
        let manifest = root.join("Cargo.toml");
        // The file read is bounded by the physical tail constant.
        let bytes = read_bounded(
            "internal Rawr manifest",
            &manifest,
            rawr_import_vocabulary::limits::process::TAIL_BYTES,
        )?;
        let text = std::str::from_utf8(&bytes).map_err(|error| Error::Schema {
            document: "internal Rawr manifest",
            reason: error.to_string().into_boxed_str(),
        })?;
        let document = text.parse::<DocumentMut>().map_err(|error| Error::Schema {
            document: "internal Rawr manifest",
            reason: error.to_string().into_boxed_str(),
        })?;
        let package = document
            .get("package")
            .and_then(Item::as_table_like)
            .ok_or_else(|| Error::Schema {
                document: "internal Rawr manifest",
                reason: "package table is absent".into(),
            })?;
        if package.get("name").and_then(Item::as_str) != Some(PACKAGE) {
            return Err(Error::Schema {
                document: "internal Rawr manifest",
                reason: "package identity is not `rawr`".into(),
            });
        }
        let version = package
            .get("version")
            .and_then(Item::as_str)
            .filter(|version| !version.is_empty())
            .ok_or_else(|| Error::Schema {
                document: "internal Rawr manifest",
                reason: "package version is absent".into(),
            })?;
        let has_std = document
            .get("features")
            .and_then(Item::as_table_like)
            .is_some_and(|features| features.contains_key(FEATURE));
        if !has_std {
            return Err(Error::Schema {
                document: "internal Rawr manifest",
                reason: "required `std` feature is absent".into(),
            });
        }
        let patch = match document.get("patch") {
            Some(item) => {
                let mut item = item.clone();
                super::absolutize_policy_paths(&mut item, &root)?;
                Some(item)
            }
            None => None,
        };
        #[cfg(test)]
        OWNED_SEEDS.with(|owned| owned.set(owned.get().saturating_add(1)));
        Ok(Self {
            root,
            version: version.into(),
            patch,
        })
    }

    /// Rawr's own `[patch]` table, if it has one.
    pub(crate) fn patch(&self) -> Option<&Item> {
        self.patch.as_ref()
    }

    pub(crate) fn dependency(&self) -> Result<config::Dependency> {
        config::Dependency::rawr(&self.root)
    }

    pub(crate) fn seal(&self, metadata: &unit::Metadata, selected: &[Selection]) -> Result<Recipe> {
        let internal = selected
            .iter()
            .find(|selection| selection.alias() == config::INTERNAL_ALIAS)
            .ok_or(Error::Invariant {
                command: "metadata",
                field: "internal Rawr selection",
            })?;
        if let Some(selection) = selected.iter().find(|selection| {
            selection.alias() != config::INTERNAL_ALIAS
                && selection.package_id() == internal.package_id()
        }) {
            return Err(Error::Request {
                reason: format!(
                    "the dependency `{}` is the `rawr` crate rawr itself links; remove it \
                     from `Cargo.toml`",
                    selection.alias()
                )
                .into_boxed_str(),
            });
        }
        let package = metadata
            .package(internal.package_id())
            .ok_or(Error::Invariant {
                command: "metadata",
                field: "internal Rawr package authority",
            })?;
        let unit::PackageSource::Path { cargo_id } = package.source() else {
            return Err(Error::Invariant {
                command: "metadata",
                field: "internal Rawr path source",
            });
        };
        if package.name() != PACKAGE
            || package.version() != self.version.as_ref()
            || package.root() != self.root
        {
            return Err(Error::Invariant {
                command: "metadata",
                field: "internal Rawr exact package identity",
            });
        }
        Recipe::transform(package, cargo_id)
    }

    /// The recipe [`Recipe::encode`] wrote for an earlier sealing of the
    /// same provisional metadata, while it names this seed's root and
    /// version (#1837). The final metadata still revalidates it.
    pub(crate) fn recall(&self, bytes: &[u8]) -> Option<Recipe> {
        let mut rest = bytes;
        let mut field = || -> Option<&str> {
            let (length, after) = rest.split_first_chunk::<8>()?;
            let (field, after) =
                after.split_at_checked(usize::try_from(u64::from_le_bytes(*length)).ok()?)?;
            rest = after;
            std::str::from_utf8(field).ok()
        };
        let [package_id, source, root, version] = [field()?, field()?, field()?, field()?];
        (rest.is_empty()
            && !package_id.is_empty()
            && !source.is_empty()
            && Path::new(root) == self.root
            && version == self.version.as_ref())
        .then(|| Recipe {
            package_id: package_id.into(),
            source: source.into(),
            root: self.root.clone(),
            version: self.version.clone(),
        })
    }
}

impl Recipe {
    fn transform(package: &unit::Package, cargo_id: &str) -> Result<Self> {
        #[cfg(test)]
        OWNED_RECIPES.with(|owned| owned.set(owned.get().saturating_add(1)));
        Ok(Self {
            package_id: package.id().into(),
            source: cargo_id.into(),
            root: package.root().to_path_buf(),
            version: package.version().into(),
        })
    }

    pub(crate) const fn schema(&self) -> u32 {
        SCHEMA
    }

    /// This recipe as bytes [`Seed::recall`] reads back, each field framed
    /// by its length. `None` for a root that is not UTF-8.
    pub(crate) fn encode(&self) -> Option<Box<[u8]>> {
        let mut bytes = Vec::new();
        for field in [
            self.package_id.as_ref(),
            self.source.as_ref(),
            self.root.to_str()?,
            self.version.as_ref(),
        ] {
            bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
            bytes.extend_from_slice(field.as_bytes());
        }
        Some(bytes.into_boxed_slice())
    }

    pub(crate) fn package_id(&self) -> &str {
        &self.package_id
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn version(&self) -> &str {
        &self.version
    }

    pub(crate) fn revalidate(
        &self,
        metadata: &unit::Metadata,
        selected: &[Selection],
    ) -> Result<()> {
        let selection = selected
            .iter()
            .find(|selection| selection.alias() == config::INTERNAL_ALIAS)
            .ok_or(Error::Invariant {
                command: "publication validation",
                field: "internal Rawr selection",
            })?;
        if selection.package_id() != self.package_id.as_ref() {
            return Err(Error::Invariant {
                command: "publication validation",
                field: "internal Rawr PackageId",
            });
        }
        let package = metadata
            .package(selection.package_id())
            .ok_or(Error::Invariant {
                command: "publication validation",
                field: "internal Rawr package authority",
            })?;
        let unit::PackageSource::Path { cargo_id } = package.source() else {
            return Err(Error::Invariant {
                command: "publication validation",
                field: "internal Rawr path source",
            });
        };
        if package.name() != PACKAGE
            || package.version() != self.version.as_ref()
            || package.root() != self.root
            || cargo_id.as_ref() != self.source.as_ref()
        {
            return Err(Error::Invariant {
                command: "publication validation",
                field: "internal Rawr exact package identity",
            });
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self {
            package_id: "path+file:///exact/rawr#rawr@1.23.6".into(),
            source: "path+file:///exact/rawr".into(),
            root: PathBuf::from("/exact/rawr"),
            version: "1.23.6".into(),
        }
    }

    pub(crate) fn apply_profile(&self, document: &mut DocumentMut, profile: &str) -> Result<()> {
        let profiles = table(
            document.as_table_mut(),
            "profile",
            "Cargo profile authority",
        )?;
        let selected = table(profiles, profile, "selected Cargo profile")?;
        let packages = table(selected, "package", "Cargo package profile authority")?;
        let short = formatted(format_args!("{PACKAGE}@{}", self.version))?;
        let collides = packages.iter().find(|(selector, _)| {
            *selector == PACKAGE || *selector == short || *selector == self.package_id.as_ref()
        });
        if let Some((selector, _)) = collides {
            return Err(Error::Request {
                reason: format!(
                    "`[profile.{profile}.package.\"{selector}\"]` in `Cargo.toml` sets the \
                     profile of the `rawr` crate rawr itself links; remove that table"
                )
                .into_boxed_str(),
            });
        }
        // The embedded compiler runs on every Rawr edit; optimize it like the
        // released CLI so an edit recompiles in milliseconds. User crates keep
        // the selected profile's own semantics.
        let Some(level) = RAWR_OPT_LEVEL else {
            return Ok(());
        };
        let mut override_table = Table::new();
        override_table.insert("debug", value(0));
        override_table.insert("opt-level", value(level));
        // Without debug info Cargo strips it with `rust-objcopy`, which some
        // toolchains ship broken. Nothing is stripped, so the build never
        // runs it.
        override_table.insert("strip", value(false));
        // rawr's runtime crate, the interpreter itself, and its compiler
        // crates are as optimized.
        packages.insert(config::RUNTIME_PACKAGE, Item::Table(override_table.clone()));
        for package in config::COMPILER_PACKAGES {
            packages.insert(package, Item::Table(override_table.clone()));
        }
        packages.insert(self.package_id.as_ref(), Item::Table(override_table));
        // No `build-override`: build scripts and proc macros are units the
        // project's own `cargo build` compiles, and they must stay the same.
        Ok(())
    }
}

fn table<'a>(parent: &'a mut Table, key: &str, document: &'static str) -> Result<&'a mut Table> {
    if !parent.contains_key(key) {
        parent.insert(key, Item::Table(Table::new()));
    }
    parent
        .get_mut(key)
        .and_then(Item::as_table_mut)
        .ok_or_else(|| Error::Schema {
            document,
            reason: format!("`{key}` is not a table").into_boxed_str(),
        })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use toml_edit::{DocumentMut, Item};

    use super::{Recipe, Seed, OWNED_RECIPES, OWNED_SEEDS};
    use crate::cargo::unit::{Package, PackageSource};

    fn recipe() -> Recipe {
        Recipe::fixture()
    }

    #[test]
    fn seed_and_recipe_identity_are_owned_once() {
        let root = std::env::temp_dir().join(format!(
            "rawr-internal-ledger-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).expect("internal fixture root is created");
        fs::write(
            root.join("Cargo.toml"),
            b"[package]\nname = \"rawr\"\nversion = \"1.23.6\"\n[features]\nstd = []\n",
        )
        .expect("internal fixture manifest is written");
        let root = fs::canonicalize(root).expect("internal fixture root canonicalizes");
        OWNED_SEEDS.with(|owned| owned.set(0));
        Seed::transform(&root).expect("the Seed transforms");
        assert_eq!(OWNED_SEEDS.with(std::cell::Cell::get), 1);

        let source = format!("path+file://{}", root.display());
        let id = format!("{source}#rawr@1.23.6");
        let package = Package::fixture(
            &id,
            "rawr",
            "1.23.6",
            root.clone(),
            PackageSource::Path {
                cargo_id: source.clone().into(),
            },
        );
        OWNED_RECIPES.with(|owned| owned.set(0));
        let recipe = Recipe::transform(&package, &source).expect("the Recipe transforms");
        assert_eq!(recipe.version(), "1.23.6");
        assert_eq!(OWNED_RECIPES.with(std::cell::Cell::get), 1);
        // A remembered request's recipe comes back with no metadata sealed
        // again, and only under the seed it names (#1837).
        let seed = Seed::transform(&root).expect("the Seed transforms");
        let encoded = recipe.encode().expect("a UTF-8 root encodes");
        assert_eq!(seed.recall(&encoded), Some(recipe));
        assert_eq!(OWNED_RECIPES.with(std::cell::Cell::get), 1);
        assert_eq!(seed.recall(&encoded[..encoded.len() - 1]), None);
        let other = Recipe::fixture().encode().expect("a UTF-8 root encodes");
        assert_eq!(seed.recall(&other), None, "another root or version");
        fs::remove_dir_all(root).expect("internal fixture is removed");
    }

    #[test]
    fn exact_package_id_receives_only_debug_zero_and_optimization_in_selected_profile() {
        let mut document = "[profile.dev]\nopt-level = 2\ndebug-assertions = false\noverflow-checks = false\ncodegen-units = 8\n"
            .parse::<DocumentMut>()
            .expect("profile fixture parses");
        recipe()
            .apply_profile(&mut document, "dev")
            .expect("exact internal override seals");
        let profile = document["profile"]["dev"]
            .as_table()
            .expect("selected profile remains a table");
        assert_eq!(profile.get("opt-level").and_then(Item::as_integer), Some(2));
        assert_eq!(
            profile.get("debug-assertions").and_then(Item::as_bool),
            Some(false)
        );
        assert_eq!(
            profile.get("overflow-checks").and_then(Item::as_bool),
            Some(false)
        );
        assert_eq!(
            profile.get("codegen-units").and_then(Item::as_integer),
            Some(8)
        );
        let packages = profile["package"]
            .as_table()
            .expect("package override table exists");
        // rawr, its runtime crate and its compiler crates.
        assert_eq!(packages.len(), 2 + super::config::COMPILER_PACKAGES.len());
        for package in super::config::COMPILER_PACKAGES {
            assert_eq!(packages[package]["opt-level"].as_integer(), Some(3));
        }
        let internal = packages["path+file:///exact/rawr#rawr@1.23.6"]
            .as_table()
            .expect("fully qualified PackageId is the selector");
        assert_eq!(internal.len(), 3);
        assert_eq!(internal["debug"].as_integer(), Some(0));
        assert_eq!(internal["opt-level"].as_integer(), Some(3));
        // Nothing is stripped, so no build runs `rust-objcopy`.
        assert_eq!(internal["strip"].as_bool(), Some(false));
        assert!(profile.get("build-override").is_none());
    }

    #[test]
    fn release_and_custom_profiles_keep_unrelated_semantics() {
        for profile in ["release", "fast"] {
            let mut document = format!(
                "[profile.{profile}]\nopt-level = 3\nlto = \"thin\"\npanic = \"abort\"\ncodegen-units = 4\n"
            )
            .parse::<DocumentMut>()
            .expect("custom profile fixture parses");
            recipe()
                .apply_profile(&mut document, profile)
                .expect("internal override applies to selected profile");
            let selected = document["profile"][profile]
                .as_table()
                .expect("selected profile remains a table");
            assert_eq!(selected["opt-level"].as_integer(), Some(3));
            assert_eq!(selected["lto"].as_str(), Some("thin"));
            assert_eq!(selected["panic"].as_str(), Some("abort"));
            assert_eq!(selected["codegen-units"].as_integer(), Some(4));
            assert_eq!(
                selected["package"]["path+file:///exact/rawr#rawr@1.23.6"]["debug"].as_integer(),
                Some(0)
            );
        }
    }

    #[test]
    fn reserved_override_collisions_reject_but_other_source_remains_distinct() {
        for selector in ["rawr", "rawr@1.23.6", "path+file:///exact/rawr#rawr@1.23.6"] {
            let mut document = format!("[profile.dev.package.\"{selector}\"]\ndebug = 1\n")
                .parse::<DocumentMut>()
                .expect("collision fixture parses");
            assert!(recipe().apply_profile(&mut document, "dev").is_err());
        }

        let other = "path+file:///other/rawr#rawr@1.23.6";
        let mut document = format!("[profile.dev.package.\"{other}\"]\ndebug = 1\n")
            .parse::<DocumentMut>()
            .expect("source-distinct fixture parses");
        recipe()
            .apply_profile(&mut document, "dev")
            .expect("same name/version at a different source is not conflated");
        let packages = document["profile"]["dev"]["package"]
            .as_table()
            .expect("both source-qualified selectors remain");
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[other]["debug"].as_integer(), Some(1));
        assert_eq!(
            packages["path+file:///exact/rawr#rawr@1.23.6"]["debug"].as_integer(),
            Some(0)
        );
    }
}
