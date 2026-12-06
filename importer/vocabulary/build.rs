use std::env;

fn main() {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    build_digest();
}

/// Each `.rs` file at or below `path`.
fn collect(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("cannot read a vocabulary source directory") {
            collect(
                &entry.expect("cannot read a vocabulary source").path(),
                files,
            );
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        files.push(path.to_path_buf());
    }
}

/// A digest of the importer vocabulary's own build (D1168.4, D1172.6): its
/// sources, in path order, its enabled features, its target and profile,
/// and the compiler that builds it. Only the vocabulary's own sources change
/// it. rawr-package's build script reads it as
/// `DEP_RAWR_IMPORT_VOCABULARY_DIGEST` and folds it into the digest of the build
/// that a kept lowering carries (D1171 condition 4).
fn build_digest() {
    let mut files = Vec::new();
    println!("cargo:rerun-if-changed=src");
    collect(std::path::Path::new("src"), &mut files);
    files.sort();
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    // Eight bytes at a time: the sources are megabytes.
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
        mix(&std::fs::read(&file).expect("cannot read a vocabulary source"));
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
