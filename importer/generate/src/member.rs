//! The runner's library crates (#1670): the base every adapter builds on and
//! one crate of adapters per imported root. Cargo compiles them on several
//! cores, and an edit that changes one root's adapters recompiles that crate
//! and the runner alone. What names the program's crates is the runner's own
//! (#1793), so no member depends on the program.
//!
//! Each is a member of the runner's workspace with the runner's own
//! dependencies but the program's crates: its manifest and its lock entry
//! take them from the runner's, so every step that rewrites the runner's
//! manifest or lock (the mirror, the shared runtime, a member's version)
//! reaches them too.

use std::collections::{BTreeMap, BTreeSet};

use toml_edit::{DocumentMut, Item, Table};

use super::request;
use rawr_import::runner::workspace;
use rawr_import::runner::workspace::member::{DIRECTORY, RUNNER};

/// The base's package.
const BASE_PACKAGE: &str = "rawr-generated-runner-base";

/// The floor's package.
const FLOOR_PACKAGE: &str = "rawr-generated-runner-floor";

/// The symbol a grown piece exports, which the floor's registration macro
/// emits and the runtime looks up (D1149.2).
const REGISTER: &str = "rawr_piece_register";

/// The name the runner's code gives the base, as the crate roots and the
/// adapters' modules spell it.
pub(super) const BASE_KEY: &str = "rawr_generated_runner_base";

/// One of the runner's library crates.
pub(super) enum Member {
    /// The runtime, families, places and proxies every adapter names, and
    /// the script's impls. Its library takes the script crate's name when
    /// proxies stand for script types (D594), so their `type_name` is theirs.
    Base { library: String },
    /// The adapters of one imported root, by its name as a module segment.
    Adapters { root: String },
    /// The floor (D1149): one Rust dylib that links the base, every crate
    /// of adapters and each of the runner's dependencies but the
    /// program's, so the runner's binary, the program's root, links them
    /// from it and a piece built later links against the same copy. It is
    /// an rlib too, which a runner built without `-C prefer-dynamic` links
    /// statically, as a browser's is. `roots` are its adapters' roots.
    Floor { roots: Vec<String> },
}

impl Member {
    pub(super) fn package(&self) -> String {
        match self {
            Self::Base { .. } => BASE_PACKAGE.to_owned(),
            Self::Adapters { root } => format!("{RUNNER}-adapters-{root}"),
            Self::Floor { .. } => FLOOR_PACKAGE.to_owned(),
        }
    }

    /// The name the runner's code gives the crate.
    pub(super) fn key(&self) -> String {
        self.package().replace('-', "_")
    }

    /// Its directory under the runner's root.
    pub(super) fn directory(&self) -> String {
        match self {
            Self::Base { .. } => format!("{DIRECTORY}/base"),
            Self::Adapters { root } => format!("{DIRECTORY}/adapters-{root}"),
            Self::Floor { .. } => format!("{DIRECTORY}/floor"),
        }
    }

    /// Its manifest, with the runner's dependencies from `runner`'s but
    /// the packages of `without`. The base has a build script, which the
    /// shared runtime's link search reaches every member through (D614).
    pub(super) fn manifest(
        &self,
        runner: &DocumentMut,
        without: &BTreeSet<String>,
    ) -> Result<Vec<u8>, request::Error> {
        let mut document = DocumentMut::new();
        let mut package = Table::new();
        package.insert("name", toml_edit::value(self.package()));
        package.insert("version", toml_edit::value("0.0.0"));
        package.insert("edition", toml_edit::value("2024"));
        package.insert("publish", toml_edit::value(false));
        let mut dependencies = Table::new();
        let name = match self {
            Self::Base { library } => {
                package.insert("build", toml_edit::value("build.rs"));
                library.clone()
            }
            Self::Adapters { .. } => {
                dependencies.insert(
                    BASE_KEY,
                    Item::Value(path_dependency(BASE_PACKAGE, "../base")),
                );
                self.key()
            }
            Self::Floor { roots } => {
                dependencies.insert(
                    BASE_KEY,
                    Item::Value(path_dependency(BASE_PACKAGE, "../base")),
                );
                for root in roots {
                    let adapters = Self::Adapters { root: root.clone() };
                    dependencies.insert(
                        &adapters.key(),
                        Item::Value(path_dependency(
                            &adapters.package(),
                            &format!("../adapters-{root}"),
                        )),
                    );
                }
                self.key()
            }
        };
        // The packages it leaves out, which `manifest` reads again after
        // each rewrite of the runner's.
        if !without.is_empty() {
            let mut rawr = Table::new();
            rawr.insert(
                "without",
                toml_edit::value(without.iter().collect::<toml_edit::Array>()),
            );
            let mut metadata = Table::new();
            metadata.set_implicit(true);
            metadata.insert("rawr", Item::Table(rawr));
            package.insert("metadata", Item::Table(metadata));
        }
        document.insert("package", Item::Table(package));
        let mut library = Table::new();
        library.insert("name", toml_edit::value(name));
        library.insert("path", toml_edit::value("src/lib.rs"));
        if let Self::Floor { .. } = self {
            library.insert(
                "crate-type",
                toml_edit::value(toml_edit::Array::from_iter(["dylib", "rlib"])),
            );
        }
        document.insert("lib", Item::Table(library));
        document.insert("dependencies", Item::Table(dependencies));
        // Framed as a member's manifest is read back, so it matches what
        // `rebase` makes of it again after each rewrite of the runner's.
        let mut document = document
            .to_string()
            .parse::<DocumentMut>()
            .map_err(request::misread)?;
        workspace::member::rebase(runner, &mut document)
            .map(|()| document.to_string().into_bytes())
            .ok_or_else(|| request::misread("the runner's manifest has no version"))
    }
}

/// The floor's crate root (D1149): it loads every one of `members` and each
/// dependency the runner's manifest `runner` names but the packages of
/// `without`, the program's, so the dylib links them all and the runner's
/// binary links none of them again. It exports the macro a piece's crate
/// registers its surface with: the one symbol the runtime looks up,
/// holding the digest of the floor the piece was built against, which the
/// piece's build names in `RAWR_FLOOR_DIGEST`. A piece whose crate forbids
/// unsafe code still emits it, as the attribute is the floor's.
pub(super) fn floor_root(
    runner: &DocumentMut,
    members: &[Member],
    without: &BTreeSet<String>,
) -> Vec<u8> {
    let mut root = String::from(
        "#![forbid(unsafe_code)]\n\
         // The runner's floor (D1149), which links its resident crates once.\n",
    );
    let dependencies = runner
        .get("dependencies")
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|table| workspace::member::rebased(table, without).into_iter())
        .map(|(key, _)| key.to_string())
        .filter(|key| {
            key != rawr_import::cargo::config::INTERNAL_ALIAS
                && key != rawr_import::cargo::config::RUNTIME_ALIAS
                && key != rawr_import::cargo::config::PACKAGE_ALIAS
        });
    let loaded = members
        .iter()
        .filter(|member| !matches!(member, Member::Floor { .. }))
        .map(Member::key)
        .chain(dependencies);
    for key in loaded {
        root.push_str(&format!(
            "#[allow(unused_extern_crates)]\nextern crate {key} as _;\n"
        ));
    }
    root.push_str(&format!(
        "#[cfg(all(unix, not(target_arch = \"wasm32\")))]\n\
         #[doc(hidden)]\n\
         pub use ::{BASE_KEY}::__rawr_runner::{{Adapter, Surface}};\n\
         #[cfg(all(unix, not(target_arch = \"wasm32\")))]\n\
         #[doc(hidden)]\n\
         pub use __rawr_runtime::piece::Registration;\n\
         /// Emit a piece's registration of `$surface`, a `&'static Surface`,\n\
         /// which runs `$setup`, the registrations the piece adds, each time\n\
         /// it is read: each registers once, whoever runs it first.\n\
         #[macro_export]\n\
         macro_rules! register_piece {{\n    \
             ($surface:expr) => {{\n        \
                 #[unsafe(no_mangle)]\n        \
                 pub extern \"Rust\" fn {REGISTER}() -> &'static $crate::Registration<$crate::Surface> {{\n            \
                     static REGISTRATION: $crate::Registration<$crate::Surface> =\n                \
                         $crate::Registration::new(env!(\"RAWR_FLOOR_DIGEST\"), $surface);\n            \
                     &REGISTRATION\n        \
                 }}\n    \
             }};\n    \
             ($surface:expr, $setup:path) => {{\n        \
                 #[unsafe(no_mangle)]\n        \
                 pub extern \"Rust\" fn {REGISTER}() -> &'static $crate::Registration<$crate::Surface> {{\n            \
                     static REGISTRATION: $crate::Registration<$crate::Surface> =\n                \
                         $crate::Registration::new(env!(\"RAWR_FLOOR_DIGEST\"), $surface);\n            \
                     $setup();\n            \
                     &REGISTRATION\n        \
                 }}\n    \
             }};\n\
         }}\n\
         #[doc(hidden)]\n\
         pub use __rawr_runtime::scope::layout::bind_running as __rawr_bind_running;\n\
         #[doc(hidden)]\n\
         pub use __rawr_runtime::scope::layout::check_running as __rawr_check_layout;\n\
         /// Bind the families of each private field a runner's adapters\n\
         /// reach, by its record's key and its name, to the struct's family\n\
         /// and the field's, in the running floor's layout records (D1197.4).\n\
         /// A crate that forbids unsafe code binds them through it. rawr's\n\
         /// driver records the layout of each struct a binding names while it\n\
         /// compiles the crate (D1197.3). A binding that fails leaves the\n\
         /// field's operations to name it in their error. Each `check` then\n\
         /// cross-checks a record against `offset_of!` of a field the crate\n\
         /// names, so a record unlike the build mints nothing.\n\
         #[macro_export]\n\
         macro_rules! bind_layouts {{\n    \
             ($($owner:literal, $field:literal => $parent:ty, $place:ty;)* $(check $checked:literal, $named:literal at $offset:expr;)*) => {{\n        \
                 $(\n            \
                     // SAFETY: the generator names, for each record's key, the\n            \
                     // instance the key spells and the type of its field there.\n            \
                     let _ = unsafe {{ $crate::__rawr_bind_running::<$parent, $place>($owner, $field) }};\n        \
                 )*\n        \
                 $(\n            \
                     let _ = $crate::__rawr_check_layout($checked, $named, $offset);\n        \
                 )*\n    \
             }};\n\
         }}\n"
    ));
    root.into_bytes()
}

/// `{ package = .., path = .. }`.
fn path_dependency(package: &str, path: &str) -> toml_edit::Value {
    let mut table = toml_edit::InlineTable::new();
    table.insert("package", package.into());
    table.insert("path", path.into());
    toml_edit::Value::InlineTable(table)
}

/// The runner's `manifest` with a dependency on each of `members`, its
/// binary named `binary` when it takes a name of its own, and the runner and
/// its members compiled without debug info (#1789).
///
/// The binary takes the script crate's name when it declares the proxies of
/// script types (D594), so their `type_name` is the script's: Cargo names a
/// binary's crate by its target.
pub(super) fn runner_manifest(
    manifest: &[u8],
    members: &[Member],
    binary: Option<&str>,
) -> Result<Vec<u8>, request::Error> {
    let text = std::str::from_utf8(manifest).map_err(request::misread)?;
    let mut document = text.parse::<DocumentMut>().map_err(request::misread)?;
    if let Some(binary) = binary {
        let package = document
            .get_mut("package")
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| request::misread("the runner's manifest has no package"))?;
        package.insert("autobins", toml_edit::value(false));
        let mut target = Table::new();
        target.insert("name", toml_edit::value(binary));
        target.insert("path", toml_edit::value(workspace::SOURCE_PATH));
        let mut targets = toml_edit::ArrayOfTables::new();
        targets.push(target);
        document.insert("bin", Item::ArrayOfTables(targets));
    }
    let dependencies = document
        .entry("dependencies")
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| request::misread("the runner's dependencies are not a table"))?;
    for member in members {
        dependencies.insert(
            &member.key(),
            Item::Value(path_dependency(&member.package(), &member.directory())),
        );
    }
    without_debug_info(
        &mut document,
        std::iter::once(RUNNER.to_owned()).chain(members.iter().map(Member::package)),
    )?;
    workspace::member::resident_optimized(&mut document);
    Ok(super::normalize(document.to_string().as_bytes()))
}

/// `[profile.dev.package.<package>]` with `debug = 0` for each of `packages`,
/// the runner's own, which `cargo build` builds at `dev`.
///
/// Their debug info names the line of each item of the program's crate
/// they use, so a save that moves the lines of one file recompiles every
/// codegen unit that names an item below the change: 47 of the program
/// member's 219 and 37 of the runner's 240 for one field on islands-theme
/// with twelve more screens, and 5 and 3 without it. Nobody steps through
/// generated code. The units the project's `cargo build` shares keep the
/// project's profile. Without debug info, Cargo strips it with
/// `rust-objcopy`, which some toolchains ship broken, so nothing is
/// stripped (`cargo::internal`).
fn without_debug_info(
    document: &mut DocumentMut,
    packages: impl Iterator<Item = String>,
) -> Result<(), request::Error> {
    let mut table = document.as_table_mut();
    for key in ["profile", "dev", "package"] {
        let entry = table.entry(key).or_insert_with(|| {
            let mut implicit = Table::new();
            implicit.set_implicit(true);
            Item::Table(implicit)
        });
        table = entry
            .as_table_mut()
            .ok_or_else(|| request::misread("the runner's profile is not a table"))?;
    }
    for package in packages {
        let mut profile = Table::new();
        profile.insert("debug", toml_edit::value(0));
        profile.insert("strip", toml_edit::value(false));
        table.insert(&package, Item::Table(profile));
    }
    Ok(())
}

/// The runner's `lock` with an entry for each of `members`, whose
/// dependencies [`lock`] fills in, but the packages each leaves out
/// (`without`, by its package).
pub(super) fn runner_lock(
    lock: &[u8],
    members: &[Member],
    without: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Vec<u8>, request::Error> {
    let text = std::str::from_utf8(lock).map_err(request::misread)?;
    let mut document = text.parse::<DocumentMut>().map_err(request::misread)?;
    let packages = document
        .get_mut("package")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or_else(|| request::misread("the runner's lock has no package array"))?;
    for member in members {
        let mut entry = Table::new();
        entry.insert("name", toml_edit::value(member.package()));
        entry.insert("version", toml_edit::value("0.0.0"));
        let mut needs = toml_edit::Array::new();
        match member {
            Member::Base { .. } => {}
            Member::Adapters { .. } => {
                needs.push(BASE_PACKAGE);
            }
            Member::Floor { roots } => {
                needs.push(BASE_PACKAGE);
                for root in roots {
                    needs.push(Member::Adapters { root: root.clone() }.package());
                }
            }
        }
        entry.insert("dependencies", toml_edit::value(needs));
        packages.push(entry);
    }
    let runner = packages
        .iter_mut()
        .find(|package| workspace::member::is_runner(package))
        .ok_or_else(|| request::misread("the runner's lock has no runner"))?;
    let dependencies = runner
        .entry("dependencies")
        .or_insert(toml_edit::value(toml_edit::Array::new()))
        .as_array_mut()
        .ok_or_else(|| request::misread("the runner's lock dependencies are not a list"))?;
    for member in members {
        dependencies.push(member.package());
    }
    workspace::member::fill_lock(&mut document, without)
        .map(|()| super::normalize(document.to_string().as_bytes()))
        .ok_or_else(|| request::misread("the runner's lock has no version"))
}

/// [`rebase`] on the manifests' texts. `None` when either does not parse.
#[cfg(test)]
fn manifest(runner: &str, member: &str) -> Option<String> {
    let runner = runner.parse::<DocumentMut>().ok()?;
    let mut document = member.parse::<DocumentMut>().ok()?;
    workspace::member::rebase(&runner, &mut document)?;
    Some(document.to_string())
}

/// [`fill_lock`] on the lock's text. `None` when it does not parse.
#[cfg(test)]
fn lock(lock: &str, without: &BTreeMap<String, BTreeSet<String>>) -> Option<String> {
    let mut document = lock.parse::<DocumentMut>().ok()?;
    workspace::member::fill_lock(&mut document, without)?;
    Some(document.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNER_MANIFEST: &str = "[workspace]\n\n[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0+0123\"\nedition = \"2024\"\nbuild = \"build.rs\"\n\n[dependencies]\nalpha = { path = \"app/alpha\", default-features = true }\nbeta = { path = \"/abs/beta\" }\niced = \"0.14\"\n\n[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n";

    /// A crate of adapters takes the runner's dependencies, its relative
    /// paths from two directories down, the runner's version, and the
    /// base by its own dependency.
    #[test]
    fn a_member_takes_the_runners_dependencies_and_version() {
        let member = Member::Adapters {
            root: "iced".to_owned(),
        };
        let manifest = member
            .manifest(&RUNNER_MANIFEST.parse().unwrap(), &BTreeSet::new())
            .expect("the member manifest renders");
        let text = std::str::from_utf8(&manifest).expect("the manifest is UTF-8");
        let document = text.parse::<DocumentMut>().expect("the manifest parses");
        assert_eq!(
            document["package"]["name"].as_str(),
            Some("rawr-generated-runner-adapters-iced")
        );
        assert_eq!(document["package"]["version"].as_str(), Some("0.0.0+0123"));
        assert_eq!(
            document["lib"]["name"].as_str(),
            Some("rawr_generated_runner_adapters_iced")
        );
        let dependencies = &document["dependencies"];
        assert_eq!(
            dependencies["alpha"]["path"].as_str(),
            Some("../../app/alpha")
        );
        assert_eq!(dependencies["beta"]["path"].as_str(), Some("/abs/beta"));
        assert_eq!(dependencies["iced"].as_str(), Some("0.14"));
        assert_eq!(dependencies[BASE_KEY]["path"].as_str(), Some("../base"));
        assert_eq!(
            document["target"]["cfg(unix)"]["dependencies"]["libc"].as_str(),
            Some("0.2")
        );
        // The runner's dependencies on its members never reach a member.
        let runner = runner_manifest(RUNNER_MANIFEST.as_bytes(), &[member], None)
            .expect("the runner's manifest renders");
        let runner = std::str::from_utf8(&runner).expect("the manifest is UTF-8");
        assert!(runner.contains(
            "rawr_generated_runner_adapters_iced = { package = \"rawr-generated-runner-adapters-iced\", path = \"rawr-crates/adapters-iced\" }"
        ));
        let again = super::manifest(runner, text).expect("both manifests parse");
        assert_eq!(again.matches("adapters-iced").count(), 1, "{again}");
    }

    /// The runner and each member compile without debug info, and nothing
    /// is stripped; the project's own settings stay as written (#1789).
    #[test]
    fn the_runner_and_its_members_compile_without_debug_info() {
        let project = format!("{RUNNER_MANIFEST}\n[profile.dev.package.\"*\"]\ndebug = 2\n");
        let members = [
            Member::Base {
                library: "app".to_owned(),
            },
            Member::Adapters {
                root: "iced".to_owned(),
            },
        ];
        for manifest in [RUNNER_MANIFEST, project.as_str()] {
            let runner = runner_manifest(manifest.as_bytes(), &members, None)
                .expect("the runner's manifest renders");
            let runner = std::str::from_utf8(&runner).expect("the manifest is UTF-8");
            let document = runner.parse::<DocumentMut>().expect("the manifest parses");
            let packages = &document["profile"]["dev"]["package"];
            let adapters = members[1].package();
            for package in [RUNNER, BASE_PACKAGE, adapters.as_str()] {
                assert_eq!(packages[package]["debug"].as_integer(), Some(0), "{runner}");
                assert_eq!(
                    packages[package]["strip"].as_bool(),
                    Some(false),
                    "{runner}"
                );
            }
            let every = packages.get("*").and_then(Item::as_table_like);
            assert_eq!(
                every.and_then(|every| every.get("debug")?.as_integer()),
                (manifest == project).then_some(2),
                "{runner}"
            );
            // The resident crates build optimized (D1148.4).
            assert_eq!(
                every.and_then(|every| every.get("opt-level")?.as_integer()),
                Some(3),
                "{runner}"
            );
            assert!(document["profile"]["dev"].get("debug").is_none());
        }
    }

    /// The floor is a Rust dylib and an rlib that depends on the base and
    /// each crate of adapters, and its root loads them and each of the
    /// runner's dependencies but the program's, and exports the macro a
    /// piece registers with (D1149).
    #[test]
    fn the_floor_links_every_member_and_dependency_but_the_programs() {
        let floor = Member::Floor {
            roots: vec!["iced".to_owned()],
        };
        let runner = RUNNER_MANIFEST
            .parse::<DocumentMut>()
            .expect("the runner's manifest parses");
        // `alpha` stands for the program's crate.
        let without = BTreeSet::from(["alpha".to_owned()]);
        let manifest = floor
            .manifest(&runner, &without)
            .expect("the floor's manifest renders");
        let manifest = std::str::from_utf8(&manifest)
            .expect("the manifest is UTF-8")
            .parse::<DocumentMut>()
            .expect("the floor's manifest parses");
        let types = manifest["lib"]["crate-type"]
            .as_array()
            .expect("the floor names its crate types")
            .iter()
            .filter_map(|kind| kind.as_str())
            .collect::<Vec<_>>();
        assert_eq!(types, ["dylib", "rlib"]);
        let dependencies = manifest["dependencies"]
            .as_table_like()
            .expect("the floor has dependencies");
        let adapters = Member::Adapters {
            root: "iced".to_owned(),
        };
        for key in [BASE_KEY, adapters.key().as_str(), "beta", "iced"] {
            assert!(dependencies.contains_key(key), "{manifest}");
        }
        assert!(!dependencies.contains_key("alpha"), "{manifest}");
        let members = [
            Member::Base {
                library: "app".to_owned(),
            },
            adapters,
            floor,
        ];
        let root = String::from_utf8(floor_root(&runner, &members, &without))
            .expect("the floor's root is UTF-8");
        for key in [
            BASE_KEY,
            "rawr_generated_runner_adapters_iced",
            "beta",
            "iced",
        ] {
            assert!(
                root.contains(&format!("extern crate {key} as _;")),
                "{root}"
            );
        }
        assert!(!root.contains("alpha"), "{root}");
        assert!(!root.contains("rawr_generated_runner_floor"), "{root}");
        assert!(root.contains("macro_rules! register_piece"), "{root}");
        // The root binds recorded fields' families through it (D1197.4).
        assert!(root.contains("macro_rules! bind_layouts"), "{root}");
        assert!(
            root.contains("__rawr_runtime::scope::layout::bind_running as __rawr_bind_running"),
            "{root}"
        );
        // And cross-checks records against `offset_of!` (D1197).
        assert!(
            root.contains("__rawr_runtime::scope::layout::check_running as __rawr_check_layout"),
            "{root}"
        );
        assert!(root.contains(&format!("fn {REGISTER}()")), "{root}");
    }

    /// A runner whose binary declares the proxies names its crate as the
    /// script's (D594), and its executable takes that name; one without
    /// keeps the package's (#1793).
    #[test]
    fn a_runner_binary_of_its_own_name_names_its_executable() {
        let named = runner_manifest(RUNNER_MANIFEST.as_bytes(), &[], Some("app"))
            .expect("the runner's manifest renders");
        let named = std::str::from_utf8(&named).expect("the manifest is UTF-8");
        let document = named.parse::<DocumentMut>().expect("the manifest parses");
        let targets = document["bin"]
            .as_array_of_tables()
            .expect("the binary is a target of its own");
        assert_eq!(targets.len(), 1, "{named}");
        let target = targets.iter().next().expect("one target");
        assert_eq!(target["name"].as_str(), Some("app"));
        assert_eq!(target["path"].as_str(), Some("src/main.rs"));
        assert_eq!(document["package"]["autobins"].as_bool(), Some(false));
        let suffix = std::env::consts::EXE_SUFFIX;
        assert_eq!(workspace::member::executable(named), format!("app{suffix}"));
        let plain = runner_manifest(RUNNER_MANIFEST.as_bytes(), &[], None)
            .expect("the runner's manifest renders");
        let plain = std::str::from_utf8(&plain).expect("the manifest is UTF-8");
        assert!(!plain.contains("[[bin]]"), "{plain}");
        assert_eq!(
            workspace::member::executable(plain),
            format!("{RUNNER}{suffix}")
        );
    }

    /// Each member's lock entry depends on what the runner's does, as Cargo
    /// writes a list.
    #[test]
    fn a_members_lock_entry_takes_the_runners_dependencies() {
        let lock = "version = 4\n\n[[package]]\nname = \"iced\"\nversion = \"0.14.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\ndependencies = [\n \"iced\",\n \"zeta\",\n]\n\n[[package]]\nname = \"zeta\"\nversion = \"1.0.0\"\n";
        let members = [
            Member::Base {
                library: "app".to_owned(),
            },
            Member::Adapters {
                root: "iced".to_owned(),
            },
        ];
        let locked =
            runner_lock(lock.as_bytes(), &members, &BTreeMap::new()).expect("the lock renders");
        let locked = std::str::from_utf8(&locked).expect("the lock is UTF-8");
        assert_eq!(
            locked,
            "version = 4\n\n[[package]]\nname = \"iced\"\nversion = \"0.14.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
             [[package]]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\ndependencies = [\n \"iced\",\n \"rawr-generated-runner-adapters-iced\",\n \"rawr-generated-runner-base\",\n \"zeta\",\n]\n\n\
             [[package]]\nname = \"zeta\"\nversion = \"1.0.0\"\n\n\
             [[package]]\nname = \"rawr-generated-runner-base\"\nversion = \"0.0.0\"\ndependencies = [\n \"iced\",\n \"zeta\",\n]\n\n\
             [[package]]\nname = \"rawr-generated-runner-adapters-iced\"\nversion = \"0.0.0\"\ndependencies = [\n \"iced\",\n \"rawr-generated-runner-base\",\n \"zeta\",\n]\n"
        );
        // A runner at a version of its own gives it to its members.
        let versioned = locked.replace(
            "name = \"rawr-generated-runner\"\nversion = \"0.0.0\"",
            "name = \"rawr-generated-runner\"\nversion = \"0.0.0+ab\"",
        );
        let relocked = super::lock(&versioned, &BTreeMap::new()).expect("the lock parses");
        assert_eq!(
            relocked.matches("version = \"0.0.0+ab\"").count(),
            3,
            "{relocked}"
        );
    }
}
