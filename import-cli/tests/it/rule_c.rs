//! D1125.8's measurement of rule C, read from rustc's instances by the
//! driver under `RAWR_RULE_C` (`importer/driver/src/wrapper/rule_c.rs`).

use std::fs;
use std::process::Command;

use crate::support::{driver, fresh};

/// A crate const read at a program type flags rule C's const test only
/// when its body reads a layout or an identity there (D1137.3): a const of
/// one value at every type, as iced's `Proxy::<Message>::MAX_SIZE = 100`,
/// flags nothing.
#[test]
fn a_const_flags_rule_c_only_where_its_body_reads_a_layout_or_an_identity() {
    let root = fresh("rule-c-const");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("consts/src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"measured\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nconsts = { path = \"consts\" }\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(
        root.join("consts/Cargo.toml"),
        "[package]\nname = \"consts\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    fs::write(
        root.join("consts/src/lib.rs"),
        "pub struct Proxy<T>(pub T);\n\
         impl<T> Proxy<T> {\n    \
             pub const MAX_SIZE: usize = 100;\n    \
             pub const SIZE: usize = core::mem::size_of::<T>();\n}\n\
         pub fn fixed<T>(_: T) -> usize { Proxy::<T>::MAX_SIZE }\n\
         pub fn sized<T>(_: T) -> usize { Proxy::<T>::SIZE }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        "struct Mine(u8);\n\
         fn main() {\n    \
             println!(\"{} {}\", consts::fixed(Mine(1)), consts::sized(Mine(2)));\n}\n",
    )
    .unwrap();
    let out = root.join("rule-c.txt");
    let check = Command::new("cargo")
        .args(["check", "--quiet"])
        .current_dir(&*root)
        .env("RUSTFLAGS", "-Zalways-encode-mir")
        .env("RUSTC_WORKSPACE_WRAPPER", driver())
        .env("RAWR_RULE_C", &out)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let measured = fs::read_to_string(&out).unwrap();
    let letters = |name: &str| {
        measured
            .lines()
            .find(|line| line.split('\t').nth(2) == Some(name))
            .and_then(|line| line.split('\t').next())
            .unwrap_or_else(|| panic!("no use of {name}:\n{measured}"))
            .to_owned()
    };
    assert_eq!(letters("consts::fixed"), "-----", "{measured}");
    assert!(letters("consts::sized").contains('k'), "{measured}");
}
