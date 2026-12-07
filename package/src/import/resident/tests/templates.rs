//! A save's first use of a crate generic with its crate's template rows
//! kept (D1188.1, #2698): the rows' facts read as the parser does, a save
//! with them equals one without them and a fresh compile, and a cell of
//! another format or key is no cell.

use super::{account, grown, Cache, Growing, Owner, BOXED};
use crate::crate_source::index::scope::Crates;
use crate::crate_source::template::{self, tests as kept, Place, Templates};

/// The program that first uses `twice`, whose body calls `again` of
/// another module of its crate, which no facade holds.
const USES: &str = "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n";

/// The program before its save, which uses no crate generic.
const BEFORE: &str = "// rawr\nfn main() { let _ = 1i64; }\n";

/// The fixture: `twice` calls `crate::boxes::again` and `value.clone()`.
fn growing(name: &str) -> Growing {
    let growing = Growing::with_twice(name, USES, "(crate::boxes::again(value.clone()), value)");
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}pub fn again<T>(value: T) -> T {{ value }}\n"),
    )
    .unwrap();
    growing
}

fn owner() -> Owner {
    Owner::new(
        Growing::engine(),
        account::Native::transform(account::fixtures::carrier()),
    )
}

/// The crates of `growing`'s graph, and its package `parts`, by its index.
fn parts(growing: &Growing) -> (Crates, usize) {
    let manifest = growing.root.join("Cargo.toml");
    let graph = crate::crate_source::located::graph(&manifest).expect("the fixture has a graph");
    let crates = Crates::new(graph, &[], None).expect("the fixture has a root package");
    let parts = crates
        .graph()
        .library_named("parts")
        .expect("the fixture has `parts`");
    (crates, parts)
}

/// The cells of `growing`'s crates kept in `home`.
fn templates(growing: &Growing, crates: &Crates, home: &std::path::Path) -> Templates {
    let manifest = growing.root.join("Cargo.toml");
    Templates::new(template::linked(crates, &manifest), &growing.root, home)
}

/// Writes rustc's record of `parts`'s calls (D1131.1), as the
/// authoritative build does, into the store of `home`: `twice` calls
/// `again` and `Clone::clone` at its `T`, and `again` calls nothing.
fn record(growing: &Growing, home: &std::path::Path) {
    let (crates, parts) = parts(growing);
    let file = templates(growing, &crates, home).record_file(&crates, parts);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        "parts::shapes::twice@src/shapes.rs:1:1\tparts::boxes::again@src/boxes.rs:6:1\tT\t\t\n\
         parts::shapes::twice@src/shapes.rs:1:1\tcore::clone::Clone::clone@src/clone.rs:1:1\tT\t&T\t\n",
    )
    .unwrap();
}

/// A home of the test's own, empty.
fn home(growing: &Growing, name: &str) -> std::path::PathBuf {
    let home = growing.root.join(format!("home-{name}"));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    home
}

/// The facts a row derives read as the parser's erased read reads each
/// function a piece appends (D1188.1): `twice` reaches through `again`,
/// which no facade holds, and `again` reaches nothing.
#[test]
fn a_row_s_facts_read_as_the_parser_reads_each_appended_function() {
    let growing = growing("templates-facts");
    let home = home(&growing, "facts");
    kept::keep_in(home.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    record(&growing, &home);
    kept::audit();
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    let audit = kept::audited();
    assert!(
        audit.parsed.len() >= 2,
        "the parser read `twice` and `again`: {audit:?}"
    );
    for (key, parsed) in &audit.parsed {
        let derived = audit
            .derived
            .get(key)
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("the row decides `{key}`: {audit:?}"));
        assert!(derived.siblings.is_empty(), "no call is a sibling's");
        assert_eq!(
            derived.reaches, *parsed,
            "the row reads `{key}` as the parser does"
        );
    }
    assert!(
        audit
            .parsed
            .iter()
            .any(|(key, reaches)| key.ends_with("::twice") && *reaches),
        "`twice` reaches: {audit:?}"
    );
}

/// A save that first uses `twice` with its crate's rows kept compiles the
/// program a save without them compiles, and a fresh runner, in one
/// compile (D1188.1).
#[test]
fn a_first_use_with_rows_kept_equals_one_without_them_and_a_fresh_compile() {
    let growing = growing("templates-save");
    let main = growing.root.join("src/main.rs");
    let saved = |home: std::path::PathBuf| {
        kept::keep_in(home);
        let owner = owner();
        let mut cache = Cache::new();
        std::fs::write(&main, BEFORE).unwrap();
        let _ = grown(&owner, &mut cache, &growing);
        std::fs::write(&main, USES).unwrap();
        grown(&owner, &mut cache, &growing)
    };
    let rows = home(&growing, "rows");
    kept::keep_in(rows.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    record(&growing, &rows);
    let decided = kept::decided();
    let (with_rows, records) = saved(rows);
    assert_eq!(records, "", "the save grew nothing");
    assert!(
        kept::decided() >= decided + 2,
        "the rows decided `twice` and `again`"
    );
    let decided = kept::decided();
    let (without, _) = saved(home(&growing, "none"));
    assert_eq!(
        kept::decided(),
        decided,
        "no row was kept to decide anything"
    );
    assert_eq!(with_rows, without);
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(with_rows, fresh);
}

/// A cell kept under another format, or another crate's key, is read as
/// no cell: its row is filled again from the crate's source (D1188.1).
#[test]
fn a_cell_of_another_format_or_key_is_ignored() {
    let growing = growing("templates-forged");
    let home = home(&growing, "forged");
    kept::keep_in(home.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    let (crates, parts) = parts(&growing);
    let twice = Place {
        module: vec!["shapes".into()],
        name: "twice".into(),
    };
    for (forged, label) in [
        ((template::FORMAT + 1, None), "another format"),
        ((template::FORMAT, Some("another")), "another key"),
    ] {
        templates(&growing, &crates, &home).forge(&crates, parts, forged, "forged");
        let mut read = templates(&growing, &crates, &home);
        let row = read.row(&crates, parts, &twice).expect("`twice` has a row");
        assert!(
            row.fragment.text.starts_with("pub fn twice"),
            "a cell of {label} is no cell: {:?}",
            row.fragment.text
        );
    }
}
