//! A save's first use of a crate generic with its crate's template rows
//! kept (D1188.1, #2698): the rows' facts read as the parser does, a save
//! with them equals one without them and a fresh compile, and a cell of
//! another format or key is no cell. A crate generic's instance at a
//! program type reads that type through its bounds alone unless its body
//! asks a layout (D1188.3). A round that needs a crate generic appends
//! what its typed call edges reach in the same batch, as the rounds alone
//! would append it, and no callee the verdict keeps native (D1188.2).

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
/// function a piece appends round by round (D1188.1): `twice` reaches
/// through `again`, which no facade holds, and `again` reaches nothing. A
/// batch that declares `again` beside `twice` (D1188.2) changes nothing:
/// `twice`'s call names `again`'s crate path, which runs from source
/// wherever it is called. Each appended function's read is decided, and
/// is the parser's, batched or not.
#[test]
fn a_row_s_facts_read_as_the_parser_reads_each_appended_function() {
    let growing = growing("templates-facts");
    let home = home(&growing, "facts");
    kept::keep_in(home.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    record(&growing, &home);
    kept::audit();
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    let batched = kept::audited();
    assert!(
        batched.parsed.len() >= 2,
        "the parser read `twice` and `again`: {batched:?}"
    );
    for (key, parsed) in &batched.parsed {
        assert_eq!(
            evaluated(&batched, key),
            Some(*parsed),
            "the row decides `{key}` in a batch as the parser reads it: {batched:?}"
        );
    }
    kept::unbatched(true);
    kept::audit();
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    let audit = kept::audited();
    kept::unbatched(false);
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
/// no cell, and a row whose file's digest has changed is stale: its row is
/// filled again from the crate's source (D1188.1, D1197.1).
#[test]
fn a_cell_of_another_format_key_or_digest_is_ignored() {
    let growing = growing("templates-forged");
    let home = home(&growing, "forged");
    kept::keep_in(home.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    let (crates, parts) = parts(&growing);
    let twice = Place {
        module: vec!["shapes".into()],
        name: "twice".into(),
    };
    let another = template::span::Digest::of(b"another text");
    for (forged, digest, label) in [
        ((template::FORMAT + 1, None), None, "another format"),
        ((template::FORMAT, Some("another")), None, "another key"),
        ((template::FORMAT, None), Some(another), "another digest"),
    ] {
        templates(&growing, &crates, &home).forge(&crates, parts, forged, digest);
        let mut read = templates(&growing, &crates, &home);
        let row = read.row(&crates, parts, &twice).expect("`twice` has a row");
        let text = row.fragment.text().expect("the row's file holds its text");
        assert!(
            text.starts_with("pub fn twice"),
            "a cell of {label} is filled again: {text:?}"
        );
        read.unwritten().write();
    }
    let kept = std::fs::read(templates(&growing, &crates, &home).file(&crates, parts)).unwrap();
    assert!(
        !kept.windows(12).any(|window| window == b"pub fn twice"),
        "the cell keeps where `twice` is, never its text (D1197.1)"
    );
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
/// per instance (D629), and the build holds it at `i32` alone, so it runs
/// from source at `Message`. Holding it there holds `Mark`, which the
/// program's `marked` names as the build's.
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
            account::Native::transform(super::holding_marked_at_i32()),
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

/// The fixture of a chain of three crate generics, each calling the next
/// at its caller's `T`: `twice` calls `crate::boxes::again`, which calls
/// `more::inner::once`. The build holds none of them.
fn chained(name: &str) -> Growing {
    let growing = Growing::with_twice(name, USES, "(crate::boxes::again(value.clone()), value)");
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}pub fn again<T>(value: T) -> T {{ more::inner::once(value) }}\n"),
    )
    .unwrap();
    growing
}

/// Writes rustc's record of `parts`'s calls into the store of `home`:
/// `twice` calls `again` at its `T`, and `again` calls `more`'s `once` at
/// its `T`.
fn chain_record(growing: &Growing, home: &std::path::Path) {
    let (crates, parts) = parts(growing);
    let file = templates(growing, &crates, home).record_file(&crates, parts);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        "parts::shapes::twice@src/shapes.rs:1:1\tparts::boxes::again@src/boxes.rs:6:1\tT\t\t\n\
         parts::boxes::again@src/boxes.rs:6:1\tmore::inner::once@src/inner.rs:1:1\tT\t\t\n",
    )
    .unwrap();
}

/// A save's outcome: the program it compiled, the records it kept and the
/// instance rounds its compiles' reveals took, by their steps.
struct Saved {
    program: String,
    records: String,
    rounds: usize,
}

/// What a save that first uses `twice` compiles, from a runner `owner`
/// makes that compiled the program before it, its rows kept in `home`,
/// batching unless `unbatched`.
fn chain_saved(
    growing: &Growing,
    (owner, home): (&dyn Fn() -> Owner, std::path::PathBuf),
    unbatched: bool,
) -> Saved {
    let main = growing.root.join("src/main.rs");
    kept::keep_in(home);
    kept::unbatched(unbatched);
    let owner = owner();
    let mut cache = Cache::new();
    std::fs::write(&main, BEFORE).unwrap();
    let _ = grown(&owner, &mut cache, growing);
    std::fs::write(&main, USES).unwrap();
    let collect = rawr_resolve::steps::Collect::begin("save");
    let (program, records) = grown(&owner, &mut cache, growing);
    let rounds = rawr_resolve::steps::named()
        .iter()
        .filter(|step| **step == "reveal › instance round: interface")
        .count();
    drop(collect);
    kept::unbatched(false);
    Saved {
        program,
        records,
        rounds,
    }
}

/// A save's first use of `twice`, whose body calls `again` of another
/// module, whose body calls `more`'s `once`, each at its caller's `T`
/// and none held by the build (D1188.2): the round that needs `twice`
/// appends `again` and `once` with it by their typed edges, so the save
/// takes fewer instance rounds than the rounds alone take, and compiles
/// what they compile and what a fresh runner compiles.
#[test]
fn a_chain_of_crate_generics_joins_in_one_batch_and_takes_fewer_rounds() {
    let growing = chained("chain");
    let home = home(&growing, "chain");
    kept::keep_in(home.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    chain_record(&growing, &home);
    let batched = chain_saved(&growing, (&owner, home.clone()), false);
    assert_eq!(batched.records, "", "the save grew nothing");
    for declared in [
        "__rawr_crate__parts__shapes::twice",
        "__rawr_crate__parts__boxes::again",
        "__rawr_crate__more__inner::once",
    ] {
        assert!(
            batched.program.contains(declared),
            "{declared} runs from source: {}",
            batched.program
        );
    }
    let unbatched = chain_saved(&growing, (&owner, home), true);
    assert!(
        batched.rounds < unbatched.rounds,
        "batched in {} rounds, the rounds alone in {}",
        batched.rounds,
        unbatched.rounds
    );
    assert_eq!(batched.program, unbatched.program);
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(batched.program, fresh);
}

/// A crate function's generic read finds what it calls from source at any
/// types: with no record of rustc's calls, the piece of each link of a
/// chain joins a round before the instance that calls it is read, so the
/// save takes fewer rounds than the readings of its instances alone take,
/// and compiles what they compile.
#[test]
fn a_template_s_own_calls_join_before_its_instance_is_read() {
    let growing = chained("ahead");
    let home = home(&growing, "ahead");
    let ahead = chain_saved(&growing, (&owner, home.clone()), false);
    let alone = chain_saved(&growing, (&owner, home), true);
    assert!(
        ahead.rounds < alone.rounds,
        "{} rounds, its instances' readings alone {}",
        ahead.rounds,
        alone.rounds
    );
    assert_eq!(ahead.program, alone.program);
    assert_eq!(ahead.records, alone.records);
}

/// Two functions of one crate module that a save first uses each join as
/// a piece of the module: the second takes the module's `use`s as the
/// first bound them, which the piece binds again under test and compares,
/// and the save compiles what a fresh runner does.
#[test]
fn the_pieces_of_one_module_share_its_bindings() {
    let uses = "// rawr\nuse parts::shapes::{thrice, twice};\n\
                fn main() { let _ = twice(1i64); let _ = thrice(2i64); }\n";
    let growing = Growing::new("shared", uses);
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "use crate::boxes;\nuse more::inner;\n\
         pub fn twice<T>(value: T) -> T { value }\n\
         pub fn thrice<T>(value: T) -> T { value }\n",
    )
    .unwrap();
    kept::keep_in(home(&growing, "shared"));
    let main = growing.root.join("src/main.rs");
    let owner = owner();
    let mut cache = Cache::new();
    std::fs::write(&main, BEFORE).unwrap();
    let _ = grown(&owner, &mut cache, &growing);
    std::fs::write(&main, uses).unwrap();
    crate::resolution::pieced::shared();
    let (saved, _) = grown(&owner, &mut cache, &growing);
    assert_eq!(
        crate::resolution::pieced::shared(),
        1,
        "`shapes`'s second piece takes the bindings of its first"
    );
    let (fresh, _) = grown(&self::owner(), &mut Cache::new(), &growing);
    assert_eq!(saved, fresh);
}

/// A save's bodies are read and lowered on as many threads as the machine
/// runs, and its program is the one a compile on one thread makes, in as
/// many rounds.
#[test]
fn a_save_compiles_on_several_threads_what_it_compiles_on_one() {
    let growing = chained("waves");
    let home = home(&growing, "waves");
    let beside = chain_saved(&growing, (&owner, home.clone()), true);
    let alone = rawr_lower::fixtures::alone(|| chain_saved(&growing, (&owner, home.clone()), true));
    assert_eq!(beside.program, alone.program);
    assert_eq!(beside.records, alone.records);
    assert_eq!(beside.rounds, alone.rounds);
}

/// A carrier that holds the use of `again` at `i64` a program calling it
/// makes against [`Growing::engine_chaining`], and nothing else: the
/// build holds `again` at `i64`, and `twice` at no instance.
fn holding_again(growing: &Growing) -> Vec<u8> {
    use rawr_import_model::runner::manifest;
    let main = growing.root.join("src/main.rs");
    let saved = std::fs::read_to_string(&main).unwrap();
    std::fs::write(
        &main,
        "// rawr\nfn main() { let _ = parts::boxes::again(1i64); }\n",
    )
    .unwrap();
    let output = crate::compile::captured::Output::transform_plain(
        crate::Compiler::new(&Growing::engine_chaining()),
        &growing.snapshot(),
        &mut rawr_runtime::host::TestImportAllocation::default(),
        None,
    )
    .unwrap_or_else(|error| panic!("the held program compiles: {error:?}"));
    std::fs::write(&main, saved).unwrap();
    let imported = &output.imported;
    let again = imported
        .uses
        .iter()
        .find(|used| used.selector == super::chain_selector("boxes::again"))
        .expect("the held program calls `again`");
    let path = rawr_runtime::host::path::public(&again.path).into_owned();
    let impls = crate::import::crossing_impls(
        &again.types,
        &imported.impls,
        imported.programs.source(again.source),
    );
    let facts = crate::crate_source::verdict::facts(again, &path, &impls);
    manifest::carrier_fixture_covering(&[([1; 32], [0; 32], 0)], &[(0, facts)])
}

/// The fixture whose `twice<T>(T) -> T` calls `crate::boxes::again` at its
/// `T`, with rustc's record of that call kept in its home, and the home.
fn native_edge(name: &str) -> (Growing, std::path::PathBuf) {
    let growing = Growing::new(name, USES);
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn twice<T>(value: T) -> T { crate::boxes::again(value) }\n",
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}pub fn again<T>(value: T) -> T {{ value }}\n"),
    )
    .unwrap();
    let home = home(&growing, "edge");
    kept::keep_in(home.clone());
    let _ = grown(&owner(), &mut Cache::new(), &growing);
    let (crates, parts) = parts(&growing);
    let file = templates(&growing, &crates, &home).record_file(&crates, parts);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        "parts::shapes::twice@src/shapes.rs:1:1\tparts::boxes::again@src/boxes.rs:6:1\tT\t\t\n",
    )
    .unwrap();
    (growing, home)
}

/// A save that first uses `twice` at `i64`, which the build holds at no
/// instance, whose body calls `again` at its `T`, which the build holds
/// at `i64` (D1188.2): the edge's callee at `i64` stays native by the
/// verdict, so the batch appends no piece of it, and the save compiles
/// what the rounds alone and a fresh runner compile.
#[test]
fn an_edge_whose_callee_the_verdict_keeps_native_is_not_appended() {
    let (growing, home) = native_edge("edge-native");
    let carrier = holding_again(&growing);
    let owner = || {
        Owner::new(
            Growing::engine_chaining(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    let batched = chain_saved(&growing, (&owner, home.clone()), false);
    assert_eq!(batched.records, "", "the save grew nothing");
    let program = &batched.program;
    assert!(
        program.contains("__rawr_crate__parts__shapes::twice"),
        "`twice` runs from source: {program}"
    );
    assert!(
        program.contains("rawr.intrinsic.parts::boxes::again")
            && !program.contains("__rawr_crate__parts__boxes::again"),
        "`again` at `i64` is the native call, and no piece declares it: {program}"
    );
    let unbatched = chain_saved(&growing, (&owner, home), true);
    assert_eq!(batched.program, unbatched.program);
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(batched.program, fresh);
}

/// [`an_edge_whose_callee_the_verdict_keeps_native_is_not_appended`]
/// where the build holds `again` at no instance: the verdict runs the
/// edge's callee at `i64` from source, so the batch appends its piece
/// with `twice`'s, in fewer instance rounds than the rounds alone take,
/// and the save compiles what they compile and a fresh runner compiles.
#[test]
fn an_edge_whose_callee_the_verdict_runs_from_source_joins_the_batch() {
    let (growing, home) = native_edge("edge-source");
    let owner = || {
        Owner::new(
            Growing::engine_chaining(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let batched = chain_saved(&growing, (&owner, home.clone()), false);
    assert_eq!(batched.records, "", "the save grew nothing");
    assert!(
        batched
            .program
            .contains("__rawr_crate__parts__boxes::again"),
        "`again` at `i64` runs from source: {}",
        batched.program
    );
    let unbatched = chain_saved(&growing, (&owner, home), true);
    assert!(
        batched.rounds < unbatched.rounds,
        "batched in {} rounds, the rounds alone in {}",
        batched.rounds,
        unbatched.rounds
    );
    assert_eq!(batched.program, unbatched.program);
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(batched.program, fresh);
}

/// What an audit's facts say of `key`'s read, evaluated as a round does
/// (`rawr_lower::Erased::reaches`): it reaches where a call the build
/// decides reaches, or where a function of its module it calls at its
/// parameters is compiled per instance, as the parser found that one
/// reaching. `None` where the facts left the read to the parser.
fn evaluated(audit: &kept::Audit, key: &str) -> Option<bool> {
    let derived = audit.derived.get(key)?.as_ref()?;
    let module = key.rsplit_once("::").map_or("", |(module, _)| module);
    Some(
        derived.reaches
            || derived
                .siblings
                .iter()
                .any(|name| audit.parsed.get(&format!("{module}::{name}")) == Some(&true)),
    )
}

/// A save that first uses `twice` at `i64`, whose body calls `again` of
/// another module at its `T`, where a facade holds `again` at no
/// instance (D1188.1, D1188.2): the verdict runs `again` from source, so
/// the batch declares it beside `twice`. The facts still decide `twice`,
/// whose call names `again`'s crate path, which reaches at its
/// parameter, and `again`, as the parser reads them. A save whose facts
/// decide compiles what a save whose parser reads compiles, and a fresh
/// runner.
#[test]
fn another_module_s_held_function_a_batch_declares_is_decided_as_the_parser_reads_it() {
    let (growing, home) = native_edge("edge-audit");
    let owner = || {
        Owner::new(
            Growing::engine_chaining(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    kept::audit();
    let audited = chain_saved(&growing, (&owner, home.clone()), false);
    let audit = kept::audited();
    assert!(
        audited
            .program
            .contains("__rawr_crate__parts__boxes::again"),
        "the batch declares `again`: {}",
        audited.program
    );
    assert!(
        audit
            .parsed
            .iter()
            .any(|(key, reaches)| key.ends_with("::twice") && *reaches),
        "`twice` reaches: {audit:?}"
    );
    for (key, parsed) in &audit.parsed {
        assert_eq!(
            evaluated(&audit, key),
            Some(*parsed),
            "the row decides `{key}` as the parser reads it: {audit:?}"
        );
    }
    let decided = kept::decided();
    let saved = chain_saved(&growing, (&owner, home), false);
    assert!(
        kept::decided() >= decided + 2,
        "the rows decided `twice` and `again`"
    );
    assert_eq!(saved.program, audited.program);
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(saved.program, fresh);
}
