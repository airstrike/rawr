use std::{
    env,
    fs::File,
    io::{Read, Write},
};

fn main() {
    // Tell Cargo that if the given environment variable changes, to rerun this build script.
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build.template");
    println!("cargo:rerun-if-env-changed=RAWR_AHASH_SEED");
    println!("cargo:rerun-if-env-changed=RAWR_HASHING_SEED");
    parser_digest();
    build_digest();
    let mut contents = String::new();

    File::open("build.template")
        .expect("cannot open `build.template`")
        .read_to_string(&mut contents)
        .expect("cannot read from `build.template`");

    let seed = env::var("RAWR_HASHING_SEED")
        .or_else(|_| env::var("RAWR_AHASH_SEED"))
        .map_or_else(|_| "None".into(), |s| format!("Some({s})"));

    contents = contents.replace("{{HASHING_SEED}}", &seed);

    // Rewriting identical bytes would still signal a source change to every
    // watcher of this crate, such as a running Rawr application.
    let target = "src/config/hashing_env.rs";
    if std::fs::read(target).is_ok_and(|current| current == contents.as_bytes()) {
        return;
    }
    File::create(target)
        .expect("cannot create `hashing_env.rs`")
        .write_all(contents.as_bytes())
        .expect("cannot write to `config/hashing_env.rs`");
}

/// The runtime's sources a parse comes from. rawr-package's build adds its
/// cell encoding's, and a parse cell carries their digest, so a
/// `rawr-package` built from other sources never decodes it
/// (`package/src/cell.rs`).
const PARSER_SOURCES: &[&str] = &[
    "src/ast",
    "src/frontmatter.rs",
    "src/item",
    "src/item.rs",
    "src/parse.rs",
    "src/parser",
    "src/parser.rs",
    "src/source.rs",
    "src/tokenizer.rs",
    "src/types/position.rs",
];

/// Each `.rs` file at or below `path`.
fn collect(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("cannot read a runtime source directory") {
            collect(&entry.expect("cannot read a runtime source").path(), files);
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        files.push(path.to_path_buf());
    }
}

/// FNV-1a over each parser source's path and bytes, in path order, which
/// rawr-package's build script reads as `DEP_RAWR_RUNTIME_PARSER`.
fn parser_digest() {
    let mut files = Vec::new();
    for source in PARSER_SOURCES {
        println!("cargo:rerun-if-changed={source}");
        collect(std::path::Path::new(source), &mut files);
    }
    files.sort();
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    for file in files {
        let bytes = std::fs::read(&file).expect("cannot read a parser source");
        for byte in file.to_string_lossy().bytes().chain(bytes) {
            digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    println!("cargo:parser={digest:016x}");
}

/// A digest of the runtime's own build (D1168.4): its sources, in path
/// order, its enabled features, its target and profile, and the compiler
/// that builds it. Only the runtime's own sources change it. rawr-package's
/// build script reads it as `DEP_RAWR_RUNTIME_DIGEST` and folds it into the digest
/// of the build that a kept lowering carries.
fn build_digest() {
    let mut files = Vec::new();
    println!("cargo:rerun-if-changed=src");
    collect(std::path::Path::new("src"), &mut files);
    // The field tokens `scope` re-exports are the runtime's too (D1194).
    println!("cargo:rerun-if-changed=../field/src");
    collect(std::path::Path::new("../field/src"), &mut files);
    files.sort();
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    // Eight bytes at a time: the sources are many megabytes.
    let mut mix = |bytes: &[u8]| {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            digest = (digest ^ u64::from_le_bytes(*word)).wrapping_mul(0x0100_0000_01b3);
        }
        for &byte in rest {
            digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        digest = (digest ^ bytes.len() as u64).wrapping_mul(0x0100_0000_01b3);
    };
    for file in files {
        mix(file.to_string_lossy().as_bytes());
        mix(&std::fs::read(&file).expect("cannot read a runtime source"));
    }
    let mut features = env::vars()
        .filter_map(|(name, _)| name.strip_prefix("CARGO_FEATURE_").map(str::to_owned))
        .collect::<Vec<_>>();
    features.sort();
    for feature in &features {
        mix(feature.as_bytes());
    }
    for name in ["TARGET", "PROFILE", "CARGO_CFG_DEBUG_ASSERTIONS"] {
        mix(env::var(name).unwrap_or_default().as_bytes());
    }
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = std::process::Command::new(rustc)
        .arg("-vV")
        .output()
        .map(|output| output.stdout)
        .unwrap_or_default();
    mix(&version);
    println!("cargo:digest={digest:016x}");
}
