use std::path::{Path, PathBuf};

use super::Reach;
use crate::crate_source::index::scope::Crates;
use crate::crate_source::located;

/// A fresh copy of the crossing fixture's crates with `main` as the
/// program, in a directory of its own.
fn fixture(name: &str, main: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    crate::crate_source::fixture::copy_crossing(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    root
}

/// What the program `main` reaches of the fixture's crates, each item as
/// `module::name`, with `+` when it runs from source.
fn reached(name: &str, main: &str) -> Vec<String> {
    walked(name, main, Reach::of)
}

/// [`reached`], through the walk `walk`.
fn walked(name: &str, main: &str, walk: fn(&Crates) -> Reach) -> Vec<String> {
    let root = fixture(name, main);
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let reach = walk(&crates);
    let _ = std::fs::remove_dir_all(&root);
    let mut items = reach
        .items
        .iter()
        .map(|item| {
            let mut path = item.canonical.module.clone();
            path.push(item.canonical.name.clone());
            format!("{}{}", path.join("::"), if item.generic { "+" } else { "" })
        })
        .collect::<Vec<_>>();
    items.sort();
    items
}

/// The tinted program reaches the generic functions it calls and the
/// generic method of a concrete type it calls on a value, each from
/// source, and the concrete helper a generic body calls, native. A generic
/// item it names nowhere stays unreached, though its module is reached.
#[test]
fn a_program_reaches_the_generic_items_its_paths_and_calls_mean() {
    let main =
        include_str!("../../../../import-cli/tests/fixtures/crossing/variants/tinted_shaded.rs");
    let items = reached("tinted", main);
    for expected in [
        "tinted::shade+",
        "tinted::draw+",
        "tinted::coats+",
        "tinted::darken",
        "tinted::plain",
        "tinted::Canvas",
        "tinted::Style",
    ] {
        assert!(
            items.iter().any(|item| item == expected),
            "{expected} in {items:#?}"
        );
    }
    assert!(
        items
            .iter()
            .any(|item| item.starts_with("tinted::impl#") && item.ends_with("::retinted+")),
        "{items:#?}"
    );
    for unreached in ["tinted::tallied+", "tinted::Tallied+"] {
        assert!(
            !items.iter().any(|item| item == unreached),
            "{unreached} in {items:#?}"
        );
    }
    // `Tally::of` is a generic method of the module, which no call names.
    assert!(
        !items.iter().any(|item| item.ends_with("::of+")),
        "{items:#?}"
    );
}

/// The linked set's walk reaches the generic functions the tinted program
/// calls, but never what their bodies name: the concrete helper `shade`
/// calls is native code's, as a generic body rule C holds native is.
#[test]
fn the_linked_walk_reads_no_crate_body() {
    let main =
        include_str!("../../../../import-cli/tests/fixtures/crossing/variants/tinted_shaded.rs");
    let items = walked("linked", main, Reach::linked);
    for expected in ["tinted::shade+", "tinted::draw+"] {
        assert!(
            items.iter().any(|item| item == expected),
            "{expected} in {items:#?}"
        );
    }
    assert!(
        !items.iter().any(|item| item == "tinted::darken"),
        "{items:#?}"
    );
}

/// The configuration's walk (D1121.5) reaches the generic items of the
/// program's direct dependencies whether the program names them or not,
/// and what their bodies name, as the concrete helper `darken` that
/// `shade` calls.
#[test]
fn the_configured_walk_reaches_what_no_program_names() {
    let main =
        include_str!("../../../../import-cli/tests/fixtures/crossing/variants/tinted_shaded.rs");
    let items = walked("configured", main, Reach::configured);
    for expected in ["tinted::shade+", "tinted::draw+", "tinted::darken"] {
        assert!(
            items.iter().any(|item| item == expected),
            "{expected} in {items:#?}"
        );
    }
    // `Tally::of` is a generic method of the module, which no call names.
    assert!(
        items.iter().any(|item| item.ends_with("::of+")),
        "{items:#?}"
    );
}

/// Each module a direct dependency lets the program name is spelled by
/// every path that names it there (D1123.1): `parts`' root through
/// `events`' `pub use parts as core;`, its `tally` through `pub use
/// parts::tally;` too, and a module below the root through the root's
/// spelling.
#[test]
fn a_module_is_spelled_by_each_path_a_dependency_names_it_by() {
    let root = fixture("spellings", "fn main() {}\n");
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let program = graph.root_package().unwrap();
    let named = graph
        .dependencies_of(program)
        .map(|(name, index)| (name.to_owned(), index))
        .collect::<Vec<_>>();
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, "fn main() {}\n")], None).unwrap();
    let spellings = crates
        .spellings(named)
        .into_iter()
        .map(|(module, paths)| {
            let package = crates.package(module.package);
            let own = package.modules[module.module].path.join("::");
            let paths = paths.iter().map(|path| path.join("::")).collect::<Vec<_>>();
            (format!("{}:{own}", module.package), paths)
        })
        .collect::<Vec<_>>();
    let _ = std::fs::remove_dir_all(&root);
    let spelled = |path: &str| {
        spellings
            .iter()
            .find(|(_, paths)| paths.iter().any(|spelled| spelled == path))
            .unwrap_or_else(|| panic!("{path} in {spellings:#?}"))
    };
    let (tally, tally_paths) = spelled("events::tally");
    assert!(tally.ends_with(":tally"), "{tally}");
    assert!(
        tally_paths.contains(&"events::core::tally".to_owned()),
        "{tally_paths:?}"
    );
    assert!(spelled("events::core").0.ends_with(':'));
    assert!(spelled("events::core::graphics::color")
        .0
        .ends_with(":graphics::color"));
    // `made` is private: it is spelled only through its glob's names.
    assert!(spellings
        .iter()
        .all(|(_, paths)| paths.iter().all(|path| path != "events::made")));
}

/// What the program at `$RAWR_REACH_PROJECT` (a Cargo package whose
/// program is `src/main.rs`, or the file `$RAWR_REACH_MAIN`) reaches,
/// with the time it took, each package's index kept under
/// `$RAWR_REACH_STORE` when it is set, through the linked set's walk when
/// `$RAWR_REACH_LINKED` is set, or the configuration's (D1121.5) when
/// `$RAWR_REACH_CONFIGURED` is, or the prepared walk over the packages
/// that one reaches when `$RAWR_REACH_PREPARED` is, or from every
/// nameable item (D1123) when `$RAWR_REACH_NAMEABLE` is, or rule C's flags
/// (D1125.8) into the file `$RAWR_REACH_RULE_C` names. A measurement,
/// run by hand.
#[test]
#[ignore = "measures a project named by the environment"]
fn measure() {
    let Some(project) = std::env::var_os("RAWR_REACH_PROJECT") else {
        return;
    };
    let project = PathBuf::from(project);
    let main = std::env::var_os("RAWR_REACH_MAIN")
        .map_or_else(|| project.join("src/main.rs"), PathBuf::from);
    let text = std::fs::read_to_string(&main).unwrap();
    let store = std::env::var_os("RAWR_REACH_STORE").map(PathBuf::from);
    let started = std::time::Instant::now();
    let graph = located::graph(&project.join("Cargo.toml")).expect("cargo metadata");
    let graphed = started.elapsed();
    let crates = Crates::new(graph.clone(), &[(Vec::new(), main, &text)], store).unwrap();
    if let Some(out) = std::env::var_os("RAWR_REACH_RULE_C") {
        measure_rule_c(&crates, Path::new(&out));
        eprintln!(
            "rule C measured in {:.3} s",
            started.elapsed().as_secs_f64()
        );
        return;
    }
    let reach = if std::env::var_os("RAWR_REACH_PREPARED").is_some() {
        // The prepared walk over every package the configuration's walk
        // reaches a from-source item of (D1122.4's third measurement).
        let within = Reach::configured(&crates)
            .items
            .iter()
            .filter(|item| item.generic)
            .filter_map(|item| graph.index_of(&item.canonical.package))
            .collect::<std::collections::BTreeSet<_>>();
        eprintln!(
            "configured walk {:.3} s, {} packages",
            (started.elapsed() - graphed).as_secs_f64(),
            within.len()
        );
        Reach::prepared(&crates, &within, None, None)
    } else if std::env::var_os("RAWR_REACH_NAMEABLE").is_some() {
        Reach::nameable(&crates)
    } else if std::env::var_os("RAWR_REACH_CONFIGURED").is_some() {
        Reach::configured(&crates)
    } else if std::env::var_os("RAWR_REACH_LINKED").is_some() {
        Reach::linked(&crates)
    } else {
        Reach::of(&crates)
    };
    let reached = started.elapsed();
    // D1130.2's fixed instances and D1130.3's shape closure.
    let plans = reach
        .instances
        .iter()
        .filter(|instanced| instanced.impl_.starts_with("dyn#"))
        .count();
    eprintln!(
        "{} impls at fixed instances and {plans} trait object plans, {} members",
        reach.instances.len() - plans,
        reach
            .instances
            .iter()
            .map(|instanced| instanced.members.len())
            .sum::<usize>()
    );
    let concrete = reach
        .shapes
        .iter()
        .filter(|shaped| !shaped.generic)
        .collect::<Vec<_>>();
    eprintln!(
        "shape closure: {} types ({} concrete), {} entries ({} of concrete types), {} enums",
        reach.shapes.len(),
        concrete.len(),
        reach
            .shapes
            .iter()
            .map(super::shape::Shaped::entries)
            .sum::<usize>(),
        concrete
            .iter()
            .map(|shaped| shaped.entries())
            .sum::<usize>(),
        reach
            .shapes
            .iter()
            .filter(|shaped| shaped.kind == crate::crate_source::index::package::Kind::Enum)
            .count()
    );
    if let Some(out) = std::env::var_os("RAWR_REACH_INSTANCES") {
        let mut lines = reach
            .instances
            .iter()
            .map(|instanced| format!("{:?}", instanced))
            .chain(reach.shapes.iter().map(|shaped| {
                format!(
                    "shape {}::{} {:?} {:?}",
                    shaped.canonical.module.join("::"),
                    shaped.canonical.name,
                    shaped.kind,
                    shaped.variants
                )
            }))
            .collect::<Vec<_>>();
        lines.sort();
        std::fs::write(out, lines.join("\n")).unwrap();
    }
    let (lookups, foreign) = crates.lookups_kept();
    eprintln!("{lookups} lookups kept, {foreign} made from another module");
    let mut by_package = std::collections::BTreeMap::<String, (usize, usize)>::new();
    let mut files = std::collections::BTreeSet::new();
    let mut from_source = 0;
    // Each from-source item rawr's parser can't read on its own: a member
    // in an impl of its own, as written.
    let engine = rawr_runtime::Engine::new_raw();
    let features = rawr_runtime::features::Enabled::default();
    let mut unreadable = Vec::new();
    let mut lines = Vec::new();
    for item in &reach.items {
        let counts = by_package
            .entry(item.canonical.package.clone())
            .or_default();
        if item.generic {
            files.insert(item.file.clone());
            from_source += item.bytes.len();
            counts.0 += 1;
            let text = std::fs::read_to_string(&item.file).unwrap_or_default();
            let written = text.get(item.bytes.clone()).unwrap_or_default();
            let unit = if item.canonical.name.contains("::") {
                format!("impl __Owner {{\n{written}\n}}")
            } else {
                written.to_owned()
            };
            if let Err(error) = engine.parse_unit_with(&unit, &features) {
                unreadable.push(format!(
                    "{} {}: {error}",
                    item.canonical
                        .package
                        .split('#')
                        .next_back()
                        .unwrap_or_default(),
                    item.canonical.name
                ));
            }
        } else {
            counts.1 += 1;
        }
        let mut path = item.canonical.module.clone();
        path.push(item.canonical.name.clone());
        lines.push(format!(
            "{} {} {:?}{}",
            item.canonical
                .package
                .split('#')
                .next_back()
                .unwrap_or_default(),
            path.join("::"),
            item.kind,
            if item.generic { " +" } else { "" }
        ));
    }
    lines.sort();
    eprintln!(
        "graph {:.3} s, reach {:.3} s, {} items",
        graphed.as_secs_f64(),
        (reached - graphed).as_secs_f64(),
        reach.items.len()
    );
    eprintln!(
        "{from_source} bytes from source in {} files, {} unreadable",
        files.len(),
        unreadable.len()
    );
    if let Some(out) = std::env::var_os("RAWR_REACH_UNREADABLE") {
        std::fs::write(out, unreadable.join("\n")).unwrap();
    }
    for (package, (generic, concrete)) in &by_package {
        eprintln!("{package}: {generic} from source, {concrete} native");
    }
    if let Some(out) = std::env::var_os("RAWR_REACH_OUT") {
        std::fs::write(out, lines.join("\n")).unwrap();
    }
}

/// Each program of the crossing tests reaches, from source, an item of
/// each crate module the tests once named by hand for it (the module
/// list D1120.1 retired), wherever its crate re-exports it from: `tally`
/// is `parts`' module, which `events` re-exports.
#[test]
fn each_program_reaches_the_modules_once_named_by_hand() {
    let cases: &[(&str, &[(&str, &str)])] = &[
        ("tinted_shaded.rs", &[("events", "tinted")]),
        ("tinted_warm.rs", &[("events", "tinted")]),
        ("framed_types.rs", &[("events", "framed")]),
        ("framed_nested.rs", &[("events", "framed")]),
        ("framed_painted.rs", &[("events", "framed")]),
        (
            "framed_made.rs",
            &[("events", "framed"), ("events", "made")],
        ),
        (
            "framed_made_nested.rs",
            &[("events", "framed"), ("events", "made")],
        ),
        ("framed_badged.rs", &[("events", "made")]),
        ("framed_marked.rs", &[("events", "made")]),
        ("framed_pressed.rs", &[("events", "made")]),
        ("framed_drawn.rs", &[("events", "framed")]),
        ("framed_held.rs", &[("events", "framed")]),
        ("framed_held_more.rs", &[("events", "framed")]),
        ("framed_drawn_boxed.rs", &[("events", "framed")]),
        ("framed_tallied.rs", &[("parts", "tally")]),
        ("tinted_labelled.rs", &[("events", "tinted")]),
        ("tinted_tallied.rs", &[("events", "tinted")]),
        ("tinted_noted.rs", &[("events", "tinted")]),
        ("tinted_marked.rs", &[("events", "tinted")]),
        ("tinted_widths.rs", &[("events", "tinted")]),
        ("tinted_rediffed.rs", &[("events", "tinted")]),
        ("tinted_regrown.rs", &[("events", "tinted")]),
        ("tinted_visited.rs", &[("events", "tinted")]),
        ("tinted_texted.rs", &[("events", "tinted")]),
        ("tinted_walked.rs", &[("events", "tinted")]),
        ("tinted_lifted.rs", &[("events", "tinted")]),
        ("tinted_overlaid.rs", &[("events", "tinted")]),
    ];
    let variants = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("import-cli/tests/fixtures/crossing/variants");
    let root = fixture("lists", "");
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let mut missed = Vec::new();
    for (variant, modules) in cases {
        let main = std::fs::read_to_string(variants.join(variant)).unwrap();
        let crates = Crates::new(
            std::rc::Rc::clone(&graph),
            &[(Vec::new(), file.clone(), &main)],
            None,
        )
        .unwrap();
        let reach = Reach::of(&crates);
        for (package, module) in *modules {
            let found = reach.items.iter().any(|item| {
                item.generic
                    && (item.canonical.package.contains(&format!("/{package}#"))
                        || item.canonical.package.contains(&format!("#{package}@")))
                    && item.canonical.module.first().map(String::as_str) == Some(*module)
            });
            if !found {
                missed.push(format!("{variant}: {package}::{module}"));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    assert!(missed.is_empty(), "{missed:#?}");
}

/// Rule C's tests read each use's closure (D1125.2): `events::run` makes
/// its state with `S::default()`, from no value of `S`, so its use is
/// flagged, and a use of a generic function that makes nothing so isn't.
#[test]
fn a_use_that_makes_a_parameters_value_from_nothing_is_flagged() {
    let main = "fn main() {\n    events::run(|_: &mut u8, _: u8| {}, |_: &u8| events::text(\"a\"));\n    let _ = events::spans::span::<u8>(\"a\");\n}\n";
    let root = fixture("rule-c", main);
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let found = Reach::rule_c(&crates);
    let _ = std::fs::remove_dir_all(&root);
    let flags = |module: &[&str], name: &str| {
        found
            .iter()
            .find(|(canonical, _)| canonical.module == module && canonical.name == name)
            .map(|(_, flags)| *flags)
            .unwrap_or_else(|| panic!("no use of {name}: {found:?}"))
    };
    assert!(flags(&[], "run").valueless);
    assert!(!flags(&["spans"], "span").valueless);
}

/// Write to `out` each crate use of the program of `crates` whose body
/// runs from source, with what rule C's tests flag in its closure
/// (`Reach::rule_c`), and a count of each test's flags last.
fn measure_rule_c(crates: &Crates, out: &Path) {
    let found = Reach::rule_c(crates);
    let mut text = String::new();
    let (mut valueless, mut identity, mut const_block, mut any) = (0, 0, 0, 0);
    for (canonical, flags) in &found {
        valueless += usize::from(flags.valueless);
        identity += usize::from(flags.identity);
        const_block += usize::from(flags.const_block);
        let flagged = flags.valueless || flags.identity || flags.const_block;
        any += usize::from(flagged);
        let package = canonical
            .package
            .rsplit(['/', '#'])
            .next()
            .unwrap_or(&canonical.package);
        text.push_str(&format!(
            "{}{}{}\t{package}\t{}\t{}\n",
            if flags.valueless { 'a' } else { '-' },
            if flags.identity { 'i' } else { '-' },
            if flags.const_block { 'k' } else { '-' },
            canonical.module.join("::"),
            canonical.name
        ));
    }
    text.push_str(&format!(
        "uses {}, valueless {valueless}, identity {identity}, const blocks {const_block}, \
         flagged {any}\n",
        found.len()
    ));
    std::fs::write(out, text).unwrap();
}

/// A method call whose receiver's type the body fixes is an edge to that
/// type's inherent member alone (D1129.1): `square.new()` on a `Square`
/// built by `Square::make` reaches `Square::new`, never `Circle::new`,
/// though both types are reached. A call on a value of no known type
/// stays an edge by name to every reached member of the name.
#[test]
fn a_typed_method_call_reaches_its_receivers_member_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-typed", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"typed\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub struct Square<T>(pub T);\n\
         pub struct Circle<T>(pub T);\n\
         impl<T: Clone> Square<T> {\n    \
             pub fn make(value: T) -> Self { Square(value) }\n    \
             pub fn new(&self) -> Self { Square(self.0.clone()) }\n}\n\
         impl<T: Clone> Circle<T> {\n    \
             pub fn new(&self) -> Self { Circle(self.0.clone()) }\n}\n\
         pub fn typed<T: Clone>(value: T) -> Square<T> {\n    \
             let square = Square::make(value);\n    square.new()\n}\n\
         pub fn untyped<T: Clone, U>(value: T, made: impl Fn(T) -> U) -> U {\n    \
             let shape = made(value);\n    shape.new()\n}\n\
         pub fn circle<T: Clone>(value: T) -> Circle<T> { Circle(value) }\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = shapes::typed(1);\n    let _ = shapes::circle(2);\n    \
                let _ = shapes::untyped(3, shapes::Square::make);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let closures = Reach::closures(&crates);
    let _ = std::fs::remove_dir_all(&root);
    let news = |name: &str| {
        let (_, reached) = closures
            .iter()
            .find(|(canonical, _)| canonical.name == name)
            .unwrap_or_else(|| panic!("no use of {name}: {closures:?}"));
        reached
            .iter()
            .filter(|member| member.name.ends_with("::new"))
            .map(|member| member.name.clone())
            .collect::<Vec<_>>()
    };
    // `Square`'s impl is the first, `Circle`'s the second.
    assert_eq!(news("typed"), ["impl#0::new"]);
    assert_eq!(news("untyped"), ["impl#0::new", "impl#1::new"]);
}

/// What a check includes with a from-source item follows its typed edges
/// alone (D1130.1): a typed call includes its receiver's member, a call
/// by name includes no member, and a type includes its impls. An item
/// no other crate names has no native form; a `pub` one and its `pub`
/// member have one (D1137.1).
#[test]
fn an_inclusion_follows_typed_edges_never_calls_by_name() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-included", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"included\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub struct Square<T>(pub T);\n\
         impl<T: Clone> Square<T> {\n    \
             pub fn make(value: T) -> Self { Square(value) }\n    \
             pub fn new(&self) -> Self { Square(self.0.clone()) }\n}\n\
         fn helper<T: Clone>(value: T) -> T { value }\n\
         pub fn typed<T: Clone>(value: T) -> Square<T> {\n    \
             let square = Square::make(helper(value));\n    square.new()\n}\n\
         pub fn untyped<T: Clone, U>(value: T, made: impl Fn(T) -> U) -> U {\n    \
             let shape = made(value);\n    shape.new()\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = shapes::typed(1);\n    \
                let _ = shapes::untyped(3, shapes::Square::make);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let reach = Reach::prepared(&crates, &within, None, None);
    let _ = std::fs::remove_dir_all(&root);
    let follows = |name: &str| {
        let (_, included) = reach
            .included
            .iter()
            .find(|(canonical, _)| canonical.name == name)
            .unwrap_or_else(|| panic!("no inclusion of {name}: {:?}", reach.included));
        included
            .follows
            .iter()
            .map(|canonical| canonical.name.clone())
            .collect::<Vec<_>>()
    };
    let typed = follows("typed");
    assert!(typed.contains(&"impl#0::new".to_owned()), "{typed:?}");
    let untyped = follows("untyped");
    assert!(
        !untyped.iter().any(|name| name.ends_with("::new")),
        "{untyped:?}"
    );
    let square = reach
        .included
        .iter()
        .find(|(canonical, _)| canonical.name == "Square")
        .map(|(_, included)| {
            included
                .parts
                .iter()
                .map(|canonical| canonical.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(square.contains(&"impl#0::new".to_owned()), "{square:?}");
    let (_, new) = reach
        .included
        .iter()
        .find(|(canonical, _)| canonical.name == "impl#0::new")
        .unwrap();
    assert!(
        new.names.iter().any(|(_, _, name)| name == "Square"),
        "{:?}",
        new.names
    );
    assert!(!new.private);
    let private = |name: &str| {
        reach
            .included
            .iter()
            .find(|(canonical, _)| canonical.name == name)
            .is_some_and(|(_, included)| included.private)
    };
    assert!(private("helper"));
    assert!(!private("typed"));
    assert!(typed.contains(&"helper".to_owned()), "{typed:?}");
}

/// The prepared walk keeps each crate's rows in its cell (D1129.1), and a
/// walk that reads them back reaches what the walk that read the text did.
#[test]
fn a_prepared_walk_reads_back_the_rows_its_cells_keep() {
    let main =
        include_str!("../../../../import-cli/tests/fixtures/crossing/variants/tinted_shaded.rs");
    let root = fixture("cells", main);
    let store = root.join("edges");
    let walk = || {
        let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
        let file = root.join("src/main.rs");
        let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
        let within = (0..crates.graph().package_ids().count())
            .filter(|index| !crates.is_program(*index))
            .collect::<std::collections::BTreeSet<_>>();
        let cells = super::cell::Cells::new(within.clone(), &root, store.clone());
        let mut items = Reach::prepared(&crates, &within, Some(cells), None)
            .items
            .iter()
            .map(|item| format!("{:?}", item.canonical))
            .collect::<Vec<_>>();
        items.sort();
        items
    };
    let read = walk();
    let kept = std::fs::read_dir(&store).map_or(0, Iterator::count);
    let again = walk();
    let _ = std::fs::remove_dir_all(&root);
    assert!(kept > 0, "no cell kept");
    assert!(!read.is_empty());
    assert_eq!(read, again);
}

/// The prepared walk joins each impl at each instance the configuration
/// fixes (D1121.8 (a′), D1130.2): a parameterless alias's generic type at
/// its arguments, every member of its trait impl and the members of its
/// inherent impl a call names, and a type whose every parameter has a
/// default at those defaults, whose impl at other arguments is left out.
#[test]
fn an_impl_joins_at_each_instance_an_alias_or_a_default_fixes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-fixed", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"fixed\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub trait Draw { fn draw(&self) -> u32; }\n\
         pub struct Gpu;\npub struct Soft;\n\
         impl Draw for Gpu { fn draw(&self) -> u32 { 1 } }\n\
         impl Draw for Soft { fn draw(&self) -> u32 { 2 } }\n\
         pub mod fallback {\n    \
             pub struct Renderer<A, B>(pub A, pub B);\n    \
             impl<A: crate::Draw, B: crate::Draw> crate::Draw for Renderer<A, B> {\n        \
                 fn draw(&self) -> u32 { self.0.draw() + self.1.draw() }\n    }\n    \
             impl<A, B> Renderer<A, B> {\n        \
                 pub fn width(&self) -> u32 { 1 }\n        \
                 pub fn unnamed(&self) -> u32 { 2 }\n    }\n}\n\
         pub type Renderer = fallback::Renderer<Gpu, Soft>;\n\
         pub struct Rect<T = f32>(pub T);\n\
         impl Rect<f32> { pub fn area(&self) -> f32 { self.0 } }\n\
         impl Rect<u8> { pub fn small(&self) -> u8 { self.0 } }\n\
         impl Rect { pub fn half(&self) -> f32 { self.0 / 2.0 } }\n\
         pub fn paint<R: Draw>(renderer: &R, rect: &Rect) -> f32 {\n    \
             renderer.draw() as f32 + rect.area() + rect.half()\n}\n\
         pub fn measure<R>(renderer: &fallback::Renderer<R, R>) -> u32 { renderer.width() }\n\
         pub trait Visit<T = ()> {\n    \
             fn visit(&mut self, depth: u8);\n    \
             fn sized(self) where Self: Sized;\n}\n\
         pub fn walk<R: Draw>(renderer: &R, visitor: &mut dyn Visit) { visitor.visit(renderer.draw() as u8) }\n",
    )
    .unwrap();
    let main = "fn main() {\n    let renderer: shapes::Renderer = \
                shapes::fallback::Renderer(shapes::Gpu, shapes::Soft);\n    \
                let _ = shapes::paint(&renderer, &shapes::Rect(1.0));\n    \
                let _ = shapes::walk::<shapes::Gpu>;\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let reach = Reach::prepared(&crates, &within, None, None);
    let _ = std::fs::remove_dir_all(&root);
    let mut found = reach
        .instances
        .iter()
        .map(|instanced| {
            let arguments = instanced
                .arguments
                .iter()
                .map(|(parameter, fixed)| format!("{parameter}={fixed:?}"))
                .collect::<Vec<_>>();
            (
                instanced.module.join("::"),
                arguments.len(),
                instanced.members.iter().cloned().collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    found.sort();
    assert_eq!(
        found,
        [
            (String::new(), 0, vec!["impl#2::area".to_owned()]),
            (String::new(), 0, vec!["impl#4::half".to_owned()]),
            (String::new(), 1, vec!["dyn#Visit::visit".to_owned()]),
            ("fallback".to_owned(), 2, vec!["impl#0::draw".to_owned()]),
            ("fallback".to_owned(), 2, vec!["impl#1::width".to_owned()]),
        ],
        "{:?}",
        reach.instances
    );
    // The shape closure holds the reached types and their field types,
    // each with its fields (D1130.3).
    let shape = |name: &str| {
        reach
            .shapes
            .iter()
            .find(|shaped| shaped.canonical.name == name)
            .map(|shaped| (shaped.variants.clone(), shaped.entries()))
    };
    assert_eq!(shape("Rect"), Some((vec![1], 4)), "{:?}", reach.shapes);
    assert_eq!(shape("Renderer"), Some((vec![2], 6)), "{:?}", reach.shapes);
    assert_eq!(shape("Gpu"), Some((vec![0], 2)), "{:?}", reach.shapes);
}

/// A trait impl that joins at a fixed instance holds its generic method
/// at each set of its own arguments a recorded call of the trait's method
/// fixes (D1131.2): the call's arguments after `Self`, read from the
/// caller crate's root. A caller's parameter fixes none.
#[test]
fn a_recorded_call_fixes_a_generic_member_at_a_joined_instance() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-recorded", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"typed\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub struct Color;\npub struct Background;\n\
         impl From<Color> for Background { fn from(_: Color) -> Self { Background } }\n\
         pub trait Draw {\n    \
             fn draw(&self) -> u32;\n    \
             fn fill(&mut self, background: impl Into<Background>);\n}\n\
         pub struct Gpu;\n\
         impl Draw for Gpu { fn draw(&self) -> u32 { 1 } fn fill(&mut self, _: impl Into<Background>) {} }\n\
         pub mod fallback {\n    \
             pub struct Renderer<A>(pub A);\n    \
             impl<A: crate::Draw> crate::Draw for Renderer<A> {\n        \
                 fn draw(&self) -> u32 { self.0.draw() }\n        \
                 fn fill(&mut self, background: impl Into<crate::Background>) { self.0.fill(background) }\n    }\n}\n\
         pub type Renderer = fallback::Renderer<Gpu>;\n\
         pub fn paint<R: Draw>(renderer: &mut R) -> u32 {\n    \
             renderer.fill(Color);\n    renderer.draw()\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    let mut renderer: shapes::Renderer = \
                shapes::fallback::Renderer(shapes::Gpu);\n    \
                let _ = shapes::paint(&mut renderer);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let shapes = *within.first().unwrap();
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(
        "shapes::paint@src/lib.rs:12:1\tshapes::Draw::fill@src/lib.rs:6:5\tR, crate::Color\t&mut R\t\n\
         shapes::paint@src/lib.rs:12:1\tshapes::Draw::fill@src/lib.rs:6:5\tR, T\t&mut R\t\n",
        shapes,
        &mut typed,
    );
    let reach = Reach::prepared(&crates, &within, None, Some(typed));
    let _ = std::fs::remove_dir_all(&root);
    let joined = reach
        .instances
        .iter()
        .find(|instanced| instanced.module == ["fallback"] && !instanced.generic.is_empty())
        .unwrap_or_else(|| panic!("no generic member: {:?}", reach.instances));
    let sets = joined
        .generic
        .iter()
        .map(|(member, sets)| (member.clone(), format!("{sets:?}")))
        .collect::<Vec<_>>();
    assert_eq!(sets.len(), 1, "{sets:?}");
    assert_eq!(sets[0].0, "impl#0::fill");
    assert!(sets[0].1.contains("name: \"Color\""), "{sets:?}");
    assert!(!sets[0].1.contains("name: \"T\""), "{sets:?}");
}

/// A recorded operator call on two of a crate's concrete types holds the
/// member of the trait impl its operands pick (D1157.2), though no seed
/// brings the type's impls (D1158.2): log's `lvl <= STATIC_MAX_LEVEL`
/// is `<Level as PartialOrd<LevelFilter>>::le`, which the impl gives
/// without writing it. The same call at `Level` on both sides picks no
/// impl the crate writes.
#[test]
fn a_recorded_operator_call_holds_the_impl_member_its_operands_pick() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-operator", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("levels/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"compared\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nlevels = { path = \"levels\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("levels/Cargo.toml"),
        "[package]\nname = \"levels\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("levels/src/lib.rs"),
        "#[derive(Clone, Copy)]\npub enum Level { Warn, Trace }\n\
         #[derive(Clone, Copy)]\npub enum Filter { Off, Warn }\n\
         impl PartialEq<Filter> for Level { fn eq(&self, other: &Filter) -> bool { true } }\n\
         impl PartialOrd<Filter> for Level {\n    \
             fn partial_cmp(&self, other: &Filter) -> Option<core::cmp::Ordering> { None }\n}\n\
         impl PartialEq<Level> for Filter { fn eq(&self, other: &Level) -> bool { true } }\n\
         impl PartialOrd<Level> for Filter {\n    \
             fn partial_cmp(&self, other: &Level) -> Option<core::cmp::Ordering> { None }\n}\n\
         pub trait Shade {\n    fn base(&self) -> u8;\n    fn lighter(&self, by: u8) -> u8 { self.base() + by }\n}\n\
         impl Shade for Level { fn base(&self) -> u8 { 1 } }\n\
         pub fn enabled<T>(value: T) -> T {\n    let _ = Level::Trace <= Filter::Off;\n    value\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = levels::enabled(1);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let levels = *within.first().unwrap();
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(
        "levels::enabled@src/lib.rs:13:1\tcore::cmp::PartialOrd::le@src/cmp.rs:1:1\t\
         crate::Level, crate::Filter\t\t\n\
         levels::enabled@src/lib.rs:13:1\tcore::cmp::PartialOrd::lt@src/cmp.rs:1:1\t\
         crate::Level, crate::Level\t\t\n\
         levels::enabled@src/lib.rs:13:1\tlevels::Shade::lighter@src/lib.rs:14:5\t\
         crate::Level\t&crate::Level\t\n",
        levels,
        &mut typed,
    );
    let reach = Reach::prepared(&crates, &within, None, Some(typed));
    let _ = std::fs::remove_dir_all(&root);
    let held = reach
        .instances
        .iter()
        .filter(|instanced| instanced.arguments.is_empty() && instanced.generic.is_empty())
        .flat_map(|instanced| instanced.members.iter().cloned())
        .filter(|member| {
            member.ends_with("::le") || member.ends_with("::lt") || member.ends_with("::lighter")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        held,
        ["impl#1::le", "impl#4::lighter"],
        "{:?}",
        reach.instances
    );
    // Each is held with its trait's declaration of it: std's from rawr's
    // table, a crate trait's from its text.
    let declared = reach
        .instances
        .iter()
        .flat_map(|instanced| instanced.provided.iter())
        .map(|(member, declared)| (member.as_str(), declared.clone()))
        .collect::<Vec<_>>();
    let set = |declaration: &str, parameters: &[(&str, &str)]| {
        std::iter::once((String::new(), declaration.to_owned()))
            .chain(
                parameters
                    .iter()
                    .map(|(name, default)| ((*name).to_owned(), (*default).to_owned())),
            )
            .collect::<Vec<_>>()
    };
    assert_eq!(
        declared,
        [
            (
                "impl#1::le",
                set("fn le(&self, other: &Rhs) -> bool", &[("Rhs", "Self")])
            ),
            (
                "impl#4::lighter",
                set("fn lighter(&self, by: u8) -> u8", &[])
            ),
        ],
        "{:?}",
        reach.instances
    );
}

/// A recorded call of a std trait's member at a primitive `Self` holds the
/// member of the impl a crate writes for it, which the orphan rule puts in
/// the crate of a type among the trait's arguments: iced_core's `impl
/// From<Pixels> for f32`, which iced_widget's `List::layout` calls as
/// `f32::from(text_line_height)`. The impl for `f64` no record names stays
/// out.
#[test]
fn a_recorded_call_at_a_primitive_holds_a_std_traits_impl_in_its_arguments_crate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-primitive", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("sizes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"measured\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nsizes = { path = \"sizes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("sizes/Cargo.toml"),
        "[package]\nname = \"sizes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("sizes/src/lib.rs"),
        "#[derive(Clone, Copy)]\npub struct Pixels(pub f32);\n\
         impl From<f32> for Pixels { fn from(amount: f32) -> Self { Pixels(amount) } }\n\
         impl From<Pixels> for f32 { fn from(pixels: Pixels) -> f32 { pixels.0 } }\n\
         impl From<Pixels> for f64 { fn from(pixels: Pixels) -> f64 { pixels.0 as f64 } }\n\
         pub fn measured<T>(value: T, size: Pixels) -> T {\n    let _ = f32::from(size);\n    value\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = sizes::measured(1, sizes::Pixels(2.0));\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let sizes = *within.first().unwrap();
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(
        "sizes::measured@src/lib.rs:6:1\tcore::convert::From::from@src/convert.rs:1:1\t\
         f32, crate::Pixels\t\t\n",
        sizes,
        &mut typed,
    );
    let reach = Reach::prepared(&crates, &within, None, Some(typed));
    let _ = std::fs::remove_dir_all(&root);
    let held = reach
        .instances
        .iter()
        .filter(|instanced| instanced.arguments.is_empty() && instanced.generic.is_empty())
        .flat_map(|instanced| instanced.members.iter().cloned())
        .filter(|member| member.ends_with("::from"))
        .collect::<Vec<_>>();
    assert_eq!(held, ["impl#1::from"], "{:?}", reach.instances);
}

/// A recorded call fixes a generic member where rustc writes an argument's
/// crate the caller reaches only through its dependencies by the crate
/// that loaded it, then the crate's own name, as iced_widget's
/// `draw_background` calls `Renderer::fill_quad` with
/// `iced_renderer::iced_core::Background`: `iced_core` names no item of
/// iced_renderer, and iced_renderer reaches it through iced_graphics.
#[test]
fn a_recorded_call_reads_a_crate_its_caller_reaches_through_its_dependencies() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-loaded", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let manifest = |name: &str, dependencies: &[&str]| {
        let dependencies = dependencies
            .iter()
            .map(|dependency| format!("{dependency} = {{ path = \"../{dependency}\" }}\n"))
            .collect::<String>();
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n\n[dependencies]\n{dependencies}"
        )
    };
    let crates = [
        (
            "shapes",
            &[][..],
            "pub struct Color;\npub struct Background;\n\
             impl From<Color> for Background { fn from(_: Color) -> Self { Background } }\n\
             pub trait Draw { fn fill(&mut self, background: impl Into<Background>); }\n\
             pub struct Gpu;\n\
             impl Draw for Gpu { fn fill(&mut self, _: impl Into<Background>) {} }\n",
        ),
        ("graphics", &["shapes"][..], "pub use shapes as core;\n"),
        (
            "render",
            &["graphics"][..],
            "pub use graphics::core;\n\
             pub mod fallback {\n    \
                 pub struct Renderer<A>(pub A);\n    \
                 impl<A: crate::core::Draw> crate::core::Draw for Renderer<A> {\n        \
                     fn fill(&mut self, background: impl Into<crate::core::Background>) \
                     { self.0.fill(background) }\n    }\n}\n\
             pub type Renderer = fallback::Renderer<core::Gpu>;\n",
        ),
        (
            "widget",
            &["render"][..],
            "pub fn paint<R: render::core::Draw>(renderer: &mut R) {\n    \
                 renderer.fill(render::core::Background);\n}\n",
        ),
    ];
    for (name, dependencies, text) in crates {
        std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            manifest(name, dependencies),
        )
        .unwrap();
        std::fs::write(root.join(name).join("src/lib.rs"), text).unwrap();
    }
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"loaded\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nrender = { path = \"render\" }\nwidget = { path = \"widget\" }\n\n\
         [workspace]\n",
    )
    .unwrap();
    let main = "fn main() {\n    let mut renderer: render::Renderer = \
                render::fallback::Renderer(render::core::Gpu);\n    \
                widget::paint(&mut renderer);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let widget = within
        .iter()
        .copied()
        .find(|index| crates.graph().library(*index).map(|(name, _)| name) == Some("widget"))
        .unwrap();
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(
        "widget::paint@src/lib.rs:1:1\tshapes::Draw::fill@src/lib.rs:4:22\t\
         R, render::shapes::Background\t&mut R\t\n",
        widget,
        &mut typed,
    );
    let reach = Reach::prepared(&crates, &within, None, Some(typed));
    let _ = std::fs::remove_dir_all(&root);
    let joined = reach
        .instances
        .iter()
        .find(|instanced| instanced.module == ["fallback"] && !instanced.generic.is_empty())
        .unwrap_or_else(|| panic!("no generic member: {:?}", reach.instances));
    let sets = joined
        .generic
        .iter()
        .map(|(member, sets)| (member.clone(), format!("{sets:?}")))
        .collect::<Vec<_>>();
    assert_eq!(sets.len(), 1, "{sets:?}");
    assert_eq!(sets[0].0, "impl#0::fill");
    assert!(sets[0].1.contains("name: \"Background\""), "{sets:?}");
}

/// A from-source body's signature that names a trait through its module's
/// re-export (`dyn widget::Operation` of `use crate::widget;`, where
/// `widget` says `pub use operation::Operation;`) includes the re-export
/// with the trait, so the kept `widget` module names it as rustc does.
#[test]
fn an_inclusion_keeps_the_reexport_a_signature_names_a_trait_by() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-reexported", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"reexported\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub mod widget {\n    \
             pub mod operation {\n        \
                 pub trait Operation<T = ()> { fn go(&mut self); }\n    }\n    \
             pub use operation::Operation;\n}\n\
         pub mod overlay {\n    \
             use crate::widget;\n    \
             pub trait Overlay<M> { fn operate(&mut self, operation: &mut dyn widget::Operation); }\n    \
             pub struct Map<M>(pub M);\n    \
             impl<M> Overlay<M> for Map<M> {\n        \
                 fn operate(&mut self, operation: &mut dyn widget::Operation) { operation.go() }\n    }\n\
         }\n",
    )
    .unwrap();
    let main = "use shapes::overlay::Overlay;\nfn main() {\n    \
                let _ = shapes::overlay::Map(1);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let reach = Reach::prepared(&crates, &within, None, None);
    let _ = std::fs::remove_dir_all(&root);
    let (_, operate) = reach
        .included
        .iter()
        .find(|(canonical, _)| canonical.name == "impl#0::operate")
        .unwrap_or_else(|| panic!("no inclusion of operate: {:?}", reach.included.keys()));
    assert!(
        operate
            .names
            .iter()
            .any(|(_, module, name)| module == &["widget".to_owned()] && name == "Operation"),
        "{:?}",
        operate.names
    );
}

/// A crate's cell of calls holds each touch of a type's structure its
/// generic bodies make beside its calls (D1157.1), which never read as
/// calls.
#[test]
fn a_cell_of_calls_reads_no_touch_as_a_call() {
    let text = "+\tshapes::grow@src/lib.rs:5:1\tfield\tshapes::Tree@src/lib.rs:1:1\t\tchildren\n\
                shapes::grow@src/lib.rs:5:1\tshapes::Pair::{constructor#0}@src/lib.rs:4:1\tu8\t\t\n";
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(text, 0, &mut typed);
    assert_eq!(
        typed.keys().collect::<Vec<_>>(),
        ["shapes::Pair::{constructor#0}"]
    );
}

/// A crate's cell of calls reads each touch of a type's structure its
/// generic bodies make (D1157.1), by its caller, kind, type, arguments and
/// member, and a call of a concrete tuple struct's constructor as a touch
/// of its literal, as iced_core's `Tag(TypeId::of::<T>())`.
#[test]
fn a_cell_of_calls_reads_its_touches() {
    let text = "+\tshapes::grow@src/lib.rs:5:1\tfield\tshapes::Tree@src/lib.rs:1:1\t\tchildren\n\
                +\tshapes::grow@src/lib.rs:5:1\tconstruct\tshapes::Pair@src/lib.rs:4:1\tu8, crate::Tree\t\n\
                shapes::grow@src/lib.rs:5:1\tshapes::Pair::{constructor#0}@src/lib.rs:4:1\tu8\t\t\n\
                shapes::of@src/lib.rs:9:1\tshapes::Tag::{constructor#0}@src/lib.rs:8:1\t\t\t\n";
    assert_eq!(
        super::fixed::touches(text).into_iter().collect::<Vec<_>>(),
        [
            super::fixed::Touch {
                caller: "shapes::grow".into(),
                at: "src/lib.rs:5:1".into(),
                kind: "construct".into(),
                ty: "shapes::Pair".into(),
                arguments: vec!["u8".into(), "crate::Tree".into()],
                member: String::new(),
            },
            super::fixed::Touch {
                caller: "shapes::grow".into(),
                at: "src/lib.rs:5:1".into(),
                kind: "field".into(),
                ty: "shapes::Tree".into(),
                arguments: Vec::new(),
                member: "children".into(),
            },
            super::fixed::Touch {
                caller: "shapes::of".into(),
                at: "src/lib.rs:9:1".into(),
                kind: "construct".into(),
                ty: "shapes::Tag".into(),
                arguments: Vec::new(),
                member: String::new(),
            },
        ]
    );
}

/// A function's own generic parameter is unbounded where neither its
/// list nor its `where` clause bounds it, as iced_core's
/// `Input::update<Message>` and the `fn apply<Message>` nested in it
/// (D1157.2), read from the header its place starts.
#[test]
fn a_functions_own_parameter_is_unbounded_where_nothing_bounds_it() {
    let free = "    pub fn update<Message>(\n        &mut self,\n        key: impl Fn(u8) -> Option<Binding<Message>>,\n    ) -> Option<Edit> {\n        fn apply<Message>(update: Update<Message>) {}\n    }\n";
    assert!(super::fixed::own_generic_unbounded(
        free, "update", "Message"
    ));
    assert!(super::fixed::own_generic_unbounded(
        "fn apply<'a, Message>(shell: &mut Shell<'a, Message>) {}",
        "apply",
        "Message"
    ));
    for bounded in [
        "fn apply<Message: Clone>(update: Update<Message>) {}",
        "fn apply<Message>(update: Update<Message>) where Message: Clone {}",
    ] {
        assert!(
            !super::fixed::own_generic_unbounded(bounded, "apply", "Message"),
            "{bounded}"
        );
    }
    assert!(!super::fixed::own_generic_unbounded(
        "fn apply<T>(update: Update<Message>) {}",
        "apply",
        "Message"
    ));
}

/// A recorded call of an inherent impl's member holds the impl at the
/// instance its first arguments fix and the member at the rest (D1131.2,
/// D1157.2): `Limits::width` at `Length`, `Vector::<f32>::new`. A
/// caller's parameter fixes none.
#[test]
fn a_recorded_call_fixes_an_inherent_member_at_its_instance() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-inherent", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"inherent\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub struct Length;\npub struct Limits;\n\
         impl Limits {\n    pub fn width(self, _: impl Into<Length>) -> Self { self }\n}\n\
         pub struct Vector<T>(pub T);\n\
         impl<T> Vector<T> {\n    pub fn new(x: T) -> Self { Vector(x) }\n}\n\
         pub fn lay<T>(limits: Limits, x: T) -> Vector<T> {\n    \
             let _ = limits.width(Length);\n    Vector::new(x)\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = shapes::lay(shapes::Limits, 1.0_f32);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let shapes = *within.first().unwrap();
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(
        "shapes::lay@src/lib.rs:7:1\tshapes::{impl#0}::width@src/lib.rs:3:5\tcrate::Length\tcrate::Limits\t\n\
         shapes::lay@src/lib.rs:7:1\tshapes::{impl#1}::new@src/lib.rs:6:5\tf32\t\t\n\
         shapes::lay@src/lib.rs:7:1\tshapes::{impl#1}::new@src/lib.rs:6:5\tT\t\t\n",
        shapes,
        &mut typed,
    );
    let reach = Reach::prepared(&crates, &within, None, Some(typed));
    let _ = std::fs::remove_dir_all(&root);
    let width = reach
        .instances
        .iter()
        .find(|instanced| instanced.generic.contains_key("impl#0::width"))
        .unwrap_or_else(|| panic!("no width: {:?}", reach.instances));
    assert!(width.arguments.is_empty(), "{width:?}");
    assert!(
        format!("{:?}", width.generic["impl#0::width"]).contains("name: \"Length\""),
        "{width:?}"
    );
    let new = reach
        .instances
        .iter()
        .filter(|instanced| instanced.members.contains("impl#1::new"))
        .collect::<Vec<_>>();
    assert_eq!(new.len(), 1, "{:?}", reach.instances);
    assert_eq!(
        new[0].arguments,
        [(
            "T".to_owned(),
            super::fixed::Fixed::Primitive("f32".to_owned())
        )]
    );
}

/// A type alias is transparent, as rustc expands it, so what a check
/// includes with a from-source member follows the generic alias its
/// signature names through a module of the crate, with that module, as
/// iced_widget's `Tooltip::style` names `container::StyleFn` after `use
/// crate::container;`, where `container` is a module and a function
/// (D1152.5).
#[test]
fn an_inclusion_follows_the_alias_its_member_names() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-aliased", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("styled/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"aliased\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nstyled = { path = \"styled\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("styled/Cargo.toml"),
        "[package]\nname = \"styled\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("styled/src/lib.rs"),
        "pub mod container {\n    \
             pub type StyleFn<'a, T> = Box<dyn Fn(&T) -> u16 + 'a>;\n    \
             pub fn container<T>(value: T) -> T { value }\n}\n\
         mod helpers {\n    pub use crate::container::container;\n}\n\
         pub use helpers::*;\n\
         pub mod tip {\n    \
             use crate::container;\n    \
             pub struct Tip<'a, T> { pub class: Option<container::StyleFn<'a, T>> }\n    \
             impl<'a, T> Tip<'a, T> {\n        \
                 pub fn style(mut self, style: impl Fn(&T) -> u16 + 'a) -> Self {\n            \
                     self.class = Some(Box::new(style) as container::StyleFn<'a, T>);\n            \
                     self\n        }\n    }\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    let tip = styled::tip::Tip::<i32> { class: None };\n    \
                let _ = tip.style(|_| 3);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let reach = Reach::prepared(&crates, &within, None, None);
    let _ = std::fs::remove_dir_all(&root);
    let (_, style) = reach
        .included
        .iter()
        .find(|(canonical, _)| canonical.name == "impl#0::style")
        .unwrap_or_else(|| panic!("no inclusion of style: {:?}", reach.included));
    let follows = style
        .follows
        .iter()
        .map(|canonical| (canonical.module.join("::"), canonical.name.clone()))
        .collect::<Vec<_>>();
    assert!(
        follows.contains(&("container".to_owned(), "StyleFn".to_owned())),
        "{follows:?}"
    );
    let (_, alias) = reach
        .included
        .iter()
        .find(|(canonical, _)| canonical.name == "StyleFn")
        .unwrap_or_else(|| panic!("no inclusion of StyleFn: {:?}", reach.included));
    assert!(!alias.names.is_empty(), "{alias:?}");
    assert!(alias.alias, "{alias:?}");
    assert!(!style.alias, "{style:?}");
}

/// A recorded touch of a generic enum at a type of std's crates, as
/// iced_widget's scrollable matches iced_core's `InputMethod<String>`,
/// fixes the enum at that type by its public path, written or by the
/// parameter's default `T = String`, so the floor holds the row the body
/// needs (D1157.2): a std type no package of the graph declares fixed
/// nothing, and the row was never bound.
#[test]
fn a_touch_at_a_std_type_fixes_it_by_its_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-touched-std", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"touched\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub enum Method<T = String> {\n    Disabled,\n    Enabled { cursor: i32, text: T },\n}\n\
         pub fn shift<M>(method: &mut Method, _: M) {\n    \
             if let Method::Enabled { cursor, .. } = method {\n        *cursor -= 1;\n    }\n}\n",
    )
    .unwrap();
    let main = "fn main() {\n    shapes::shift(&mut shapes::Method::Disabled, ());\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let shapes = *within.first().unwrap();
    let touches = super::fixed::touches(
        "+\tshapes::shift@src/lib.rs:5:1\tmatch\tshapes::Method@src/lib.rs:1:1\tstd::string::String\tEnabled\n\
         +\tshapes::shift@src/lib.rs:5:1\tvariant\tshapes::Method@src/lib.rs:1:1\t\tDisabled\n",
    )
    .into_iter()
    .map(|touch| (shapes, touch))
    .collect::<Vec<_>>();
    let touched = Reach::touched(&crates, &within, &touches);
    let _ = std::fs::remove_dir_all(&root);
    let string = super::fixed::Fixed::Std("std::string::String".to_owned(), Vec::new());
    for member in ["Enabled", "Disabled"] {
        let found = touched
            .iter()
            .find(|touched| touched.member == member)
            .unwrap_or_else(|| panic!("no touch of {member}: {touched:?}"));
        assert_eq!(
            found.arguments,
            [("T".to_owned(), string.clone())],
            "{found:?}"
        );
    }
}

/// A crate body that builds a type at `&str` fixes it there, and what the
/// type's own methods touch at its impl's parameter is held there too
/// (D1157.2), as iced_core's `Input::input_method` builds the
/// `InputMethod<&str>` its `to_owned` matches.
#[test]
fn a_type_built_at_a_string_slice_holds_what_its_own_methods_touch() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-touched-built", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"touched\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub enum Method<T = String> {\n    Disabled,\n    Enabled(T, Option<Shown<T>>),\n}\n\
         pub struct Shown<T> { pub content: T }\n\
         impl<T> Shown<T> { pub fn read(&self) -> &T { &self.content } }\n\
         impl<T> Method<T> {\n    \
             pub fn enabled(&self) -> bool { matches!(self, Method::Enabled(..)) }\n}\n\
         pub fn asked(text: &str) -> Method<&str> { Method::Enabled(text, None) }\n",
    )
    .unwrap();
    let main = "fn main() {\n    shapes::asked(\"a\");\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let shapes = *within.first().unwrap();
    let touches = super::fixed::touches(
        "+\tshapes::asked@src/lib.rs:8:1\tvariant\tshapes::Method@src/lib.rs:1:1\t&str\tEnabled\n\
         +\tshapes::{impl#0}::enabled@src/lib.rs:6:5\tmatch\tshapes::Method@src/lib.rs:1:1\tT\tEnabled\n\
         +\tshapes::{impl#1}::read@src/lib.rs:6:20\tfield\tshapes::Shown@src/lib.rs:5:1\tT\tcontent\n",
    )
    .into_iter()
    .map(|touch| (shapes, touch))
    .collect::<Vec<_>>();
    let touched = Reach::touched(&crates, &within, &touches);
    let built = Reach::touched_where_built(&crates, &within, &touches, &touched);
    let _ = std::fs::remove_dir_all(&root);
    let at = [("T".to_owned(), super::fixed::Fixed::Str)];
    assert!(
        touched
            .iter()
            .any(|touched| touched.kind == "variant" && touched.arguments == at),
        "{touched:?}"
    );
    assert!(
        built
            .iter()
            .any(|touched| touched.kind == "match" && touched.arguments == at),
        "{built:?}"
    );
    // A type a field of the built one holds is held at `&str` with it.
    assert!(
        built
            .iter()
            .any(|touched| touched.name == "Shown" && touched.arguments == at),
        "{built:?}"
    );
}

/// A recorded coercion of a borrow of a crate's type to a crate trait's
/// object pairs the type with the trait, at whatever arguments the body
/// writes (D1157.2), as iced_widget's `ComboBox::operate` lends its
/// `Input<Renderer>` as a `&mut dyn Focusable`. One of a box pairs nothing:
/// a call that borrows an object takes no box.
#[test]
fn a_recorded_unsizing_of_a_borrow_pairs_its_type_with_the_objects_trait() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-unsized", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("shapes/src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"unsized\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shapes/src/lib.rs"),
        "pub trait Focus { fn focus(&mut self); }\n\
         pub struct Input<R>(pub R);\n\
         impl<R> Focus for Input<R> { fn focus(&mut self) {} }\n\
         pub struct Boxed;\n\
         impl Focus for Boxed { fn focus(&mut self) {} }\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = shapes::Input(1u8);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let shapes = *within.first().unwrap();
    let touches = super::fixed::touches(
        "+\tshapes::shown@src/lib.rs:9:1\tunsize\tshapes::Input@src/lib.rs:2:1\tRenderer\t&mut shapes::Focus\n\
         +\tshapes::shown@src/lib.rs:9:1\tunsize\tshapes::Boxed@src/lib.rs:4:1\t\tBox shapes::Focus\n\
         +\tshapes::shown@src/lib.rs:9:1\tunsize\talloc::string::String@src/string.rs:9:1\t\t&mut shapes::Focus\n\
         +\tshapes::shown@src/lib.rs:9:1\tunsize\tu8\t\t& shapes::Focus\n",
    )
    .into_iter()
    .map(|touch| (shapes, touch))
    .collect::<Vec<_>>();
    let objected = Reach::unsized_to_objects(&crates, &within, &touches);
    let touched = Reach::touched(&crates, &within, &touches);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        objected
            .iter()
            .map(|objected| {
                let owner = match &objected.owner {
                    super::fixed::Coerced::Declared(owner) => owner.name.as_str(),
                    super::fixed::Coerced::Plain(name) => name.as_str(),
                };
                (owner, objected.trait_.name.as_str())
            })
            .collect::<Vec<_>>(),
        [("Input", "Focus"), ("String", "Focus"), ("u8", "Focus")]
    );
    assert!(touched.is_empty(), "{touched:?}");
}

/// A recorded call of another crate's free generic function at that
/// crate's own concrete type, in an inline module, fixes the function at
/// it (D1157.2), though the walk reads only the caller's crate, as iced_widget's `log::trace!` calls log's
/// `__private_api::log` at `[(), GlobalLogger]`; one at a caller's
/// parameter fixes nothing.
#[test]
fn a_recorded_call_fixes_a_free_generic_function_at_its_types() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reach-{}-free", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let crates = [
        (
            "sinks",
            "",
            "pub trait Sink { fn sent(&self) -> usize; }\n\
             pub mod __private_api {\n    \
                 pub struct GlobalSink;\n    \
                 impl crate::Sink for GlobalSink { fn sent(&self) -> usize { 0 } }\n    \
                 pub fn sent<K, S: crate::Sink>(sink: S, _: K) -> usize { sink.sent() }\n}\n",
        ),
        (
            "widget",
            "sinks = { path = \"../sinks\" }\n",
            "pub fn draw<T>(value: T) -> usize {\n    \
                 sinks::__private_api::sent(sinks::__private_api::GlobalSink, ())\n}\n",
        ),
    ];
    for (name, dependencies, text) in crates {
        std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 publish = false\n\n[dependencies]\n{dependencies}"
            ),
        )
        .unwrap();
        std::fs::write(root.join(name).join("src/lib.rs"), text).unwrap();
    }
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"free\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nwidget = { path = \"widget\" }\n\n[workspace]\n",
    )
    .unwrap();
    let main = "fn main() {\n    let _ = widget::draw(1u8);\n}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let file = root.join("src/main.rs");
    let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
    let within = (0..crates.graph().package_ids().count())
        .filter(|index| !crates.is_program(*index))
        .collect::<std::collections::BTreeSet<_>>();
    let widget = within
        .iter()
        .copied()
        .find(|index| crates.graph().library(*index).map(|(name, _)| name) == Some("widget"))
        .unwrap();
    let mut typed = super::fixed::Typed::new();
    super::fixed::typed_calls(
        "widget::draw@src/lib.rs:1:1\tsinks::__private_api::sent@src/lib.rs:5:5\t\
         (), sinks::__private_api::GlobalSink\t\t\n\
         widget::draw@src/lib.rs:1:1\tsinks::__private_api::sent@src/lib.rs:5:5\t\
         T, sinks::__private_api::GlobalSink\t\t\n",
        widget,
        &mut typed,
    );
    // The walk reads the caller's crate alone, as a configuration's linked
    // set holds iced_widget and not log.
    let within = std::collections::BTreeSet::from([widget]);
    let reach = Reach::prepared(&crates, &within, None, Some(typed));
    let _ = std::fs::remove_dir_all(&root);
    let [called] = &reach.functions[..] else {
        panic!("not one call: {:?}", reach.functions);
    };
    assert_eq!(
        (called.module.as_slice(), called.name.as_str()),
        (["__private_api".to_owned()].as_slice(), "sent")
    );
    assert_eq!(called.arguments.len(), 2, "{called:?}");
    assert_eq!(
        called.arguments[0],
        super::fixed::Fixed::Primitive("()".to_owned())
    );
    assert!(
        format!("{:?}", called.arguments[1]).contains("name: \"GlobalSink\""),
        "{called:?}"
    );
}
