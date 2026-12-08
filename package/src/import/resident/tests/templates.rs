//! A save's first use of a crate generic with its crate's template rows
//! kept (D1188.1, #2698): the rows' facts read as the parser does, a save
//! with them equals one without them and a fresh compile, and a cell of
//! another format or key is no cell. A crate generic's instance at a
//! program type reads that type through its bounds alone unless its body
//! asks a layout (D1188.3).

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

/// The program that calls `marked` at its enum `Message`, whose variants
/// are `variants`.
fn at_message(variants: &str) -> String {
    format!(
        "// rawr\n#[derive(Clone, Debug)]\nenum Message {{ {variants} }}\n\
         fn main() {{ let _ = more::inner::marked(Message::Tick, None); }}\n"
    )
}

/// What a runner makes of a program that calls `marked`, whose body is
/// `body`, at its enum `Message`, once with the variant `Tick` and once
/// more after a save that adds two variants: the readings and lowerings
/// of `marked`'s instance at `Message` the save made afresh, and whether
/// the save compiles the program a fresh runner compiles. `marked<T>`'s
/// signature names `T` inside the crate type `Mark<T>`, so it is compiled
/// per instance (D629), and the build holds it at none, so it runs from
/// source.
fn variant_added(name: &str, body: &str) -> (Vec<Box<str>>, bool) {
    let growing = Growing::new(name, &at_message("Tick"));
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        format!(
            "pub fn once<T>(value: T) -> T {{ value }}\n\
             pub struct Mark<T>(pub T);\n\
             pub fn marked<T: Clone>(value: T, _mark: Option<Mark<T>>) -> T {{ {body} }}\n"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let (_, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    let instance = |afresh: &[Box<str>]| {
        afresh
            .iter()
            .filter(|made| made.contains("name: \"marked#"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let before = cache.lowerings.afresh().len();
    let first = instance(cache.lowerings.afresh());
    assert!(
        first.iter().any(|made| made.starts_with("read"))
            && first.iter().any(|made| made.starts_with("lowered")),
        "the first compile reads and lowers `marked` at `Message`: {:#?}",
        cache.lowerings.afresh()
    );
    std::fs::write(
        growing.root.join("src/main.rs"),
        at_message("Tick, Typed(String), Count(i64)"),
    )
    .unwrap();
    let (saved, _) = grown(&runner, &mut cache, &growing);
    let again = instance(&cache.lowerings.afresh()[before..]);
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    (again, saved == fresh)
}

/// A save that adds variants to the program's `Message` keeps the
/// reading and the lowering of `marked`'s instance at `Message`, whose
/// body reads it through its bound `Clone` alone, and compiles the
/// program a fresh runner compiles (D1188.3, D1167.2).
#[test]
fn a_crate_generic_at_a_program_enum_through_a_bound_keeps_its_cells_when_a_variant_is_added() {
    let (again, fresh) = variant_added("bounded", "value.clone()");
    assert!(again.is_empty(), "made afresh: {again:#?}");
    assert!(fresh, "the save compiles the program a fresh runner does");
}

/// `marked`'s body that asks a layout, here of `i64`, reads its
/// instance's types through their representation: a save that adds
/// variants to `Message` reads and lowers its instance at `Message` again
/// (D1188.3).
#[test]
fn a_crate_generic_that_asks_a_layout_misses_when_a_variant_is_added() {
    let body = "let _ = std::mem::size_of::<i64>(); value.clone()";
    let (again, fresh) = variant_added("layout", body);
    assert!(
        again.iter().any(|made| made.starts_with("read"))
            && again.iter().any(|made| made.starts_with("lowered")),
        "read and lowered again: {again:#?}"
    );
    assert!(fresh, "the save compiles the program a fresh runner does");
}
