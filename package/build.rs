use std::env;

fn main() {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    parser_digest();
    build_digest();
}

/// The digests rawr-runtime's build script hands rawr-package's: `parser`
/// and `digest` (its `links` metadata).
fn runtime(key: &str) -> String {
    env::var(format!("DEP_RAWR_RUNTIME_{key}"))
        .expect("rawr-runtime's build script gives its digests to its dependents")
}

/// The digest rawr-resolve's build script hands rawr-package's (its
/// `links` metadata).
fn resolve() -> String {
    env::var("DEP_RAWR_RESOLVE_DIGEST")
        .expect("rawr-resolve's build script gives its digest to its dependents")
}

/// The digest rawr-lower's build script hands rawr-package's (its `links`
/// metadata).
fn lower() -> String {
    env::var("DEP_RAWR_LOWER_DIGEST")
        .expect("rawr-lower's build script gives its digest to its dependents")
}

/// The sources of a parse's cell encoding, beside the runtime's parser
/// sources. A parse cell carries their digest, so a `rawr-package` built
/// from other sources never decodes it (`src/cell.rs`).
const PARSER_SOURCES: &[&str] = &["src/cell.rs"];

/// Each `.rs` file at or below `path`.
fn collect(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("cannot read a rawr source directory") {
            collect(&entry.expect("cannot read a rawr source").path(), files);
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        files.push(path.to_path_buf());
    }
}

/// FNV-1a over the runtime's parser digest, then each of rawr-package's
/// parser sources' path and bytes, in path order.
fn parser_digest() {
    let mut files = Vec::new();
    for source in PARSER_SOURCES {
        println!("cargo:rerun-if-changed={source}");
        collect(std::path::Path::new(source), &mut files);
    }
    files.sort();
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    for byte in runtime("PARSER").bytes() {
        digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    for file in files {
        let bytes = std::fs::read(&file).expect("cannot read a parser source");
        for byte in file.to_string_lossy().bytes().chain(bytes) {
            digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=RAWR_PARSER_DIGEST={digest:016x}");
}

/// The sources of the build a lowering a runner keeps comes from:
/// rawr-package's own, and those of the crates of rawr's workspace it links
/// when they are there. The runtime's, the resolver's and the lowering's
/// come in as their own builds' digests. A kept lowering carries their
/// digest, so a runner linking a rawr built from other sources never decodes
/// it (`lower/src/disk.rs`, #1725).
const BUILD_SOURCES: &[&str] = &[
    "src",
    "../importer/src",
    "../importer/model/src",
    "../importer/vocabulary/src",
    "../codegen/src",
];

/// A digest of the build a kept lowering comes from: the runtime's, the
/// resolver's and the lowering's build digests, rawr-package's sources and
/// those it links, in path order, its enabled features, its target and
/// profile, and the compiler that builds it.
fn build_digest() {
    let mut files = Vec::new();
    for source in BUILD_SOURCES {
        println!("cargo:rerun-if-changed={source}");
        collect(std::path::Path::new(source), &mut files);
    }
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
    mix(runtime("DIGEST").as_bytes());
    mix(resolve().as_bytes());
    mix(lower().as_bytes());
    for file in files {
        mix(file.to_string_lossy().as_bytes());
        mix(&std::fs::read(&file).expect("cannot read a rawr source"));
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
    println!("cargo:rustc-env=RAWR_BUILD_DIGEST={digest:016x}");
}
