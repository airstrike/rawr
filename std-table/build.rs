use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    // Naming any path stops Cargo rerunning this script when it changes
    // itself, so it names itself too.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");
    let mut files = Vec::new();
    collect(Path::new("src"), &mut files);
    files.sort();
    let mut digest = 0xcbf2_9ce4_8422_2325_u64;
    // Eight bytes at a time: the tables are megabytes.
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
        mix(&fs::read(&file).expect("cannot read a std table"));
    }
    // The tables' digest (D1173.5): every file of `src`, in path order, the
    // `.tsv` tables and `TOOLCHAIN` with the code that includes them.
    // rawr-package's build script reads it as `DEP_RAWR_STD_TABLE_DIGEST`
    // and folds it into the digest of the build that a kept lowering
    // carries.
    println!("cargo:digest={digest:016x}");
}

/// Each file at or below `path`.
fn collect(path: &Path, files: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("cannot read the std table directory") {
            collect(&entry.expect("cannot read a std table").path(), files);
        }
    } else {
        files.push(path.to_path_buf());
    }
}
