use std::path::Path;
use std::rc::Rc;

use rawr_identity::{Definition, Selector};
use rawr_import_vocabulary::classify::representability::convert::{Builtin, Holder, Type};

use super::verdict::{self, Build, Coverage, Verdict};
use super::{of_uses, Instance, Program};
use rawr_import_vocabulary::surface::instance::ScriptImpl;
use rawr_resolve::imported_use::ImportedUse;
use rawr_runtime::Span;

/// A use of the crate item at `path`, called at `types`.
fn called(path: &str, types: &[Type]) -> ImportedUse {
    ImportedUse {
        source: rawr_runtime::program::source::Id::ROOT,
        path: path.into(),
        definition: None,
        selector: Selector::Function {
            item: Definition::authenticated([0; 32]),
        },
        types: types.into(),
        open: false,
        beyond_class: false,
        unlent: false,
        constants: Box::default(),
        functions: Box::default(),
        mappers: Box::default(),
        callable: false,
        slots: Box::default(),
        fillers: Box::default(),
        application: None,
        stand_in_row: false,
        span: Span::NONE,
    }
}

/// The program's `From<Mood> for Tint`: an impl for a crate type, which
/// no stand-in carries.
fn from_mood(mood: &Type) -> ScriptImpl {
    ScriptImpl::new(
        Type::Nominal {
            definition: Definition::authenticated([7; 32]),
            arguments: Box::default(),
        },
        "From".into(),
        Box::new([mood.clone()]),
        Box::default(),
        Box::default(),
        Box::default(),
    )
}

/// The instances `of_uses` runs from source among `uses` against
/// `coverage`, `crosses` saying which cross with `From<Mood> for Tint`,
/// each naming a resident type where `resident` says so.
fn sourced(
    program: &Program,
    uses: &[ImportedUse],
    coverage: Coverage<'_>,
    crosses: impl Fn(&ImportedUse) -> bool,
    resident: bool,
) -> Vec<Instance> {
    let mood = mood();
    let crossing = |using: &ImportedUse| -> Box<[ScriptImpl]> {
        if crosses(using) {
            Box::new([from_mood(&mood)])
        } else {
            Box::default()
        }
    };
    let resident = |_: &ImportedUse| resident;
    of_uses(
        program,
        uses,
        || None,
        &Build::new(coverage, &crossing, &resident),
    )
    .instances
}

/// The program's `Mood`, a type of its own.
fn mood() -> Type {
    Type::Script {
        path: "crossing::Mood".into(),
        arguments: Box::default(),
        holder: Holder::Proxy,
    }
}

/// The program of `variant`, a `variants` file of the crossing fixture,
/// written out at `name` beside the fixture's crates.
fn crossing_program(name: &str, variant: &str) -> (std::path::PathBuf, Program) {
    let source = crate::crate_source::fixture::crossing();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    crate::crate_source::fixture::copy_crossing(&root);
    let main = std::fs::read_to_string(source.join("variants").join(variant)).unwrap();
    std::fs::write(root.join("src/main.rs"), &main).unwrap();
    let program = Program {
        manifest: root.join("Cargo.toml"),
        modules: vec![(
            Vec::new(),
            root.join("src/main.rs"),
            Rc::from(main.as_str()),
        )],
        configurations: std::cell::RefCell::default(),
    };
    (root, program)
}

/// Rule C on a round of `tinted_shaded.rs`. `shade`, `draw` and the
/// generic method `Style::retinted` at the program's `Mood` need its
/// `From<Mood> for Tint` to cross, so the next round runs each from its
/// source. `tallied` at `Mood` asks nothing of it a stand-in lacks, and
/// `shade` at a `u8` and `coats` at a `Tint` are at native types, so a
/// start's runner holds them. A later save whose runner lacks `shade` at
/// a `u8` runs it from source too. `plain` is concrete, and
/// `std::mem::take` is no crate item. `parts::tally`, which `events`
/// re-exports, is kept by its own crate's path.
#[test]
fn a_round_gives_the_next_the_crate_generic_instances_it_runs_from_source() {
    let (root, program) = crossing_program("interpreted", "tinted_shaded.rs");
    let mood = mood();
    let uses = [
        called("events::tinted::shade", &[Type::Builtin(Builtin::U8)]),
        called("events::tinted::shade", std::slice::from_ref(&mood)),
        called("events::tinted::draw", std::slice::from_ref(&mood)),
        called(
            "events::tinted::Style::retinted",
            std::slice::from_ref(&mood),
        ),
        called("events::tinted::tallied", std::slice::from_ref(&mood)),
        called("events::tinted::plain", &[]),
        called("events::tinted::coats", &[Type::Unit]),
        called("std::mem::take", &[Type::Unit]),
    ];
    // The program's `From<Mood> for Tint` crosses with each use at `Mood`
    // whose bounds it meets; `tallied` bounds its `S` by nothing.
    let crosses = |using: &ImportedUse| {
        using.types.contains(&mood) && using.path.as_str() != "events::tinted::tallied"
    };
    let names = |instances: &[Instance]| {
        instances
            .iter()
            .map(|instance| instance.item.canonical.name.clone())
            .collect::<Vec<_>>()
    };
    let started = sourced(&program, &uses, Coverage::Plan, crosses, false);
    // A use the build holds natively as a resident type never runs from
    // source (D1156.1).
    assert!(sourced(&program, &uses, Coverage::Unheld, crosses, true).is_empty());
    assert_eq!(names(&started), ["shade", "draw", "impl#2::retinted"]);
    assert_eq!(*started[0].types, *std::slice::from_ref(&mood));
    // A later runner that holds every use but `shade`'s.
    let mut held = uses
        .iter()
        .filter(|using| using.path.as_str() != "events::tinted::shade")
        .cloned()
        .collect::<Vec<_>>();
    held.sort_unstable();
    let saved = sourced(&program, &uses, Coverage::Prepared(&held), crosses, false);
    assert_eq!(
        names(&saved),
        ["shade", "shade", "draw", "impl#2::retinted"]
    );
    assert_eq!(*saved[0].types, [Type::Builtin(Builtin::U8)]);
    assert!(sourced(&program, &uses[5..6], Coverage::Unheld, |_| true, false).is_empty());
    // A use at a type the check left to rustc to infer that no input
    // names has no exact instance in the runner, so it runs from source
    // though covered. One an input names, as an opaque value's, is
    // rustc's to infer from the argument, so it stays native.
    let given = called(
        "events::tinted::tallied",
        &[Type::Option(Box::new(Type::Inferred))],
    );
    let open = ImportedUse {
        open: true,
        ..given.clone()
    };
    let inferred = sourced(&program, &[open], Coverage::Plan, |_| false, false);
    assert_eq!(names(&inferred), ["tallied"]);
    // A use whose bound asks of a program type what the runner's class
    // can't answer runs from source though covered (D1136).
    let defaulted = ImportedUse {
        beyond_class: true,
        unlent: false,
        ..given.clone()
    };
    let beyond = sourced(&program, &[defaulted], Coverage::Plan, |_| false, false);
    assert_eq!(names(&beyond), ["tallied"]);
    assert!(sourced(&program, &[given], Coverage::Plan, |_| false, false).is_empty());
    // A module `events` re-exports from `parts` is read as `parts`' own,
    // in `parts`' scope, never as a module of `events`.
    let tally = called("events::tally::tallied", &[Type::Builtin(Builtin::U8)]);
    let reexported = sourced(&program, &[tally], Coverage::Unheld, |_| false, false);
    assert_eq!(names(&reexported), ["tallied"]);
    assert_eq!(&*reexported[0].module, ["parts", "tally"]);
    // A trait's provided member over its `Self`, as `column!`'s
    // `$crate::core::Widget::_boxed`, is the trait's own member, read from
    // the root of the crate a macro's `$crate` names, and the runner
    // holding none of it at a type runs it from source (D1144.5).
    let held = |path: &str| called(path, &[Type::Builtin(Builtin::U8)]);
    let provided = sourced(
        &program,
        &[
            held("events::framed::Shown::__rawr_self::held"),
            held("events::__rawr_crate_events_0123456789abcdef::framed::Shown::__rawr_self::held"),
        ],
        Coverage::Unheld,
        |_| false,
        false,
    );
    assert_eq!(names(&provided), ["Shown::held", "Shown::held"]);
    let _ = std::fs::remove_dir_all(&root);
}

/// A crate function runs from source by its signature when one of its
/// type parameters is bound by a trait that makes a value from none, in
/// its generics or its `where` clause, as `iced::run`'s `State: Default`
/// (D1156.4). A bound the runner's class answers, or a bound on no type
/// parameter of its own, keeps it native.
#[test]
fn a_function_runs_from_source_by_a_bound_the_class_cant_answer() {
    let beyond = super::bounds_beyond_class;
    assert!(beyond(
        "pub fn run<State, Message>(update: impl Fn(&mut State, Message)) -> Result\n\
         where\n    State: Default + 'static,\n    Message: Send,\n{ todo!() }"
    ));
    assert!(beyond(
        "fn parse<T: core::str::FromStr>(text: &str) -> T { todo!() }"
    ));
    assert!(!beyond(
        "pub fn text<T: Display>(value: T) -> Text { todo!() }"
    ));
    assert!(!beyond(
        "pub fn label<'a, T: Into<Cow<'a, str>>>(value: T) {}"
    ));
    assert!(!beyond("pub fn reset(value: impl Default) {}"));
}

/// A program's first use of a crate's generic function through another
/// module's re-export, as a save's first `text(..)` names iced_widget's
/// `helpers::text` through `iced::widget`, is that function, which the
/// save's round runs from source (`Rounds::function_from_source`,
/// D1152.5). A path to no function is no instance.
#[test]
fn a_reexported_generic_function_a_save_first_names_runs_from_source() {
    let source = crate::crate_source::fixture::crossing();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-first-named-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    crate::crate_source::fixture::copy_crossing(&root);
    let main = std::fs::read_to_string(source.join("variants/via_boxed.rs")).unwrap();
    std::fs::write(root.join("src/main.rs"), &main).unwrap();
    let program = Program {
        manifest: root.join("Cargo.toml"),
        modules: vec![(
            Vec::new(),
            root.join("src/main.rs"),
            Rc::from(main.as_str()),
        )],
        configurations: std::cell::RefCell::default(),
    };
    let refused = |path: &str| {
        super::refused(
            &program,
            || None,
            path,
            super::Namespace::Value,
            "first named",
            Box::default(),
            rawr_runtime::program::source::Id::ROOT,
            Span::NONE,
        )
    };
    let text = refused("events::via::text").expect("the re-exported `text` runs from source");
    assert_eq!(text.item.canonical.name, "text");
    assert!(refused("events::via::missing").is_none());
    let _ = std::fs::remove_dir_all(&root);
}

/// The check and the runner reach one verdict on each crate use (D1186.1):
/// the check decides `tinted_shaded.rs`'s uses against the native
/// generation plan, and a runner whose carrier holds exactly what that
/// plan builds, the uses the check left native, decides each the same.
/// `shade` and `draw` at `Mood` cross with `From<Mood> for Tint`, a use
/// open to rustc runs from source, `tallied` at `Mood` and `shade` at a
/// `u8` stay native, `plain` is concrete, and `std::mem::take` is no
/// crate item.
#[test]
fn a_runner_built_from_the_checks_plan_reaches_its_verdicts() {
    let (root, program) = crossing_program("verdicts", "tinted_shaded.rs");
    let mood = mood();
    let open = ImportedUse {
        open: true,
        ..called(
            "events::tinted::tallied",
            &[Type::Option(Box::new(Type::Builtin(Builtin::U8)))],
        )
    };
    let uses = [
        called("events::tinted::shade", &[Type::Builtin(Builtin::U8)]),
        called("events::tinted::shade", std::slice::from_ref(&mood)),
        called("events::tinted::draw", std::slice::from_ref(&mood)),
        called("events::tinted::tallied", std::slice::from_ref(&mood)),
        called("events::tinted::plain", &[]),
        called("events::tinted::coats", &[Type::Unit]),
        called("std::mem::take", &[Type::Unit]),
        open,
    ];
    let crossing = |using: &ImportedUse| -> Box<[ScriptImpl]> {
        if using.types.contains(&mood) && using.path.as_str() != "events::tinted::tallied" {
            Box::new([from_mood(&mood)])
        } else {
            Box::default()
        }
    };
    let resident = |_: &ImportedUse| false;
    let configuration = program
        .configuration(None)
        .expect("the fixture's crates index");
    let form = |using: &ImportedUse| {
        configuration
            .item(&super::item_path(using), super::namespace(&using.selector))
            .is_some_and(|item| item.from_source)
    };
    let decide = |build: &Build<'_>| {
        uses.iter()
            .map(|using| verdict::of(using, build, || form(using)))
            .collect::<Vec<_>>()
    };
    let checked = decide(&Build::new(Coverage::Plan, &crossing, &resident));
    assert_eq!(
        checked,
        [
            Verdict::Native,
            Verdict::Source(verdict::Why::Crosses),
            Verdict::Source(verdict::Why::Crosses),
            Verdict::Native,
            Verdict::Native,
            Verdict::Native,
            Verdict::Native,
            Verdict::Source(verdict::Why::Open),
        ]
    );
    // The plan builds each use the check leaves native: the carrier of
    // the runner it makes covers exactly those.
    let paths = uses
        .iter()
        .map(|using| rawr_runtime::host::path::public(&using.path).into_owned())
        .collect::<Vec<_>>();
    let impls = uses.iter().map(crossing).collect::<Vec<_>>();
    let native = (0..uses.len())
        .filter(|at| checked[*at] == Verdict::Native)
        .collect::<Vec<_>>();
    let entries = (0..native.len())
        .map(|entry| ([entry as u8 + 1; 32], [0; 32], 0))
        .collect::<Vec<_>>();
    let covered = native
        .iter()
        .enumerate()
        .map(|(entry, at)| (entry, verdict::facts(&uses[*at], &paths[*at], &impls[*at])))
        .collect::<Vec<_>>();
    let carrier = rawr_import_model::runner::manifest::Carrier::transform(
        &rawr_import_model::runner::manifest::carrier_fixture_covering(&entries, &covered),
    )
    .expect("the fixture carrier reads");
    let ran = decide(&Build::new(
        Coverage::Carrier(&carrier),
        &crossing,
        &resident,
    ));
    assert_eq!(ran, checked);
    let _ = std::fs::remove_dir_all(&root);
}

/// A reveal's rounds ask one boundary about the same uses again, and each
/// answer is the one a new boundary gives: where another round read the use
/// from another place, and where the program's `From<Mood> for Tint` joined
/// between the rounds, which runs `shade` at `Mood` from source though the
/// build holds it.
#[test]
fn a_boundary_asked_again_answers_as_a_new_one_does() {
    use rawr_lower::Sourcing as _;
    let (root, program) = crossing_program("asked-again", "tinted_shaded.rs");
    let mood = mood();
    let shade = called("events::tinted::shade", std::slice::from_ref(&mood));
    let uses = [
        shade.clone(),
        ImportedUse {
            source: rawr_runtime::program::source::Id::from_index(1),
            ..shade.clone()
        },
        called("events::tinted::shade", &[Type::Builtin(Builtin::U8)]),
        called("events::tinted::plain", &[]),
        called("std::mem::take", &[Type::Unit]),
    ];
    // The build holds `shade` at `Mood` alone.
    let carrier = rawr_import_model::runner::manifest::Carrier::transform(
        &rawr_import_model::runner::manifest::carrier_fixture_covering(
            &[([1; 32], [0; 32], 0)],
            &[(0, verdict::facts(&shade, &shade.path, &[]))],
        ),
    )
    .expect("the fixture carrier reads");
    let from_mood = rawr_lower::NativeImpl {
        owner: "crossing::Mood".into(),
        program: "".into(),
        script: from_mood(&mood),
    };
    let engine = rawr_runtime::Engine::new();
    let store = || None;
    let boundary = || {
        super::Boundary::new(
            &program,
            &store,
            Coverage::Carrier(&carrier),
            engine.host_registry(),
        )
    };
    let kept = boundary();
    let joined = std::slice::from_ref(&from_mood);
    let rounds: [&[rawr_lower::NativeImpl]; 4] = [&[], &[], joined, joined];
    for impls in rounds {
        for using in &uses {
            let fresh = boundary();
            let source = kept.source(using, impls, "");
            assert_eq!(source, fresh.source(using, impls, ""), "{using:?}");
            assert_eq!(
                kept.stand_ins(using, impls, ""),
                fresh.stand_ins(using, impls, ""),
                "{using:?}"
            );
            if using.types.contains(&mood) {
                assert_eq!(source.is_some(), !impls.is_empty(), "{using:?}");
            }
        }
        for path in [
            "events::tinted::shade",
            "events::tinted::Style::retinted",
            "events::tinted::missing",
            "std::mem::take",
        ] {
            assert_eq!(kept.declared(path), boundary().declared(path), "{path}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A member of an inherent impl of a type its crate's root re-exports from
/// a private module, as iced_core's `pub use size::Size;` (#2698): the
/// build holds `Size::align` where it holds `Size`, at the root, so a
/// from-source body's call of it stays native and never asks for a piece,
/// whose body would build a native `Vector` from source. A member the
/// build holds nowhere still runs from source.
#[test]
fn a_member_the_build_holds_where_its_owner_is_re_exported_is_no_piece() {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-held-member-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let main = "fn main() {}\n";
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\ndeep = { path = \"deep\" }\n\n[workspace]\n",
        ),
        ("src/main.rs", main),
        (
            "deep/Cargo.toml",
            "[package]\nname = \"deep\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("deep/src/lib.rs", "mod cells;\npub use cells::Tree;\n"),
        (
            "deep/src/cells.rs",
            "pub struct Tree;\n\
             impl Tree {\n    pub fn adopt<T>(&self, value: T) -> T { value }\n    \
             pub fn graft<T>(&self, value: T) -> T { value }\n}\n",
        ),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let program = Program {
        manifest: root.join("Cargo.toml"),
        modules: vec![(Vec::new(), root.join("src/main.rs"), Rc::from(main))],
        configurations: std::cell::RefCell::default(),
    };
    let mut engine = rawr_runtime::Engine::new();
    let mut deep = facade::Builder::new("deep", facade::Abi::new(1).unwrap()).unwrap();
    struct Tree;
    deep.type_::<Tree>("Tree", &[], &[]).unwrap();
    deep.inherent("Tree", &["adopt", "graft"]);
    let mut adopt = signature::Builder::new();
    adopt.type_parameter("T", &[]).unwrap();
    adopt.parameter(type_ref::Type::parameter("T").unwrap());
    adopt.output(type_ref::Type::parameter("T").unwrap());
    deep.item(
        item::Definition::method(
            "Tree::adopt",
            rawr_runtime::receiver::Mode::Shared,
            adopt.finish(),
        )
        .unwrap(),
    )
    .unwrap();
    engine.register_host_facade(deep.finish().unwrap()).unwrap();
    let store = || None;
    let boundary = super::Boundary::new(&program, &store, Coverage::Unheld, engine.host_registry());
    let declared = |path: &str| rawr_lower::Sourcing::declared(&boundary, path);
    assert_eq!(
        declared("deep::Tree::adopt"),
        None,
        "the build holds `adopt` at `deep::Tree::adopt`"
    );
    assert!(
        declared("deep::Tree::graft").is_some(),
        "the build holds `graft` nowhere, so it runs from source"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A function's written result is the path its type arguments make an
/// instance of the call's (#2698): iced's `container` gives `Container`,
/// past a closure's arrow among its parameters, while a result at a
/// lifetime alone, a concrete one or `impl Trait` gives nothing.
#[test]
fn a_written_result_is_a_path_at_the_function_s_own_type_parameters() {
    let result = |text: &str| super::written_result(text, 0..text.len());
    assert_eq!(
        result(
            "pub fn container<'a, W, Theme>(content: W) -> Container<'a, W, Theme>\n\
             where\n    Theme: container::Catalog + 'a,\n{\n    Container::new(content)\n}"
        ),
        Some(vec!["Container".to_owned()])
    );
    assert_eq!(
        result("fn mapped<T>(f: impl Fn(u8) -> T) -> crate::boxes::Boxed<T> { todo!() }"),
        Some(vec![
            "crate".to_owned(),
            "boxes".to_owned(),
            "Boxed".to_owned()
        ])
    );
    assert_eq!(
        result("fn named<'a>(text: &'a str) -> Text<'a> { todo!() }"),
        None
    );
    assert_eq!(
        result("fn concrete<T>(value: T) -> Boxed<i64> { todo!() }"),
        None
    );
    assert_eq!(
        result("fn hidden<W>(content: W) -> impl Widget<W> { content }"),
        None
    );
}

/// A type's piece holds what the types it holds name in turn (#2698):
/// iced_widget's `Scrollable` keeps a private `State` whose field is a
/// private `Segment` and whose impl builds a private `Target`, so its
/// piece declares all three, while a type the build holds stays out.
#[test]
fn a_type_s_piece_holds_what_its_held_types_name() {
    let text = "pub struct Scrollable { content: u8 }\n\
                impl Scrollable { fn state(&self) -> State { State::new() } }\n\
                struct State { segment: Segment }\n\
                impl State { fn new() -> Self { let _ = Target { at: 0 }; todo!() } }\n\
                struct Segment { start: Length }\n\
                struct Target { at: u8 }\n\
                pub struct Length;\n\
                struct Unused;\n";
    let closure = super::Closure::of(text, super::Root::Type("Scrollable"), |sibling| {
        sibling.name != "Length"
    });
    assert_eq!(
        closure.types.iter().copied().collect::<Vec<_>>(),
        ["Scrollable", "Segment", "State", "Target"]
    );
}

/// A generic parameter is no sibling of its name where it is in scope:
/// iced_widget's `Container` implements `Widget<.., Renderer>` at its
/// own `Renderer`, so its piece holds no alias `Renderer` of the module,
/// nor the private module the alias names. A path's `Renderer` is the
/// alias.
#[test]
fn a_generic_parameter_names_no_sibling_in_its_scope() {
    let text = "mod backend { pub struct Gpu; }\n\
                pub type Renderer = Wrap<backend::Gpu>;\n\
                pub struct Wrap<B>(B);\n\
                pub struct Framer<W> { content: W }\n\
                impl<W, Renderer> Show<Renderer> for Framer<W> {\n    \
                    fn show(&self) { draw::<Renderer>(); }\n}\n\
                pub fn framed<Renderer>() -> self::Renderer { todo!() }\n";
    let closure = super::Closure::of(text, super::Root::Type("Framer"), |_| true);
    assert_eq!(
        closure.types.iter().copied().collect::<Vec<_>>(),
        ["Framer"]
    );
    assert!(closure.modules.is_empty());
    let closure = super::Closure::of(text, super::Root::Function("framed"), |_| true);
    assert_eq!(
        closure.types.iter().copied().collect::<Vec<_>>(),
        ["Renderer", "Wrap"]
    );
    assert_eq!(
        closure.modules.iter().copied().collect::<Vec<_>>(),
        ["backend"]
    );
}

/// A crate type the build holds where an ancestor re-exports it, as
/// iced_core's root holds `Size` through `pub use size::Size;`, is no
/// first use of a call that names it (D1156.1, D1187.5): the save never
/// opens its private module, whose crate root would follow. A type the
/// build holds nowhere is.
#[test]
fn a_type_the_build_holds_where_it_is_re_exported_is_no_first_use() {
    use rawr_runtime::host::facade;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-reexported-first-use-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let main = "fn main() { deep::plant(1u8); }\n";
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\ndeep = { path = \"deep\" }\n\n[workspace]\n",
        ),
        ("src/main.rs", main),
        (
            "deep/Cargo.toml",
            "[package]\nname = \"deep\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (
            "deep/src/lib.rs",
            "mod cells;\npub use cells::Tree;\npub struct Leaf<T>(T);\n\
             pub fn plant<T>(value: T) -> (Tree<T>, Leaf<T>) { todo!() }\n",
        ),
        ("deep/src/cells.rs", "pub struct Tree<T>(T);\n"),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let program = Program {
        manifest: root.join("Cargo.toml"),
        modules: vec![(Vec::new(), root.join("src/main.rs"), Rc::from(main))],
        configurations: std::cell::RefCell::default(),
    };
    let mut engine = rawr_runtime::Engine::new();
    let mut deep = facade::Builder::new("deep", facade::Abi::new(1).unwrap()).unwrap();
    struct Tree;
    deep.type_::<Tree>("Tree", &["T"], &[]).unwrap();
    engine.register_host_facade(deep.finish().unwrap()).unwrap();
    let called = [vec!["deep".to_owned(), "plant".to_owned()]];
    let (first, _) =
        super::first_used_types_sourced(&program, &called, engine.host_registry(), None, || None);
    let seeds = first
        .iter()
        .map(|(seed, _)| seed.as_str())
        .collect::<Vec<_>>();
    assert!(seeds.iter().any(|seed| seed.ends_with("Leaf")), "{seeds:?}");
    assert!(!seeds.iter().any(|seed| seed.contains("Tree")), "{seeds:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A function that returns its own type by its bare name builds it at its
/// defaults, whatever instance it is called at, as iced_core's
/// `Preedit<T>::to_owned` builds a `Preedit<String>`.
#[test]
fn a_function_returns_its_own_type_at_its_defaults_by_its_bare_name() {
    let returns = |text: &str| super::returns_bare(text, 0..text.len(), "Preedit");
    assert!(returns(
        "fn to_owned(&self) -> Preedit where T: AsRef<str> { Preedit { content } }"
    ));
    assert!(returns(
        "fn held(&self, f: fn() -> T) -> Option<Preedit> { None }"
    ));
    assert!(!returns("fn new() -> Self { Preedit { content } }"));
    assert!(!returns(
        "fn with(content: Preedit) -> Preedit<T> { Preedit { content } }"
    ));
    assert!(!returns(
        "fn read(f: fn() -> Preedit) { Preedit { content }; }"
    ));
}

/// A trait's path is the first the crates' index resolves, the program's
/// own before one through a module rawr writes, as the registry lists
/// iced_core's `Focusable` first through two of them, which names nothing
/// in the index.
#[test]
fn a_traits_path_is_the_first_the_index_resolves() {
    let paths = [
        "__rawr_a::__rawr_b::Focusable",
        "__rawr_a::Focusable",
        "a::Focusable",
    ]
    .map(|path| path.split("::").map(String::from).collect::<Vec<_>>());
    let picked = |resolves: &[&str]| {
        super::resolved_path(paths.to_vec(), |path| resolves.contains(&&*path.join("::")))
            .map(|path| path.join("::"))
    };
    assert_eq!(
        picked(&["__rawr_a::Focusable", "a::Focusable"]).as_deref(),
        Some("a::Focusable")
    );
    assert_eq!(
        picked(&["__rawr_a::Focusable"]).as_deref(),
        Some("__rawr_a::Focusable")
    );
    assert_eq!(picked(&[]), None);
}
