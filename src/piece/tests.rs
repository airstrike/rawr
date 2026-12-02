//! A floor and its pieces built with rustc while this process runs.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A floor with one resident type and one resident function, and the
/// registration macro a runner's floor exports.
const FLOOR: &str = r#"
pub struct Meters(pub u64);

#[inline(never)]
pub fn doubled(meters: &Meters) -> Meters {
    Meters(meters.0 * 2)
}

pub type Adapter = fn(u64) -> u64;

#[repr(C)]
pub struct Registration {
    pub digest: &'static str,
    pub adapters: &'static [Adapter],
}

#[macro_export]
macro_rules! register_piece {
    ($adapters:expr) => {
        #[unsafe(no_mangle)]
        pub extern "Rust" fn rawr_piece_register() -> &'static $crate::Registration {
            static REGISTRATION: $crate::Registration = $crate::Registration {
                digest: env!("RAWR_FLOOR_DIGEST"),
                adapters: $adapters,
            };
            &REGISTRATION
        }
    };
}
"#;

/// A piece whose one adapter calls the floor's function at its type.
const PIECE: &str = r"
#![forbid(unsafe_code)]
fn grown(value: u64) -> u64 {
    floor::doubled(&floor::Meters(value)).0 + 1
}
static ADAPTERS: [floor::Adapter; 1] = [grown];
floor::register_piece!(&ADAPTERS);
";

fn rustc(directory: &Path, arguments: &[&str], digest: Option<&str>) {
    let mut command = Command::new("rustc");
    command.current_dir(directory).args(arguments);
    if let Some(digest) = digest {
        command.env("RAWR_FLOOR_DIGEST", digest);
    }
    let output = command.output().expect("rustc runs");
    assert!(
        output.status.success(),
        "rustc {arguments:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The directory of std's dylib for the `rustc` on the path.
fn std_directory(directory: &Path) -> PathBuf {
    let ask = |argument: &str| {
        let output = Command::new("rustc")
            .current_dir(directory)
            .args(argument.split(' '))
            .output()
            .expect("rustc runs");
        String::from_utf8(output.stdout).expect("rustc answers in UTF-8")
    };
    let host = ask("-vV")
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_owned))
        .expect("rustc names its host");
    PathBuf::from(ask("--print sysroot").trim()).join(format!("lib/rustlib/{host}/lib"))
}

fn library(directory: &Path, name: &str) -> PathBuf {
    directory.join(format!(
        "{}{name}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

/// Build a piece named `name` against the floor in `directory`, with the
/// floor digest `digest`.
fn piece(directory: &Path, name: &str, digest: &str) -> PathBuf {
    let source = directory.join(format!("{name}.rs"));
    std::fs::write(&source, PIECE).expect("the piece's source is written");
    let output = library(directory, name);
    let floor = library(directory, "floor");
    let rpath = |path: &Path| format!("link-arg=-Wl,-rpath,{}", path.display());
    rustc(
        directory,
        &[
            "--edition=2024",
            "--crate-type=dylib",
            "--crate-name",
            name,
            "-C",
            "prefer-dynamic",
            "-C",
            &format!("metadata={name}"),
            "--extern",
            &format!("floor={}", floor.display()),
            "-L",
            &directory.display().to_string(),
            "-C",
            &rpath(directory),
            "-C",
            &rpath(&std_directory(directory)),
            &source.display().to_string(),
            "-o",
            &output.display().to_string(),
        ],
        Some(digest),
    );
    output
}

#[test]
fn a_piece_built_while_the_process_runs_loads_on_its_floors_digest_and_another_is_refused() {
    let directory = std::env::temp_dir().join(format!("rawr-piece-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("the scratch directory is made");
    std::fs::write(directory.join("floor.rs"), FLOOR).expect("the floor's source is written");
    rustc(
        &directory,
        &[
            "--edition=2024",
            "--crate-type=dylib",
            "--crate-name=floor",
            "-C",
            "prefer-dynamic",
            "-C",
            "metadata=floor",
            // Named by `@rpath`, as a runner's floor is, so a piece finds
            // it through its own rpath.
            "-C",
            "rpath",
            "floor.rs",
        ],
        None,
    );
    let floor = super::Digest::new("floor-digest-1");
    let good = piece(&directory, "grown", "floor-digest-1");
    let loaded = super::load::<fn(u64) -> u64>(&good, &floor).expect("the piece loads");
    assert_eq!(loaded.path(), good);
    let [adapter] = loaded.adapters() else {
        panic!("the piece has one adapter");
    };
    assert_eq!(adapter(20), 41);

    let stale = piece(&directory, "stale", "floor-digest-0");
    let refused = super::load::<fn(u64) -> u64>(&stale, &floor)
        .err()
        .expect("a piece of another floor is refused");
    assert!(
        matches!(&refused, super::Error::Digest { piece, .. } if &**piece == "floor-digest-0"),
        "{refused}"
    );
    assert!(refused
        .to_string()
        .contains("built against floor floor-digest-0"));

    let missing = super::load::<fn(u64) -> u64>(&directory.join("absent.dylib"), &floor)
        .err()
        .expect("no file, no piece");
    assert!(matches!(missing, super::Error::Open { .. }), "{missing}");

    super::offer(loaded);
    assert!(super::admitted::<fn(u64) -> u64>().is_empty());
    super::admit();
    let admitted = super::admitted::<fn(u64) -> u64>();
    assert_eq!(admitted.len(), 1);
    assert_eq!(admitted[0][0](1), 3);
    let _ = std::fs::remove_dir_all(&directory);
}
