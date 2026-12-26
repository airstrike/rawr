use super::fixtures::compiler;
use super::{Error, Output};
use rawr_identity::{Definition, Selector};
use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
use rawr_runtime::{host, Engine};

pub(crate) fn source(label: &str) -> String {
    format!(
        r#"
#[derive(Default)] struct State {{ value: i64 }}
#[derive(Clone)] enum Message {{ Tick }}
impl State {{
    fn update(&mut self, message: Message) {{ self.value = native::echo(7); }}
    fn view(&self) -> iced::Element<Message> {{ panic!("{label}") }}
}}
pub fn main() {{ let mut state = State::default(); state.update(Message::Tick); }}
"#
    )
}

pub(crate) fn snapshot(source: &str) -> crate::snapshot::Snapshot {
    let path = std::path::PathBuf::from("/resident-fixture/main.rs");
    crate::snapshot::Snapshot::new(path.clone(), vec![(path, source.into())]).unwrap()
}

pub(crate) fn native_snapshot(source: &str) -> crate::snapshot::Snapshot {
    let root = std::path::Path::new("/resident-fixture");
    let entry = root.join("src/main.rs");
    crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"resident\"\n[dependencies]\nnative = { path = \"native\" }\n"
                    .into(),
            ),
            (entry, source.into()),
        ],
    )
    .unwrap()
}

/// A save that edits one function's body lowers that body alone: the
/// runner's cache keeps every other body of the source, whose own text,
/// place and numbering are as they were (D1152.2).
#[test]
fn a_body_edit_lowers_only_that_body() {
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut crate::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(&source(label)),
            &mut allocation,
            Some(cache),
        )
        .unwrap_or_else(|_| panic!("the fixture compiles"));
    };
    compile("Foo", &mut cache);
    let started = cache.bodies_lowered();
    assert!(started >= 3, "the start lowers each body: {started}");
    compile("Bar", &mut cache);
    assert_eq!(
        cache.bodies_lowered() - started,
        1,
        "the save lowers only view, whose body changed"
    );
}

/// A save whose part reuses all but one of its bodies keeps the part
/// whole as it lowered it, renewed hits beside the one it lowered, so the
/// next compile of the same text reuses the part and lowers nothing; each
/// lowers the program a fresh compile does (D1152.2, #2698).
#[test]
fn a_part_kept_from_its_reused_bodies_lowers_as_a_fresh_compile() {
    let engine = compiler();
    let compile = |label: &str, cache: &mut crate::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        let output = Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(&source(label)),
            &mut allocation,
            Some(cache),
        )
        .unwrap_or_else(|_| panic!("the fixture compiles"));
        let (_, ast) = output.candidate.with_top_level();
        format!("{ast:?}")
    };
    let mut cache = crate::import::resident::Cache::new();
    compile("Foo", &mut cache);
    let saved = compile("Bar", &mut cache);
    let lowered = cache.bodies_lowered();
    let again = compile("Bar", &mut cache);
    assert_eq!(
        cache.bodies_lowered(),
        lowered,
        "the same text reuses the part whole"
    );
    let fresh = compile("Bar", &mut crate::import::resident::Cache::new());
    assert_eq!(saved, fresh, "the part a save reassembled");
    assert_eq!(again, fresh, "the part it kept whole");
}

/// A save that edits one function's body, its length too, walks none of
/// the program's declarations again: what each source reads of the
/// program is read from the walks the compile before made (D1152.2).
#[test]
fn a_body_edit_walks_no_declaration_again() {
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut crate::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(&source(label)),
            &mut allocation,
            Some(cache),
        )
        .unwrap_or_else(|_| panic!("the fixture compiles"));
    };
    compile("Foo", &mut cache);
    let started = cache.walks_made();
    assert!(started >= 1, "the start walks the declarations: {started}");
    compile("Foo again", &mut cache);
    assert_eq!(
        cache.walks_made(),
        started,
        "the save reads each walk the start made"
    );
}

#[test]
fn snapshot_pass_retains_candidate_and_native_uses_together() {
    let engine = compiler();
    let text = source("Foo");
    let snapshot = snapshot(&text);
    let mut allocation = host::TestImportAllocation::default();
    let output = Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot,
        &mut allocation,
        None,
    )
    .unwrap();
    assert_eq!(output.candidate.source().entry_source().text(), text);
    assert_eq!(output.imported.uses.len(), 1);
    let use_ = &output.imported.uses[0];
    assert_eq!(use_.path, "native::echo");
    assert_eq!(&*use_.types, &[Type::Builtin(Builtin::I64)]);
    assert!(allocation.usage().0 > 0 && allocation.usage().1 > 0);

    let generation = output.candidate.id();
    let (candidate, _ast) = output.candidate.with_top_level();
    assert_eq!(candidate.id(), generation);
}

#[test]
fn body_edit_keeps_native_requirements_but_retains_fresh_source() {
    let engine = compiler();
    let first = Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(&source("Foo")),
        &mut host::TestImportAllocation::default(),
        None,
    )
    .unwrap();
    let edited = source("Bar");
    let next = Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(&edited),
        &mut host::TestImportAllocation::default(),
        None,
    )
    .unwrap();
    assert_eq!(first.imported.uses, next.imported.uses);
    assert_ne!(first.candidate.id(), next.candidate.id());
    assert_eq!(next.candidate.source().entry_source().text(), edited);
}

#[test]
fn resource_refusal_is_not_a_source_or_native_preparation_miss() {
    let engine = compiler();
    let error = match Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(&source("Foo")),
        &mut host::TestImportAllocation::new(0, 0),
        None,
    ) {
        Ok(_) => panic!("zero retained budget must refuse imported-use capture"),
        Err(error) => error,
    };
    assert!(matches!(error, Error::Resource(_)));
}

#[test]
fn type_error_keeps_the_actual_snapshot_diagnostic() {
    let engine = compiler();
    let text = source("Foo").replace("native::echo(7)", "native::echo(true)");
    let error = match Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(&text),
        &mut host::TestImportAllocation::default(),
        None,
    ) {
        Ok(_) => panic!("bool cannot replace an i64 field"),
        Err(error) => error,
    };
    let Error::Source(error) = error else {
        panic!("type error must remain a source diagnostic")
    };
    let report = error.report().unwrap();
    assert!(report.sources().iter().any(|source| source.text() == text));
    assert!(report.message().contains("type"));
}

#[test]
fn an_uncovered_use_names_its_types_by_path() {
    let mut builder =
        host::facade::Builder::new("crt", host::facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    builder
        .imported_type(
            "Frame",
            host::type_def::import::Identity::new([0x61; 32]),
            &[],
            Box::from(["T".into()]),
            Box::from([None]),
            host::type_def::Shape::Opaque.into(),
            &mut allocation,
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    let unbound = super::Unbound {
        at: None,
        miss: None,
        resident: None,
        what: Some("`crt::widget::draw`".to_owned()),
        types: Box::from([
            Type::Script {
                path: "app::Message".into(),
                arguments: Box::default(),
                holder: Default::default(),
            },
            Type::Nominal {
                definition: Definition::authenticated([0x61; 32]),
                arguments: Box::from([Type::Builtin(Builtin::U32)]),
            },
            Type::Borrowed {
                mutable: true,
                ty: Box::new(Type::Nominal {
                    definition: Definition::authenticated([0x7f; 32]),
                    arguments: Box::default(),
                }),
            },
        ]),
    };

    assert_eq!(
        unbound.describe(engine.host_registry()),
        "`crt::widget::draw` at types [app::Message (the program's), \
         crt::Frame<u32>, &mut <definition 7f7f7f7f>]"
    );
}

#[derive(Clone)]
struct Square;
#[derive(Clone)]
struct Boxed;

/// The `shapes` crate's facade: its trait `Shape<M>`, whose method
/// `boxed` over `Self` a program's type calls, and `impl<M> Shape<M> for
/// Square`, a native instance of it at each `M` a call fixes, and
/// `square()`, which makes a `Square`. `Shape::paint(&mut self, impl
/// Into<u32>)` takes a parameter its argument fills, and `impl<M> Shape<M>
/// for Boxed<M>` gives it, its `M` fixed by the receiver's type. `Shape`
/// declares `type Size`, which Square's impl gives as `u32`. The crate's
/// imported `Disc`, which `disc()` makes, has `impl<M> Shape<M> for
/// Disc`, whose `size(&self) -> u32` names no `M`, so only a call through
/// the trait fixes it, and whose `visit(&self, visitor: &mut dyn Visit)`
/// takes an object.
fn shapes_facade() -> host::facade::Definition {
    shapes_loaded(Shapes::Named)
}

/// What a `shapes` facade holds beside what `shapes_facade` says.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Shapes {
    /// Nothing.
    Named,
    /// The type `Hexagon`, as a growth that loads more of the crate
    /// installs it.
    Grown,
    /// The trait's stand-in object, which a program's value crosses
    /// `boxed` as, as a widget crosses iced's `Widget::_boxed`.
    Objects,
}

#[derive(Clone)]
struct Hexagon;

/// The `shapes` crate's facade, with what `held` says too.
fn shapes_loaded(held: Shapes) -> host::facade::Definition {
    use rawr_import_vocabulary::classify::representability::signature::{
        argument_impl_name, object_input_name,
    };
    let identity = [0x61; 32];
    let own = argument_impl_name(0);
    let mut builder =
        host::facade::Builder::new("shapes", host::facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    builder.type_::<Square>("Square", &[], &[]).unwrap();
    if held == Shapes::Grown {
        builder.type_::<Hexagon>("Hexagon", &[], &[]).unwrap();
    }
    builder
        .imported_type(
            "Disc",
            host::type_def::import::Identity::new([0x69; 32]),
            &[],
            Box::default(),
            Box::default(),
            host::type_def::Shape::Opaque.into(),
            &mut allocation,
        )
        .unwrap();
    builder.type_::<Boxed>("Boxed", &["M"], &[]).unwrap();
    builder
        .module("Shape")
        .unwrap()
        .module("Shape::__rawr_self")
        .unwrap()
        .trait_header(
            "Shape",
            identity,
            Box::from(["M".into()]),
            Box::from([None]),
            None,
            (held == Shapes::Objects).then(Box::default),
            Box::from(["Size".into()]),
            Box::default(),
        )
        .unwrap()
        .impl_header(host::facade::ImplHeader::new(
            Box::from(["M".into()]),
            identity,
            Box::from([host::type_ref::Type::parameter("M").unwrap()]),
            host::type_ref::Type::registered("Square").unwrap(),
            Box::default(),
            Box::default(),
            Box::from([(
                "Size".into(),
                host::type_ref::Type::builtin(host::type_ref::Builtin::primitive("u32").unwrap()),
            )]),
            Box::default(),
        ))
        .unwrap()
        .impl_header(host::facade::ImplHeader::new(
            Box::from(["M".into()]),
            identity,
            Box::from([host::type_ref::Type::parameter("M").unwrap()]),
            host::type_ref::Type::applied("Boxed", [host::type_ref::Type::parameter("M").unwrap()])
                .unwrap(),
            Box::default(),
            Box::default(),
            Box::default(),
            Box::default(),
        ))
        .unwrap()
        .impl_header(host::facade::ImplHeader::new(
            Box::from(["M".into()]),
            identity,
            Box::from([host::type_ref::Type::parameter("M").unwrap()]),
            host::type_ref::Type::registered("Disc").unwrap(),
            Box::default(),
            Box::default(),
            Box::default(),
            Box::default(),
        ))
        .unwrap();
    let boxed = |own: Option<&str>| {
        let mut signature = host::signature::Builder::new();
        signature.type_parameter("M", &[]).unwrap();
        if let Some(own) = own {
            signature.type_parameter(own, &[]).unwrap();
            signature.parameter(host::type_ref::Type::parameter(own).unwrap());
            if held == Shapes::Objects {
                let message = host::signature::Pattern::Parameter("M".into());
                signature
                    .relation(
                        host::signature::Relation::new(
                            own,
                            Box::from([message]),
                            Default::default(),
                        )
                        .of_trait(Some(identity)),
                    )
                    .unwrap();
            }
        }
        signature.output(
            host::type_ref::Type::applied("Boxed", [host::type_ref::Type::parameter("M").unwrap()])
                .unwrap(),
        );
        signature.finish()
    };
    builder
        .item(
            host::item::Definition::function("Shape::__rawr_self::boxed", boxed(Some(&own)))
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x62; 32]),
                }),
        )
        .unwrap()
        .item(
            host::item::Definition::method(
                "Square::boxed",
                rawr_runtime::receiver::Mode::Owned,
                boxed(None),
            )
            .unwrap()
            .imported(Selector::Function {
                item: Definition::authenticated([0x63; 32]),
            })
            .implementing(Some(identity)),
        )
        .unwrap();
    // `fn paint(&mut self, width: impl Into<u32>)`, whose `impl` is a
    // parameter the call's argument fills, after `Self`'s over `Self`.
    let paint = |own: Option<&str>| {
        let width = argument_impl_name(u32::from(own.is_some()));
        let mut signature = host::signature::Builder::new();
        signature.type_parameter("M", &[]).unwrap();
        if let Some(own) = own {
            signature.type_parameter(own, &[]).unwrap();
            signature.parameter(host::type_ref::Type::reference(
                true,
                host::type_ref::Type::parameter(own).unwrap(),
            ));
        }
        signature.type_parameter(&*width, &[]).unwrap();
        signature.parameter(host::type_ref::Type::parameter(&*width).unwrap());
        signature.finish()
    };
    builder
        .item(
            host::item::Definition::function("Shape::__rawr_self::paint", paint(Some(&own)))
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x65; 32]),
                }),
        )
        .unwrap()
        .item(
            host::item::Definition::method(
                "Boxed::paint",
                rawr_runtime::receiver::Mode::Mutable,
                paint(None),
            )
            .unwrap()
            .imported(Selector::Function {
                item: Definition::authenticated([0x66; 32]),
            })
            .implementing(Some(identity)),
        )
        .unwrap();
    // `fn size(&self) -> u32`, whose signature names no `M`.
    let size = |own: Option<&str>| {
        let mut signature = host::signature::Builder::new();
        if let Some(own) = own {
            signature.type_parameter("M", &[]).unwrap();
            signature.type_parameter(own, &[]).unwrap();
            signature.parameter(host::type_ref::Type::reference(
                false,
                host::type_ref::Type::parameter(own).unwrap(),
            ));
        }
        signature.output(host::type_ref::Type::builtin(
            host::type_ref::Builtin::primitive("u32").unwrap(),
        ));
        signature.finish()
    };
    builder
        .item(
            host::item::Definition::function("Shape::__rawr_self::size", size(Some(&own)))
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x67; 32]),
                }),
        )
        .unwrap()
        .item(
            host::item::Definition::method(
                "Disc::size",
                rawr_runtime::receiver::Mode::Shared,
                size(None),
            )
            .unwrap()
            .imported(Selector::Function {
                item: Definition::authenticated([0x68; 32]),
            })
            .implementing(Some(identity)),
        )
        .unwrap();
    // `trait Visit {}`, whose header records no stand-in object, as iced's
    // `Operation`'s doesn't, and `fn visit(&self, visitor:
    // &mut dyn Visit)`, whose object input is a parameter of its own.
    let visit_identity = [0x6a; 32];
    builder
        .trait_header(
            "Visit",
            visit_identity,
            Box::default(),
            Box::default(),
            None,
            None,
            Box::default(),
            Box::default(),
        )
        .unwrap();
    let visit = |own: Option<&str>| {
        let object = object_input_name(0);
        let mut signature = host::signature::Builder::new();
        if let Some(own) = own {
            signature.type_parameter("M", &[]).unwrap();
            signature.type_parameter(own, &[]).unwrap();
            signature.parameter(host::type_ref::Type::reference(
                false,
                host::type_ref::Type::parameter(own).unwrap(),
            ));
        }
        signature.type_parameter(&*object, &[]).unwrap();
        signature.parameter(host::type_ref::Type::reference(
            true,
            host::type_ref::Type::parameter(&*object).unwrap(),
        ));
        signature
            .relation(
                host::signature::Relation::new(&*object, Box::default(), Default::default())
                    .of_trait(Some(visit_identity)),
            )
            .unwrap();
        signature.finish()
    };
    builder
        .item(
            host::item::Definition::function("Shape::__rawr_self::visit", visit(Some(&own)))
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x6b; 32]),
                }),
        )
        .unwrap()
        .item(
            host::item::Definition::method(
                "Disc::visit",
                rawr_runtime::receiver::Mode::Shared,
                visit(None),
            )
            .unwrap()
            .imported(Selector::Function {
                item: Definition::authenticated([0x6c; 32]),
            })
            .implementing(Some(identity)),
        )
        .unwrap();
    let mut square = host::signature::Builder::new();
    square.output(host::type_ref::Type::registered("Square").unwrap());
    let mut disc = host::signature::Builder::new();
    disc.output(host::type_ref::Type::registered("Disc").unwrap());
    builder
        .item(
            host::item::Definition::function("square", square.finish())
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x64; 32]),
                }),
        )
        .unwrap()
        .item(
            host::item::Definition::function("disc", disc.finish())
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x6d; 32]),
                }),
        )
        .unwrap();
    // `fn held<M>() -> Box<dyn Shape<M>>`, whose object native code made,
    // and `size` of the trait's object, which its vtable dispatches.
    if held == Shapes::Objects {
        let object = |pointer| {
            host::type_ref::Type::object(
                pointer,
                identity,
                Box::from([host::type_ref::Type::parameter("M").unwrap()]),
                Box::default(),
                Box::default(),
            )
        };
        let mut made = host::signature::Builder::new();
        made.type_parameter("M", &[]).unwrap();
        made.output(object(rawr_identity::object::Pointer::Boxed));
        let mut size = host::signature::Builder::new();
        size.type_parameter("M", &[]).unwrap();
        size.parameter(object(rawr_identity::object::Pointer::Shared));
        size.output(host::type_ref::Type::builtin(
            host::type_ref::Builtin::primitive("u32").unwrap(),
        ));
        builder
            .item(
                host::item::Definition::function("held", made.finish())
                    .unwrap()
                    .imported(Selector::Function {
                        item: Definition::authenticated([0x6e; 32]),
                    }),
            )
            .unwrap()
            .module("Shape::__rawr_dyn")
            .unwrap()
            .item(
                host::item::Definition::function("Shape::__rawr_dyn::size", size.finish())
                    .unwrap()
                    .imported(Selector::Function {
                        item: Definition::authenticated([0x6f; 32]),
                    }),
            )
            .unwrap();
    }
    builder
        .finish_imported(Box::default(), &mut allocation)
        .unwrap()
        .0
}

/// A save that edits a body binds no crate trait instance again: the
/// instance a call of a trait's method over `Self` fixes, `Shape<Message>`
/// at the program's `Circle` here, is read from the cell the start made,
/// and lowering after reveal reads it too (D1152.1). The cell binds what
/// the call proves, never another impl's member, as `Square::boxed`
/// (#2698).
#[test]
fn a_body_edit_binds_no_trait_instance_again() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = |label: &str| {
        format!(
            r#"
#[derive(Clone)] enum Message {{ Tick }}
#[derive(Clone)] struct Circle;
impl shapes::Shape<Message> for Circle {{}}
fn shown() -> shapes::Boxed<Message> {{ let _ = "{label}"; shapes::Shape::boxed(Circle) }}
pub fn main() {{ let _ = shown(); }}
"#
        )
    };
    let mut cache = crate::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut crate::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        let output = Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(&source(label)),
            &mut allocation,
            Some(cache),
        )
        .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
        let mut paths = output
            .imported
            .uses
            .iter()
            .map(|used| (used.path.to_string(), used.types.clone()))
            .collect::<Vec<_>>();
        paths.sort();
        paths
    };
    let before = cache.instances_bound();
    let started = compile("Foo", &mut cache);
    assert!(
        !started
            .iter()
            .any(|(path, _)| path == "shapes::Square::boxed"),
        "the instance binds no other impl's member: {started:?}"
    );
    let bound = cache.instances_bound() - before;
    assert_eq!(bound, 1, "the start binds Shape<Message> once");
    assert_eq!(
        compile("Bar", &mut cache),
        started,
        "the save binds the same uses"
    );
    assert_eq!(
        cache.instances_bound() - before,
        bound,
        "the save binds no instance again"
    );
}

/// A reveal of an opaque output binds no crate trait instance: it keeps
/// the output alone and drops its uses, and the lowering that keeps them
/// binds them. A later runner, whose thread holds no cell, reuses the kept
/// lowering of the opaque function on a save that edits another body, so
/// the save binds nothing, where its reveal bound `Shape<Message>`'s
/// instance only to fill the cell (M1's edit2, #2698).
#[test]
fn an_opaque_reveal_binds_no_trait_instance() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = |label: &str| {
        format!(
            r#"
#[derive(Clone)] enum Message {{ Tick }}
#[derive(Clone)] struct Circle;
impl shapes::Shape<Message> for Circle {{}}
fn shown() -> impl shapes::Shape<Message> {{ let _: shapes::Boxed<Message> = shapes::Shape::boxed(Circle); Circle }}
pub fn main() {{ let _ = "{label}"; let _ = shown(); }}
"#
        )
    };
    let mut cache = crate::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut crate::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        let output = Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(&source(label)),
            &mut allocation,
            Some(cache),
        )
        .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
        let mut paths = output
            .imported
            .uses
            .iter()
            .map(|used| (used.path.to_string(), used.types.clone()))
            .collect::<Vec<_>>();
        paths.sort();
        paths
    };
    let before = cache.instances_bound();
    let started = compile("Foo", &mut cache);
    assert_eq!(
        cache.instances_bound() - before,
        1,
        "the start's lowering binds Shape<Message> once"
    );
    rawr_lower::fixtures::forget_kept_cells();
    let before = cache.instances_bound();
    assert_eq!(
        compile("Bar", &mut cache),
        started,
        "the save keeps the opaque function's uses"
    );
    assert_eq!(
        cache.instances_bound() - before,
        0,
        "the save's reveal binds no instance"
    );
}

#[derive(Clone)]
struct Triangle;

/// The `extra` crate's facade: its type `Triangle`, and, when `shapes` is
/// true, its impl of `shapes::Shape<M>` with the member `boxed`, which a
/// cell of that trait selects.
fn extra_facade(shapes: bool) -> host::facade::Definition {
    let identity = [0x61; 32];
    let mut builder =
        host::facade::Builder::new("extra", host::facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<Triangle>("Triangle", &[], &[]).unwrap();
    if shapes {
        builder
            .trait_header(
                "Shape",
                identity,
                Box::from(["M".into()]),
                Box::from([None]),
                None,
                None,
                Box::from(["Size".into()]),
                Box::default(),
            )
            .unwrap()
            .impl_header(host::facade::ImplHeader::new(
                Box::from(["M".into()]),
                identity,
                Box::from([host::type_ref::Type::parameter("M").unwrap()]),
                host::type_ref::Type::registered("Triangle").unwrap(),
                Box::default(),
                Box::default(),
                Box::default(),
                Box::default(),
            ))
            .unwrap();
        let mut boxed = host::signature::Builder::new();
        boxed.type_parameter("M", &[]).unwrap();
        boxed.output(host::type_ref::Type::registered("Triangle").unwrap());
        builder
            .item(
                host::item::Definition::method(
                    "Triangle::boxed",
                    rawr_runtime::receiver::Mode::Owned,
                    boxed.finish(),
                )
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x70; 32]),
                })
                .implementing(Some(identity)),
            )
            .unwrap();
    }
    builder
        .finish_imported(Box::default(), &mut host::TestImportAllocation::default())
        .unwrap()
        .0
}

/// The source a trait cell test compiles: a program impl of
/// `shapes::Shape<Message>`, whose call fixes the cell of that trait at
/// `Message`.
const CELL_SOURCE: &str = r"
#[derive(Clone)] enum Message { Tick }
#[derive(Clone)] struct Circle;
impl shapes::Shape<Message> for Circle {}
fn shown() -> shapes::Boxed<Message> { shapes::Shape::boxed(Circle) }
pub fn main() { let _ = shown(); }
";

/// The native uses the native build's planner reads of `CELL_SOURCE`
/// against `engine`, sorted: the whole inventory of the trait instance
/// its call fixes, from the cells the thread keeps (#2698).
fn cell_uses(engine: &Engine) -> Uses {
    let mut paths = planned(engine, CELL_SOURCE)
        .uses
        .iter()
        .map(|used| (used.path.to_string(), used.types.clone()))
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

/// What a compile of `CELL_SOURCE` binds on a thread that has kept no
/// cell, against the facades `facades` gives.
fn fresh_cell_uses(facades: fn() -> Vec<host::facade::Definition>) -> Uses {
    std::thread::spawn(move || cell_uses(&engine_of(facades())))
        .join()
        .unwrap()
}

/// An engine with `facades` installed.
fn engine_of(facades: Vec<host::facade::Definition>) -> Engine {
    let mut engine = Engine::new();
    for facade in facades {
        engine.register_host_facade(facade).unwrap();
    }
    engine
}

/// The native uses a compile binds, each by its path and its types.
type Uses = Vec<(String, Box<[Type]>)>;

/// What each kept cell's uses are written with after `mark_kept_cells`,
/// so a compile's uses show which cells it reused.
const KEPT: &str = "#kept";

/// `uses` with `KEPT` taken out of each path, and whether any held it.
fn unmarked(uses: Uses) -> (Uses, bool) {
    let marked = uses.iter().any(|(path, _)| path.ends_with(KEPT));
    let mut uses = uses
        .into_iter()
        .map(|(path, types)| (path.trim_end_matches(KEPT).to_owned(), types))
        .collect::<Vec<_>>();
    uses.sort();
    (uses, marked)
}

/// A plan of `CELL_SOURCE` against `before`, then, with each cell it
/// keeps marked, one against `after` on the same thread: whether the
/// second reused a kept cell, and what it bound, which is what a fresh
/// plan against `after` binds.
fn grown(
    before: fn() -> Vec<host::facade::Definition>,
    after: fn() -> Vec<host::facade::Definition>,
) -> (bool, Uses) {
    std::thread::spawn(move || {
        cell_uses(&engine_of(before()));
        assert!(
            rawr_lower::fixtures::mark_kept_cells(KEPT) > 0,
            "the start keeps the cell of Shape<Message>"
        );
        let (uses, reused) = unmarked(cell_uses(&engine_of(after())));
        assert_eq!(
            uses,
            fresh_cell_uses(after),
            "a fresh compile binds the same"
        );
        (reused, uses)
    })
    .join()
    .unwrap()
}

/// A growth that installs a facade with nothing a trait cell read keeps
/// the cell, which binds what a fresh compile against the grown registry
/// does (D1167.2, D1166).
#[test]
fn a_growth_that_installs_an_unrelated_facade_keeps_each_trait_cell() {
    let (reused, _) = grown(
        || vec![shapes_facade()],
        || vec![shapes_facade(), extra_facade(false)],
    );
    assert!(reused, "the growth keeps the cell");
}

/// A growth that loads more of a crate a trait cell read, without
/// changing what its queries answered, keeps the cell: what it read of the
/// facade is the entries its queries found, not the facade's fingerprint
/// (D1167.2, #2698).
#[test]
fn a_growth_that_loads_more_of_a_crate_a_trait_cell_read_keeps_it() {
    let (reused, _) = grown(
        || vec![shapes_facade()],
        || vec![shapes_loaded(Shapes::Grown)],
    );
    assert!(reused, "loading more of shapes keeps the cell");
}

/// A growth that installs a facade with an impl of a trait a cell read
/// reads the cell again: the compile after it binds what a fresh compile
/// against the grown registry does (D1167.2, D1166): the plan's cell binds
/// the new impl's member.
#[test]
fn a_growth_that_adds_an_impl_a_trait_cell_selects_binds_it_again() {
    let (reused, uses) = grown(
        || vec![shapes_facade()],
        || vec![shapes_facade(), extra_facade(true)],
    );
    assert!(!reused, "the cell is bound again");
    assert!(
        uses.iter()
            .any(|(path, _)| path == "extra::Triangle::boxed"),
        "the cell binds the impl the growth adds: {uses:?}"
    );
}

/// A build that holds each use of `output` but those `unheld` names, as
/// a runner's carrier holds what its compile used: every use at its
/// public path, with the program's impls that cross with its types.
fn holding(
    output: &Output,
    unheld: impl Fn(&str) -> bool,
) -> rawr_import_model::runner::manifest::Carrier {
    use rawr_import_model::runner::manifest;
    let imported = &output.imported;
    let held = imported
        .uses
        .iter()
        .map(|used| {
            let path = host::path::public(&used.path);
            let impls = crate::import::crossing_impls(
                &used.types,
                &imported.impls,
                imported.programs.source(used.source),
            );
            (used, path, impls)
        })
        .filter(|(_, path, _)| !unheld(path))
        .collect::<Vec<_>>();
    // One adapter row each, of its own identity.
    let entries = (1..=held.len())
        .map(|row| {
            let mut identity = [0; 32];
            identity[..8].copy_from_slice(&(row as u64).to_le_bytes());
            (identity, [0; 32], 0)
        })
        .collect::<Vec<_>>();
    let covered = held
        .iter()
        .enumerate()
        .map(|(row, (used, path, impls))| {
            (row, crate::crate_source::verdict::facts(used, path, impls))
        })
        .collect::<Vec<_>>();
    manifest::Carrier::transform(&manifest::carrier_fixture_covering(&entries, &covered))
        .expect("the fixture carrier reads")
}

/// The program `source`, compiled as a save compiles it against
/// `engine`, lent `cache`.
fn saved(
    engine: &Engine,
    source: &str,
    cache: Option<&mut crate::import::resident::Cache>,
) -> Output {
    Output::transform_plain(
        crate::Compiler::new(engine),
        &snapshot(source),
        &mut host::TestImportAllocation::default(),
        cache,
    )
    .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"))
}

/// A save that coerces one crate type to a trait is admitted by a build
/// that holds no member of the trait's other impls (#2698), as a save
/// that boxes iced's `Text` is by a build without `Checkbox::new`:
/// boxing `Disc` uses the call alone, whose adapter compiles Disc's native
/// impl whole, and never `Square::boxed` or `Boxed::paint`, which only the
/// native build's plan prepares.
#[test]
fn a_coercion_of_one_crate_type_needs_no_member_of_another_impl() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = r"
pub fn main() { let _: shapes::Boxed<u32> = shapes::Shape::boxed(shapes::disc()); }
";
    let output = saved(&engine, source, None);
    let paths = output
        .imported
        .uses
        .iter()
        .map(|used| used.path.to_string())
        .collect::<Vec<_>>();
    assert!(
        paths
            .iter()
            .any(|path| path == "shapes::Shape::__rawr_self::boxed"),
        "the call is the trait's member over Disc: {paths:?}"
    );
    let other =
        |path: &str| path.starts_with("shapes::Square") || path.starts_with("shapes::Boxed");
    assert!(
        !paths.iter().any(|path| other(path)),
        "no other impl's member is bound: {paths:?}"
    );
    let carrier = holding(&output, other);
    if let super::Coverage::Uncovered(unbound) = output.cover(&carrier) {
        panic!(
            "the save is admitted: {}",
            unbound.describe(engine.host_registry())
        );
    }
}

/// A save that boxes a program's own value as the trait's stand-in object
/// is admitted by a build that holds no member of the trait's native impls
/// (#2698), as a save whose `column!` first boxes a `Container` run from
/// iced's source is by a build without `Checkbox::new`. The stand-in's own
/// member is all it binds, where it bound every native impl's members once
/// the value had become the object. The native build's plan of the same
/// program still prepares every native impl's members.
#[test]
fn a_programs_value_boxed_as_the_stand_in_needs_no_native_impls_member() {
    let engine = engine_of(vec![shapes_loaded(Shapes::Objects)]);
    let output = saved(&engine, CELL_SOURCE, None);
    let uses = &output.imported.uses;
    assert!(
        uses.iter().any(|used| {
            used.path.as_str() == "shapes::Shape::__rawr_self::boxed"
                && used.types.iter().any(|ty| matches!(ty, Type::Object(_)))
        }),
        "Circle crosses as the trait's object: {uses:?}"
    );
    let other =
        |path: &str| path.starts_with("shapes::Square") || path.starts_with("shapes::Boxed");
    assert!(
        !uses.iter().any(|used| other(&used.path)),
        "no native impl's member is bound: {uses:?}"
    );
    let carrier = holding(&output, other);
    if let super::Coverage::Uncovered(unbound) = output.cover(&carrier) {
        panic!(
            "the save is admitted: {}",
            unbound.describe(engine.host_registry())
        );
    }
    let planned = cell_uses(&engine);
    for member in [
        "shapes::Square::boxed",
        "shapes::Disc::size",
        "shapes::Disc::visit",
    ] {
        assert!(
            planned.iter().any(|(path, _)| path == member),
            "the plan prepares {member}: {planned:?}"
        );
    }
}

/// A save that calls a trait's method on an object native code made is
/// refused by a build that lacks the method's adapter for the object, or
/// the item that makes the object, whose own compiled code holds the native
/// impl its vtable names. So no such object reaches a build without its
/// impl, and a build that holds both admits the save.
#[test]
fn a_call_on_an_object_native_code_made_needs_its_maker_and_its_method() {
    let engine = engine_of(vec![shapes_loaded(Shapes::Objects)]);
    let source = r"
#[derive(Clone)] enum Message { Tick }
pub fn main() {
    let shape: Box<dyn shapes::Shape<Message>> = shapes::held();
    let _ = shape.size();
}
";
    let admitted = |unheld: Option<[u8; 32]>| {
        let mut output = saved(&engine, source, None);
        let unheld = unheld.map(|item| Selector::Function {
            item: Definition::authenticated(item),
        });
        let uses = output.imported.uses.clone();
        output.imported.uses = uses
            .iter()
            .filter(|used| Some(&used.selector) != unheld.as_ref())
            .cloned()
            .collect();
        let carrier = holding(&output, |_| false);
        output.imported.uses = uses;
        matches!(output.cover(&carrier), super::Coverage::Matched(_))
    };
    assert!(admitted(None), "a build that holds both admits the save");
    assert!(!admitted(Some([0x6e; 32])), "`held` makes the object");
    assert!(!admitted(Some([0x6f; 32])), "`size` dispatches on it");
}

/// A program whose opaque `made` boxes the crate's `Disc`, which its reveal
/// reads for the type it hides.
const OPAQUE_SOURCE: &str = r"
#[derive(Clone)] enum Message { Tick }
fn made() -> impl shapes::Shape<Message> { shapes::Shape::boxed(shapes::disc()) }
pub fn main() { let _ = made(); }
";

/// What a save of `OPAQUE_SOURCE` gives on a thread that has kept no cell,
/// its reveal reading as the native build's plan's does when `ahead`
/// (`reading_ahead`): the lowered program and its uses, whether a build
/// that holds no member of `Square`'s or `Boxed`'s impl admits it, the
/// paths the thread's kept cells bind after it, and what the planner then
/// reads on that thread.
fn opaque_save(ahead: bool) -> (String, Uses, bool, Vec<String>, String) {
    std::thread::spawn(move || {
        let engine = engine_of(vec![shapes_facade()]);
        let compile = || saved(&engine, OPAQUE_SOURCE, None);
        let output = if ahead {
            rawr_lower::fixtures::reading_ahead(compile)
        } else {
            compile()
        };
        let (uses, _) = unmarked(
            output
                .imported
                .uses
                .iter()
                .map(|used| (used.path.to_string(), used.types.clone()))
                .collect(),
        );
        let other =
            |path: &str| path.starts_with("shapes::Square") || path.starts_with("shapes::Boxed");
        let carrier = holding(&output, other);
        // The lowered program, read from the output the carrier admits.
        let (lowered, admitted) = match output.cover(&carrier) {
            super::Coverage::Matched(matched) => {
                let (_, ast) = matched.output.candidate.with_top_level();
                (format!("{ast:?}"), true)
            }
            super::Coverage::Uncovered(unbound) => {
                (unbound.describe(engine.host_registry()).to_string(), false)
            }
        };
        let cells = rawr_lower::fixtures::kept_cell_paths();
        let imported = planned(&engine, OPAQUE_SOURCE);
        let plan = format!("{:?}\n{:?}", imported.uses, imported.prepared);
        (lowered, uses, admitted, cells, plan)
    })
    .join()
    .unwrap()
}

/// A save of an opaque body binds what the body's calls prove, as the
/// executable's lowering does, never the inventory of every impl that
/// fits (#2698): its reveal, which drops its uses, binds nothing,
/// whatever it reads for, so a reveal that reads as the native build's
/// plan's leaves the cells the lowering's alone. Saving `made`, which
/// boxes `Disc`, binds no member of `Square`'s or `Boxed`'s impl, and the
/// save lowers, uses and is admitted by a build without them either way.
/// The planner reads that inventory after the save as it does on a
/// thread of its own.
#[test]
fn a_saves_opaque_body_binds_what_its_calls_prove() {
    let (lowered, uses, admitted, cells, plan) = opaque_save(false);
    let (inventory_lowered, inventory_uses, inventory_admitted, inventory_cells, _) =
        opaque_save(true);
    let other = |path: &String| path == "shapes::Square::boxed" || path == "shapes::Boxed::paint";
    assert!(
        !cells.iter().any(other),
        "the save binds no other impl's member: {cells:?}"
    );
    assert_eq!(
        inventory_cells, cells,
        "a reveal that reads as the plan's binds nothing more"
    );
    assert_eq!(
        (lowered, uses, admitted),
        (inventory_lowered, inventory_uses, inventory_admitted),
        "the save lowers and uses the same"
    );
    assert!(admitted, "a build without the other impls admits the save");
    let fresh = std::thread::spawn(|| {
        let imported = planned(&engine_of(vec![shapes_facade()]), OPAQUE_SOURCE);
        format!("{:?}\n{:?}", imported.uses, imported.prepared)
    })
    .join()
    .unwrap();
    assert!(
        fresh.contains("shapes::Square::boxed"),
        "the plan prepares Square's member: {fresh}"
    );
    assert_eq!(plan, fresh, "the planner reads what it reads fresh");
}

/// The source of a program whose `Circle` crosses at `shapes::Shape`
/// with its own `size`, the member native code calls back, and that
/// boxes one `Circle` when `boxing`.
fn holding_source(boxing: bool) -> String {
    let made = if boxing {
        "let _: shapes::Boxed<Message> = shapes::Shape::boxed(Circle);"
    } else {
        ""
    };
    format!(
        r"
#[derive(Clone)] enum Message {{ Tick }}
#[derive(Clone)] struct Circle;
impl shapes::Shape<Message> for Circle {{ fn size(&self) -> u32 {{ 7 }} }}
pub fn main() {{
    let _: shapes::Boxed<Message> = shapes::Shape::boxed(shapes::disc());
    {made}
}}
"
    )
}

/// A held value's callbacks still cross after a save removes the
/// expression that made it (#2698): the program's `Circle`, which a
/// running build holds boxed, keeps its impl of `Shape` and its `size`,
/// which native code calls back, and the save is admitted by the build
/// that ran the program before it: what its calls prove is among what
/// that one's did.
#[test]
fn a_held_values_callbacks_cross_after_the_expression_that_made_it_is_removed() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let mut cache = crate::import::resident::Cache::new();
    let running = saved(&engine, &holding_source(true), Some(&mut cache));
    let carrier = holding(&running, |_| false);
    let save = saved(&engine, &holding_source(false), Some(&mut cache));
    let impls = |output: &Output| {
        output
            .imported
            .impls
            .iter()
            .map(|native| format!("{} {:?}", native.owner, native.script))
            .collect::<Vec<_>>()
    };
    let crossing = impls(&save);
    assert_eq!(crossing, impls(&running), "Circle's impl crosses as it did");
    assert!(
        crossing.iter().any(|native| native.contains("size")),
        "the impl holds the callback `size`: {crossing:?}"
    );
    if let super::Coverage::Uncovered(unbound) = save.cover(&carrier) {
        panic!(
            "the save is admitted: {}",
            unbound.describe(engine.host_registry())
        );
    }
}

/// What the native build's planner reads of the program `source`
/// against `engine`.
fn planned(engine: &Engine, source: &str) -> rawr_lower::ImportedOutput {
    let host = engine.host_registry().share();
    let mut allocation = host::TestImportAllocation::default();
    let revealed = rawr_lower::Revealed::sourcing(
        engine,
        rawr_lower::fixtures::program(engine, source),
        &host,
        &mut allocation,
        None,
        None,
    )
    .unwrap_or_else(|failure| panic!("the fixture reveals: {}", failure.into_error()));
    rawr_lower::imported(engine, &revealed, &mut allocation, None, &|_| false)
        .unwrap_or_else(|failure| panic!("the fixture plans: {}", failure.into_error()))
}

/// The native build's planner reads the whole inventory of a trait
/// instance a call fixes (#2698): boxing the program's `Circle` prepares
/// every impl of `Shape` that fits, `Square::boxed` among them, which the
/// executable never binds, and the planner reads the same whether or not
/// an executable kept its narrower cell on the thread first.
#[test]
fn the_planner_reads_the_inventory_an_executable_never_binds() {
    let source = CELL_SOURCE;
    let read = |engine: &Engine| {
        let imported = planned(engine, source);
        format!("{:?}\n{:?}", imported.uses, imported.prepared)
    };
    let fresh = std::thread::spawn(move || read(&engine_of(vec![shapes_facade()])))
        .join()
        .unwrap();
    let (after, executable) = std::thread::spawn(move || {
        let engine = engine_of(vec![shapes_facade()]);
        let mut cache = crate::import::resident::Cache::new();
        let executable = saved(&engine, source, Some(&mut cache))
            .imported
            .uses
            .iter()
            .map(|used| used.path.to_string())
            .collect::<Vec<_>>();
        (read(&engine), executable)
    })
    .join()
    .unwrap();
    assert!(
        fresh.contains("shapes::Square::boxed"),
        "the plan prepares Square's member: {fresh}"
    );
    assert!(
        !executable
            .iter()
            .any(|path| path == "shapes::Square::boxed"),
        "the executable never binds it: {executable:?}"
    );
    assert_eq!(after, fresh, "the planner reads what it read fresh");
}

/// A compile's models, built once and extended by its rounds, name the
/// type a reveal gives a function's opaque output of a crate trait
/// (#2698): `made() -> impl shapes::Shape<Message>` is a `Square`, so the
/// round after the reveal instances `show` at `Square` and its bound call
/// is Square's impl member, and the compile lowers what one that builds
/// its models again at each round and pass does.
#[test]
fn a_compiles_models_name_the_type_a_reveal_gives_an_opaque_output() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = r"
#[derive(Clone)] enum Message { Tick }
fn made() -> impl shapes::Shape<Message> { shapes::square() }
fn show<T: shapes::Shape<Message>>(shape: T) -> shapes::Boxed<Message> { shape.boxed() }
pub fn main() { let _ = show(made()); }
";
    let compile = || {
        let output = Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(source),
            &mut host::TestImportAllocation::default(),
            None,
        )
        .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
        let paths = output
            .imported
            .uses
            .iter()
            .map(|used| used.path.to_string())
            .collect::<Vec<_>>();
        let (_, ast) = output.candidate.with_top_level();
        (paths, format!("{ast:?}"))
    };
    let (paths, lowered) = compile();
    assert!(
        paths.iter().any(|path| path == "shapes::Square::boxed"),
        "show is instanced at the revealed Square: {paths:?}"
    );
    assert_eq!((paths, lowered), rawr_lower::fixtures::rebuilt(compile));
}

/// A program's generic body that calls a crate trait's method through its
/// bound, at an instance whose `Self` is a crate's own type with an impl
/// of the trait, calls that impl's member, as monomorphization does: the
/// use is `shapes::Square::boxed`, and never the trait's method over
/// `Self` at `Square`, which the runner holds only for a program's type.
#[test]
fn a_bound_call_at_a_crate_type_calls_its_impl_member() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = r"
#[derive(Clone)] enum Message { Tick }
fn show<T: shapes::Shape<Message>>(shape: T) -> shapes::Boxed<Message> { shape.boxed() }
pub fn main() { let _ = show(shapes::square()); }
";
    let mut allocation = host::TestImportAllocation::default();
    let output = Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(source),
        &mut allocation,
        None,
    )
    .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
    let paths = output
        .imported
        .uses
        .iter()
        .map(|used| used.path.to_string())
        .collect::<Vec<_>>();
    assert!(
        paths.iter().any(|path| path == "shapes::Square::boxed"),
        "the call is Square's impl member: {paths:?}"
    );
    assert!(
        !paths
            .iter()
            .any(|path| path == "shapes::Shape::__rawr_self::boxed"),
        "no use is the trait's method over Self: {paths:?}"
    );
}

/// An exact instance at a crate type still binds the trait's member over
/// `Self` where the type's own impl member leaves an impl parameter open,
/// one neither the type nor the member's signature names: `M` of `impl<M>
/// Shape<M> for Disc` in `size(&self) -> u32` is the trait's to give, as
/// `Message` of a widget's `impl<Message, ..> Widget<Message, ..>` is in
/// `labels(&self, ..)`. The native build's plan prepares it (#2698).
#[test]
fn an_impl_parameter_no_type_fixes_keeps_the_trait_member_over_self() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = r"
#[derive(Clone)] enum Message { Tick }
#[derive(Clone)] struct Circle;
impl shapes::Shape<Message> for Circle {}
pub fn main() { let _: shapes::Boxed<Message> = shapes::Shape::boxed(Circle); }
";
    let disc = Definition::authenticated([0x69; 32]);
    let uses = planned(&engine, source)
        .uses
        .iter()
        .map(|used| (used.path.to_string(), used.types.clone()))
        .collect::<Vec<_>>();
    assert!(
        uses.iter().any(|(path, types)| {
            path == "shapes::Shape::__rawr_self::size"
                && types
                    .iter()
                    .any(|ty| matches!(ty, Type::Nominal { definition, .. } if *definition == disc))
        }),
        "size over Self is bound at Disc: {uses:?}"
    );
    // A member whose input is an object, as `Widget::operate`'s `&mut dyn
    // Operation`, is bound at the object of its bound.
    assert!(
        uses.iter().any(|(path, types)| {
            path == "shapes::Shape::__rawr_self::visit"
                && types
                    .iter()
                    .any(|ty| matches!(ty, Type::Nominal { definition, .. } if *definition == disc))
                && types.iter().any(|ty| matches!(ty, Type::Object(_)))
        }),
        "visit over Self is bound at Disc and the object: {uses:?}"
    );
}

/// A bound call whose method takes an `impl Trait` argument, through a
/// `&mut` of the parameter, as iced's `draw_background` calls
/// `renderer.fill_quad(quad, background)`, calls the impl's member at the
/// crate type too: the impl's parameters are the receiver type's, as
/// `fallback::Renderer<A, B>`'s are, and the argument fills the `impl`.
#[test]
fn a_bound_call_through_a_borrow_at_a_generic_crate_type_calls_its_impl_member() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = r"
#[derive(Clone)] enum Message { Tick }
fn paint<T: shapes::Shape<Message>>(shape: &mut T) { shape.paint(3u32); }
pub fn main() {
    let mut boxed: shapes::Boxed<Message> = shapes::Shape::boxed(shapes::square());
    paint(&mut boxed);
}
";
    let mut allocation = host::TestImportAllocation::default();
    let output = Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(source),
        &mut allocation,
        None,
    )
    .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
    let paths = output
        .imported
        .uses
        .iter()
        .map(|used| used.path.to_string())
        .collect::<Vec<_>>();
    assert!(
        paths.iter().any(|path| path == "shapes::Boxed::paint"),
        "the call is Boxed's impl member: {paths:?}"
    );
    assert!(
        !paths.iter().any(|path| path.contains("__rawr_self")),
        "no use is a trait's method over Self: {paths:?}"
    );
}

/// A program's generic body that names its parameter's associated type,
/// at an instance whose parameter is a crate's type, reads the crate
/// impl's type, as monomorphization does: `T::Size` at `Square` is the
/// `u32` its impl of `Shape` gives, as iced's `Renderer::Paragraph` at
/// its fallback renderer is that impl's.
#[test]
fn a_projection_at_a_crate_type_is_its_impls_associated_type() {
    let mut engine = Engine::new();
    engine.register_host_facade(shapes_facade()).unwrap();
    let source = r"
#[derive(Clone)] enum Message { Tick }
fn size<T: shapes::Shape<Message>>(shape: T) -> u32 {
    let sizes: Vec<T::Size> = vec![7];
    let _ = shape;
    sizes[0]
}
pub fn main() { let _ = size(shapes::square()); }
";
    let mut allocation = host::TestImportAllocation::default();
    if let Err(error) = Output::transform_plain(
        crate::Compiler::new(&engine),
        &snapshot(source),
        &mut allocation,
        None,
    ) {
        panic!("the fixture compiles: {error:?}");
    }
}

/// A save that edits one module parses only that module: a module parsed
/// with the macros its parent defines before its `mod` item is kept by
/// their texts with its own, and the save keeps both (D1152.2).
#[test]
fn a_module_that_inherits_macros_is_parsed_once() {
    let engine = compiler();
    let root = std::path::Path::new("/inherits");
    let snapshot = |label: &str| {
        crate::snapshot::Snapshot::new(
            root.join("src/main.rs"),
            vec![
                (
                    root.join("Cargo.toml"),
                    "[package]\nname = \"inherits\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                        .into(),
                ),
                (
                    root.join("src/main.rs"),
                    format!(
                        "// rawr\nmacro_rules! seven {{ () => {{ 7 }} }}\n\
                         mod child;\n\
                         pub fn main() {{ let _ = \"{label}\"; let _ = child::value(); }}\n"
                    )
                    .into(),
                ),
                (
                    root.join("src/child.rs"),
                    "// rawr\npub fn value() -> i64 { seven!() }\n".into(),
                ),
            ],
        )
        .unwrap()
    };
    let mut cache = crate::import::resident::Cache::new();
    let mut compile = |label: &str| {
        let mut allocation = host::TestImportAllocation::default();
        Output::transform_plain(
            crate::Compiler::new(&engine),
            &snapshot(label),
            &mut allocation,
            Some(&mut cache),
        )
        .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
        cache.parsed()
    };
    let started = compile("Foo");
    assert_eq!(started, 2, "the start parses both modules");
    assert_eq!(compile("Bar") - started, 1, "the save parses only main");
}

/// A use the carrier doesn't cover that no loaded source holds, as one in
/// a crate item's source a save appended, is reported by what it uses,
/// with no position, never as "diagnostic source identity is empty"
/// (#2698).
#[test]
fn an_unbound_use_in_an_appended_source_is_reported_by_name() {
    let unbound = super::Unbound {
        at: None,
        miss: None,
        what: Some("`parts::shapes::applied`".to_owned()),
        types: Box::default(),
        resident: None,
    };
    let report = unbound
        .refused()
        .report()
        .expect("the report needs no position");
    assert!(
        report
            .message()
            .contains("is not compiled into the running build"),
        "{}",
        report.message()
    );
    assert!(
        report
            .notes()
            .any(|note| note.contains("`parts::shapes::applied`")),
        "{:?}",
        report.notes().collect::<Vec<_>>()
    );
}

/// A save's miss that is a path nothing resolves, as iced_core's `pub use
/// background::Background;` in a crate module the save opens, is refused
/// with that error as rustc gives it (E0432), never as a use the running
/// build wasn't compiled with (D1157.4).
#[test]
fn an_unresolved_path_a_save_misses_is_refused_as_itself() {
    use rawr_runtime::diagnostic;
    let unresolved = || {
        crate::Error::import_diagnostic(
            diagnostic::Report::error(
                diagnostic::code::RESOLVE_UNRESOLVED_IMPORT,
                "unresolved import `background::Background`",
            )
            .finish(),
        )
    };
    let source = diagnostic::Source::new(
        "core/src/lib.rs",
        "mod background;\npub use background::Background;\n",
    )
    .expect("the source is valid");
    let at = rawr_runtime::Span::new(
        rawr_runtime::Position::new(2, 21),
        rawr_runtime::Position::new(2, 31),
    );
    let refused = super::Unbound {
        at: Some((source, at)),
        miss: Some(unresolved()),
        what: None,
        types: Box::default(),
        resident: None,
    }
    .refused()
    .report()
    .expect("the miss is its own report");
    assert_eq!(refused.code(), diagnostic::code::RESOLVE_UNRESOLVED_IMPORT);
    assert!(
        !refused
            .message()
            .contains("not compiled into the running build"),
        "{}",
        refused.message()
    );
}
