use std::path::Path;
use std::rc::Rc;

use rawr_identity::{Definition, Selector};
use rawr_import_vocabulary::classify::representability::convert::{Builtin, Holder, Type};

use super::{of_uses, Program};
use rawr_resolve::imported_use::ImportedUse;
use rawr_runtime::Span;

/// A use of the crate item at `path`, called at `types`.
fn called(path: &str, types: &[Type]) -> ImportedUse {
    ImportedUse {
        source: rawr_runtime::program::source::Id::ROOT,
        path: path.into(),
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
        span: Span::NONE,
    }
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
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("import-cli/tests/fixtures/crossing");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-interpreted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    for part in ["Cargo.toml", "events", "parts", "relay"] {
        copy(&source.join(part), &root.join(part));
    }
    let main = std::fs::read_to_string(source.join("variants/tinted_shaded.rs")).unwrap();
    std::fs::write(root.join("src/main.rs"), &main).unwrap();
    let program = Program {
        manifest: root.join("Cargo.toml"),
        modules: vec![(
            Vec::new(),
            root.join("src/main.rs"),
            Rc::from(main.as_str()),
        )],
    };
    let mood = Type::Script {
        path: "crossing::Mood".into(),
        arguments: Box::default(),
        holder: Holder::Proxy,
    };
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
    let names = |instances: &[super::Instance]| {
        instances
            .iter()
            .map(|instance| instance.item.canonical.name.clone())
            .collect::<Vec<_>>()
    };
    let started = of_uses(&program, &uses, || None, crosses, |_| true, |_| false);
    // A use the build holds natively as a resident type never runs from
    // source (D1156.1).
    assert!(of_uses(&program, &uses, || None, crosses, |_| false, |_| true).is_empty());
    assert_eq!(names(&started), ["shade", "draw", "impl#2::retinted"]);
    assert_eq!(*started[0].types, *std::slice::from_ref(&mood));
    let saved = of_uses(
        &program,
        &uses,
        || None,
        crosses,
        |using| using.path.as_str() != "events::tinted::shade",
        |_| false,
    );
    assert_eq!(
        names(&saved),
        ["shade", "shade", "draw", "impl#2::retinted"]
    );
    assert_eq!(*saved[0].types, [Type::Builtin(Builtin::U8)]);
    assert!(of_uses(
        &program,
        &uses[5..6],
        || None,
        |_| true,
        |_| false,
        |_| false
    )
    .is_empty());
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
    let inferred = of_uses(&program, &[open], || None, |_| false, |_| true, |_| false);
    assert_eq!(names(&inferred), ["tallied"]);
    // A use whose bound asks of a program type what the runner's class
    // can't answer runs from source though covered (D1136).
    let defaulted = ImportedUse {
        beyond_class: true,
        unlent: false,
        ..given.clone()
    };
    let beyond = of_uses(
        &program,
        &[defaulted],
        || None,
        |_| false,
        |_| true,
        |_| false,
    );
    assert_eq!(names(&beyond), ["tallied"]);
    assert!(of_uses(&program, &[given], || None, |_| false, |_| true, |_| false).is_empty());
    // A module `events` re-exports from `parts` is read as `parts`' own,
    // in `parts`' scope, never as a module of `events`.
    let tally = called("events::tally::tallied", &[Type::Builtin(Builtin::U8)]);
    let reexported = of_uses(&program, &[tally], || None, |_| false, |_| false, |_| false);
    assert_eq!(names(&reexported), ["tallied"]);
    assert_eq!(&*reexported[0].module, ["parts", "tally"]);
    // A trait's provided member over its `Self`, as `column!`'s
    // `$crate::core::Widget::_boxed`, is the trait's own member, read from
    // the root of the crate a macro's `$crate` names, and the runner
    // holding none of it at a type runs it from source (D1144.5).
    let held = |path: &str| called(path, &[Type::Builtin(Builtin::U8)]);
    let provided = of_uses(
        &program,
        &[
            held("events::framed::Shown::__rawr_self::held"),
            held("events::__rawr_crate_events_0123456789abcdef::framed::Shown::__rawr_self::held"),
        ],
        || None,
        |_| false,
        |_| false,
        |_| false,
    );
    assert_eq!(names(&provided), ["Shown::held", "Shown::held"]);
    // A first-used crate type is the same item whichever path spells it:
    // the program's own, or the runner's hidden dependency on its crate,
    // as the registry names it (D1152.5).
    let first = |path: &str| super::FirstUsed {
        path: path.into(),
        arguments: Box::default(),
        source: rawr_runtime::program::source::Id::ROOT,
        span: Span::NONE,
    };
    let opened = super::of_types(
        &program,
        &[
            first("events::widgets::Container"),
            first("__rawr_source_events::widgets::Container"),
        ],
        || None,
    );
    assert_eq!(names(&opened), ["Container", "Container"]);
    assert_eq!(opened[0].item.canonical, opened[1].item.canonical);
    let _ = std::fs::remove_dir_all(&root);
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap_or_else(|error| panic!("{}: {error}", from.display()));
    }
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
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("import-cli/tests/fixtures/crossing");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-first-named-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    for part in ["Cargo.toml", "events", "parts", "relay"] {
        copy(&source.join(part), &root.join(part));
    }
    let main = std::fs::read_to_string(source.join("variants/via_boxed.rs")).unwrap();
    std::fs::write(root.join("src/main.rs"), &main).unwrap();
    let program = Program {
        manifest: root.join("Cargo.toml"),
        modules: vec![(
            Vec::new(),
            root.join("src/main.rs"),
            Rc::from(main.as_str()),
        )],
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
