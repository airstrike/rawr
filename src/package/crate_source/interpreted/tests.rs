use std::path::Path;
use std::rc::Rc;

use rawr_import::classify::representability::convert::{Builtin, Holder, Type};
use rawr_import::surface::identity::{Definition, Selector};

use super::{of_uses, Program};
use crate::resolve::lower_nominal::ImportedUse;
use crate::Span;

/// A use of the crate item at `path`, called at `types`.
fn called(path: &str, types: &[Type]) -> ImportedUse {
    ImportedUse {
        source: crate::program::source::Id::ROOT,
        path: path.into(),
        selector: Selector::Function {
            item: Definition::authenticated([0; 32]),
        },
        types: types.into(),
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

/// A round of `tinted_shaded.rs` gives the next round `shade` at a `u8`
/// and at the program's `Mood`, `draw` at `Mood` and the generic method
/// `Style::retinted`, each from its source. `plain` and `shaded` are
/// concrete, a use the runner covers stays native, and `std::mem::take`
/// is no crate item.
#[test]
fn a_round_gives_the_next_the_crate_generic_instances_it_runs_from_source() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("import-cli/tests/fixtures/crossing");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/tmp")
        .join(format!("rawr-interpreted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    for part in ["Cargo.toml", "events", "parts"] {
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
        called("events::tinted::plain", &[]),
        called("events::tinted::coats", &[Type::Unit]),
        called("std::mem::take", &[Type::Unit]),
    ];
    let interpreted = of_uses(&program, &uses, None, |using| {
        using.path.as_str() == "events::tinted::coats"
    });
    let names = interpreted
        .iter()
        .map(|instance| instance.item.canonical.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["shade", "shade", "draw", "impl#2::retinted"]);
    assert_eq!(*interpreted[0].types, [Type::Builtin(Builtin::U8)]);
    assert!(of_uses(&program, &uses[4..5], None, |_| false).is_empty());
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
