//! What a piece holds of a new build, and when it holds none.

use super::{adapter_module, Changed, Error, Units};
use rawr_import_model::runner::manifest::File;

fn file(path: &str, text: &str) -> File {
    let digest = <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes()).into();
    File::new(path, text.as_bytes().into(), digest)
}

const SURFACE: &str = "pub(super) static COMPILED_SURFACE: [u8; 32] = [1; 32];\n\
                       pub(super) static PROFILE_FINGERPRINT: [u8; 32] = [2; 32];\n\
                       pub(super) static COMPILE_SNAPSHOT: bool = true;\n";
const TABLES: &str = "static ADAPTER_MODULES: &[&[Adapter]] = &[\n    \
     ::rawr_generated_runner_adapters_semver::__rawr_adapters::rawr_adapters_semver_3::ADAPTERS,\n    \
     ::rawr_generated_runner_adapters_semver::__rawr_adapters::rawr_adapters_semver_4::ADAPTERS,\n];\n";

fn running() -> Vec<File> {
    vec![
        file("src/rawr_surface.rs", SURFACE),
        file("src/rawr_tables.rs", TABLES),
        file("src/rawr_runner.rs", "fn main() {}\n"),
        file("src/imported_bindings.bin", "old"),
        file("rawr-crates/adapters-semver/Cargo.toml", "[package]\nname = \"rawr-generated-runner-adapters-semver\"\n\n[dependencies]\nsemver = { version = \"1\" }\nread-fonts = { version = \"0.35\" }\n"),
        file("rawr-crates/adapters-semver/src/rawr_adapters_semver_3.rs", "old 3"),
        file("rawr-crates/adapters-semver/src/rawr_adapters_semver_4.rs", "same 4"),
        file("rawr-crates/adapters-semver/src/rawr_applications.rs", ""),
        file("src/rawr_tables.digests", "tables"),
        file("rawr-crates/adapters-semver/src/rawr_adapters_semver_3.digests", "old 3"),
        file("rawr-crates/adapters-semver/src/rawr_adapters_semver_4.digests", "same 4"),
    ]
}

/// A build whose adapter modules, tables, bindings and surface fingerprint
/// changed grows a piece of the changed modules, whose tables name them
/// in the piece and the rest in the floor's crate.
#[test]
fn a_build_that_changes_adapter_modules_and_tables_grows_a_piece_of_them() {
    let mut next = running();
    next[0] = file(
        "src/rawr_surface.rs",
        &SURFACE
            .replace("[1; 32];", "[9; 32];")
            .replace("[2; 32];", "[8; 32];"),
    );
    next[3] = file("src/imported_bindings.bin", "new");
    next[5] = file(
        "rawr-crates/adapters-semver/src/rawr_adapters_semver_3.rs",
        "fn new() -> semver::Version { todo!() }",
    );
    let changed = Changed::between(&running(), &next).expect("a piece holds it");
    let sources = changed
        .sources(&next, b"carrier")
        .expect("its sources render");
    let source = |path: &str| {
        let (_, bytes) = sources.iter().find(|(at, _)| at == path).expect(path);
        String::from_utf8_lossy(bytes).into_owned()
    };
    let root = source("lib.rs");
    assert!(root.contains("pub mod __rawr_piece_semver {"), "{root}");
    assert!(root.contains("pub mod rawr_adapters_semver_3;"), "{root}");
    assert!(!root.contains("rawr_adapters_semver_4;"), "{root}");
    assert!(root.contains("[9; 32],"), "{root}");
    assert!(root.contains("register_piece!(&SURFACE);"), "{root}");
    let tables = source("rawr_tables.rs");
    assert!(tables.contains("crate::__rawr_piece_semver::rawr_adapters_semver_3::ADAPTERS,"));
    assert!(tables.contains("::rawr_generated_runner_adapters_semver::__rawr_adapters::rawr_adapters_semver_4::ADAPTERS,"));
    assert_eq!(
        source("__rawr_piece_semver/rawr_adapters_semver_3.rs"),
        "fn new() -> semver::Version { todo!() }"
    );
    assert_eq!(source("imported_bindings.bin"), "new");
    // Each table reads its digests beside it (#2698).
    assert_eq!(source("rawr_tables.digests"), "tables");
    assert_eq!(
        source("__rawr_piece_semver/rawr_adapters_semver_3.digests"),
        "old 3"
    );

    // The floor links two `read-fonts`, which the changed module never
    // names, so the piece names neither.
    let units = Units::parse(
        "rustc\t/r/rustc\nfloor\t/b/libfloor.dylib\nflag\t-C\nflag\tprefer-dynamic\n\
         extern\trawr-generated-runner-adapters-semver\trawr_generated_runner_adapters_semver\t/t/a.rmeta\n\
         extern\trawr-generated-runner-base\trawr_generated_runner_base\t/t/b.rmeta\n\
         extern\tsemver\tsemver\t/t/s.rmeta\nsearch\tdependency=/t\n\
         extern\tread-fonts\tread_fonts\t/t/r1.rmeta\nextern\tread-fonts\tread_fonts\t/t/r2.rmeta\n",
    );
    let externs = changed
        .externs(&next, &units)
        .expect("each crate is one unit");
    let names = externs
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "rawr_generated_runner_adapters_semver",
            "rawr_generated_runner_base",
            "semver"
        ]
    );
    assert_eq!(units.flags, ["-C", "prefer-dynamic"]);
}

/// A build that changes anything else, as the runner's own module or
/// another stamp, needs a new runner.
#[test]
fn a_build_that_changes_the_runner_or_its_stamps_grows_no_piece() {
    let mut next = running();
    next[2] = file("src/rawr_runner.rs", "fn main() { changed() }\n");
    assert!(matches!(
        Changed::between(&running(), &next),
        Err(Error::Changes(path)) if &*path == "src/rawr_runner.rs"
    ));
    let mut next = running();
    next[0] = file(
        "src/rawr_surface.rs",
        &SURFACE.replace("= true;", "= false;"),
    );
    assert!(Changed::between(&running(), &next).is_err());
    let mut next = running();
    next[4] = file("rawr-crates/adapters-semver/Cargo.toml", "[package]\n");
    assert!(Changed::between(&running(), &next).is_err());
}

/// A module whose table names other digests at the same indices changes
/// only its blob, and the piece holds the module with it (#2698).
#[test]
fn a_build_that_changes_a_modules_digests_grows_a_piece_of_that_module() {
    let mut next = running();
    next[10] = file(
        "rawr-crates/adapters-semver/src/rawr_adapters_semver_4.digests",
        "new 4",
    );
    let changed = Changed::between(&running(), &next).expect("a piece holds it");
    let sources = changed
        .sources(&next, b"carrier")
        .expect("its sources render");
    let paths = sources
        .iter()
        .map(|(path, _)| path.as_str())
        .collect::<Vec<_>>();
    assert!(paths.contains(&"__rawr_piece_semver/rawr_adapters_semver_4.rs"));
    assert!(paths.contains(&"__rawr_piece_semver/rawr_adapters_semver_4.digests"));
    assert!(!paths.contains(&"__rawr_piece_semver/rawr_adapters_semver_3.rs"));
}

#[test]
fn an_adapter_module_is_named_by_its_crates_root_and_file() {
    assert_eq!(
        adapter_module("rawr-crates/adapters-iced/src/rawr_adapters_iced_3.rs"),
        Some(("iced", "rawr_adapters_iced_3.rs"))
    );
    assert_eq!(
        adapter_module("rawr-crates/adapters-iced/src/rawr_adapters_iced_3.digests"),
        Some(("iced", "rawr_adapters_iced_3.digests"))
    );
    assert_eq!(adapter_module("rawr-crates/adapters-iced/src/lib.rs"), None);
    assert_eq!(adapter_module("rawr-crates/base/src/rawr_runner.rs"), None);
}

const FAMILIES: &str = "#![allow(dead_code, unused_imports)]\nuse super::*;\n\n\
     pub struct RawrFamily5d1a;\n\n\
     impl __rawr_runtime::scope::Family for RawrFamily5d1a {\n    type Of<'x> = Text<'x>;\n}\n\n";
const IMPLS: &str = "pub struct NativePlace0b2c;\n\n\
     impl __rawr_runtime::place::Policy for NativePlace0b2c {\n    type Value = f32;\n}\n";

/// A running build whose base holds a family and a place descriptor.
fn with_base() -> Vec<File> {
    let mut files = running();
    files.push(file("rawr-crates/base/Cargo.toml", "[package]\nname = \"rawr-generated-runner-base\"\n\n[dependencies]\n__rawr_source_iced_widget = { package = \"iced_widget\", version = \"=0.14.0\" }\n__rawr_source_bytes = { package = \"bytes\", version = \"=1.0.0\" }\n"));
    files.push(file("rawr-crates/base/src/rawr_families.rs", FAMILIES));
    files.push(file("rawr-crates/base/src/rawr_impls.rs", IMPLS));
    files
}

/// A build that adds a family to the base leaves the base the floor's: the
/// piece holds the new family beside the modules that name it, and names
/// only the crates the family does.
#[test]
fn a_family_a_build_adds_to_the_base_is_the_piece_s() {
    let mut next = with_base();
    let added = "pub struct RawrFamily9e07;\n\n\
         impl __rawr_runtime::scope::Family for RawrFamily9e07 {\n    \
         type Of<'x> = __rawr_source_iced_widget::Column<'x, Text<'x>>;\n}";
    let families = format!("{FAMILIES}{added}\n\n");
    let at = next.len() - 2;
    next[at] = file("rawr-crates/base/src/rawr_families.rs", &families);
    next[5] = file(
        "rawr-crates/adapters-semver/src/rawr_adapters_semver_3.rs",
        "use super::*;\nfn new() -> RawrFamily9e07 { RawrFamily9e07 }\n",
    );
    let changed = Changed::between(&with_base(), &next).expect("a piece holds it");
    assert_eq!(changed.base.join("\n\n"), added);
    let sources = changed
        .sources(&next, b"carrier")
        .expect("its sources render");
    let source = |path: &str| {
        let (_, bytes) = sources.iter().find(|(at, _)| at == path).expect(path);
        String::from_utf8_lossy(bytes).into_owned()
    };
    let root = source("lib.rs");
    assert!(root.contains("pub mod __rawr_piece_base;"), "{root}");
    assert!(
        root.contains("pub use crate::__rawr_piece_base::*;"),
        "{root}"
    );
    let base = source("__rawr_piece_base.rs");
    assert!(base.contains("pub struct RawrFamily9e07;"), "{base}");
    assert!(!base.contains("RawrFamily5d1a"), "{base}");

    let units = Units::parse(
        "extern\trawr-generated-runner-base\trawr_generated_runner_base\t/t/b.rmeta\n\
         extern\trawr-generated-runner-adapters-semver\trawr_generated_runner_adapters_semver\t/t/a.rmeta\n\
         extern\ticed_widget\ticed_widget\t/t/w.rmeta\n\
         extern\tbytes\tbytes\t/t/x.rmeta\nextern\tbytes\tbytes\t/t/y.rmeta\n\
         extern\tsemver\tsemver\t/t/s.rmeta\n",
    );
    let externs = changed
        .externs(&next, &units)
        .expect("each crate it names is one unit");
    assert!(
        externs
            .iter()
            .any(|(name, path)| name == "__rawr_source_iced_widget"
                && path.as_os_str() == "/t/w.rmeta"),
        "{externs:?}"
    );
}

/// A build that changes an item the base holds, or adds an impl for a type
/// the floor declares, needs a new runner, which says which.
#[test]
fn a_build_that_changes_a_base_item_grows_no_piece() {
    let mut next = with_base();
    let at = next.len() - 2;
    next[at] = file(
        "rawr-crates/base/src/rawr_families.rs",
        &FAMILIES.replace("Text<'x>", "Text<'x, Theme>"),
    );
    assert!(matches!(
        Changed::between(&with_base(), &next),
        Err(Error::Changes(why)) if why.contains("RawrFamily5d1a")
    ));
    let mut next = with_base();
    let at = next.len() - 1;
    next[at] = file(
        "rawr-crates/base/src/rawr_impls.rs",
        &format!("{IMPLS}\nimpl Clone for NativePlace0b2c {{\n}}\n"),
    );
    assert!(matches!(
        Changed::between(&with_base(), &next),
        Err(Error::Changes(why)) if why.contains("an impl for `NativePlace0b2c`")
    ));
}

/// The runner's tests are never built into it, so a build that changes
/// only them grows a piece, and one that changes the rest grows none.
#[test]
fn a_build_that_changes_only_the_runner_s_tests_grows_a_piece() {
    let runner = "fn main() {}\n\n#[cfg(test)]\nmod generated_execution_tests {\n    fn producer_0() {}\n}\n";
    let mut running = running();
    running[2] = file("src/rawr_runner.rs", runner);
    let mut next = running.clone();
    next[2] = file(
        "src/rawr_runner.rs",
        &runner.replace("producer_0() {}", "producer_0() {}\n    fn producer_1() {}"),
    );
    assert!(Changed::between(&running, &next).is_ok());
    next[2] = file(
        "src/rawr_runner.rs",
        &runner.replace("fn main() {}", "fn main() { changed() }"),
    );
    assert!(matches!(
        Changed::between(&running, &next),
        Err(Error::Changes(path)) if &*path == "src/rawr_runner.rs"
    ));
}

/// A build that registers one more native sequence grows a piece that
/// registers it as it loads, beside the place descriptor it names, and
/// runs none of the base's own again. The piece declares the alias the
/// base gives a crate the descriptor names.
#[test]
fn a_sequence_a_build_registers_is_the_piece_s_to_register() {
    let registered = "pub fn register_native_sequences() {\n    \
         __rawr_runtime::place::sequence::register::<NativePlace0b2c>(&[1]).expect(\"unique\");\n}\n";
    let mut running = with_base();
    running.push(file(
        "rawr-crates/base/src/lib.rs",
        "extern crate __rawr_source_iced_widget as __rawr_crate_iced_widget_8f53;\n\
         extern crate __rawr_source_bytes as __rawr_crate_bytes_4377;\n",
    ));
    let at = running.len() - 2;
    running[at] = file(
        "rawr-crates/base/src/rawr_impls.rs",
        &format!("{IMPLS}\n{registered}"),
    );
    let added = "pub struct NativePlace7f3e(::__rawr_crate_iced_widget_8f53::Id);";
    let statement =
        "__rawr_runtime::place::sequence::register::<NativePlace7f3e>(&[2]).expect(\"unique\");";
    let mut next = running.clone();
    next[at] = file(
        "rawr-crates/base/src/rawr_impls.rs",
        &format!(
            "{IMPLS}\n{added}\n\n{}",
            registered.replace("}\n", &format!("    {statement}\n}}\n"))
        ),
    );
    let changed = Changed::between(&running, &next).expect("a piece holds it");
    assert_eq!(changed.base, [added]);
    assert_eq!(changed.registrations, [statement]);
    let sources = changed
        .sources(&next, b"carrier")
        .expect("its sources render");
    let source = |path: &str| {
        let (_, bytes) = sources.iter().find(|(at, _)| at == path).expect(path);
        String::from_utf8_lossy(bytes).into_owned()
    };
    let root = source("lib.rs");
    assert!(
        root.contains(
            "register_piece!(&SURFACE, crate::__rawr_piece_base::rawr_piece_registrations);"
        ),
        "{root}"
    );
    let base = source("__rawr_piece_base.rs");
    assert!(
        base.contains(&format!(
            "pub fn rawr_piece_registrations() {{\n    {statement}\n}}"
        )),
        "{base}"
    );
    assert!(!base.contains("(&[1])"), "{base}");
    assert!(
        root.contains("extern crate __rawr_source_iced_widget as __rawr_crate_iced_widget_8f53;"),
        "{root}"
    );
    assert!(!root.contains("__rawr_crate_bytes_4377"), "{root}");
}
