use super::{Error, Output};
use crate::{capability, host, package, Engine};
use rawr_import::classify::representability::convert::{Builtin, Type};
use rawr_import::surface::identity::{Definition, Selector};

#[derive(Clone)]
struct ResultValue;
#[derive(Clone)]
struct Element;
#[derive(Clone)]
struct Task;
#[derive(Clone)]
struct Theme;

fn iced_facade() -> host::facade::Definition {
    let mut builder =
        host::facade::Builder::new("iced", host::facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<ResultValue>("Result", &[], &[]).unwrap();
    builder.type_::<Task>("Task", &["Message"], &[]).unwrap();
    builder.type_::<Theme>("Theme", &[], &[]).unwrap();
    builder
        .type_::<Element>("Element", &["Message"], &[])
        .unwrap();
    let mut run = host::signature::Builder::new();
    run.type_parameter("State", &[]).unwrap();
    run.type_parameter(
        "Message",
        &[
            capability::Kind::Clone,
            capability::Kind::Send,
            capability::Kind::Static,
        ],
    )
    .unwrap();
    run.type_parameter("Update", &[]).unwrap();
    run.type_parameter("View", &[]).unwrap();
    run.parameter(host::type_ref::Type::parameter("Update").unwrap());
    run.parameter(host::type_ref::Type::parameter("View").unwrap());
    run.output(host::type_ref::Type::registered("Result").unwrap());
    builder
        .item(host::item::Definition::intrinsic_function("run", run.finish()).unwrap())
        .unwrap();
    builder.finish().unwrap()
}

pub(crate) fn preview_runtime() -> host::runtime::Registry {
    let mut builder = host::runtime::Builder::new(iced_facade());
    builder
        .bind_type_attestation("iced::Element", |value, expected| {
            expected
                .attest(value.is::<Element>() && expected.argument_name(0).as_deref() == Some("()"))
        })
        .unwrap();
    let mut runtime = host::runtime::Registry::new();
    runtime.install(builder.finish()).unwrap();
    runtime
}

pub(crate) fn compiler() -> Engine {
    let facade = iced_facade();
    let mut engine = Engine::new();
    engine.register_host_facade(facade).unwrap();
    engine.register_host_facade(native_facade()).unwrap();
    engine
}

/// The `native` crate's facade: its imported `fn echo<T>(value: T) -> T`
/// and its module `panel`.
pub(crate) fn native_facade() -> host::facade::Definition {
    let mut native =
        host::facade::Builder::new("native", host::facade::Abi::new(1).unwrap()).unwrap();
    let mut echo = host::signature::Builder::new();
    echo.type_parameter("T", &[]).unwrap();
    echo.parameter(host::type_ref::Type::parameter("T").unwrap());
    echo.output(host::type_ref::Type::parameter("T").unwrap());
    native
        .item(
            host::item::Definition::function("echo", echo.finish())
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([41; 32]),
                }),
        )
        .unwrap();
    native.module("panel").unwrap();
    native.finish().unwrap()
}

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

pub(crate) fn snapshot(source: &str) -> package::snapshot::Snapshot {
    let path = std::path::PathBuf::from("/resident-fixture/main.rs");
    package::snapshot::Snapshot::new(path.clone(), vec![(path, source.into())]).unwrap()
}

pub(crate) fn native_snapshot(source: &str) -> package::snapshot::Snapshot {
    let root = std::path::Path::new("/resident-fixture");
    let entry = root.join("src/main.rs");
    package::snapshot::Snapshot::new(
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
    let mut cache = package::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut package::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        Output::transform_plain(
            &engine,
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

/// A save that edits one function's body, its length too, walks none of
/// the program's declarations again: what each source reads of the
/// program is read from the walks the compile before made (D1152.2).
#[test]
fn a_body_edit_walks_no_declaration_again() {
    let engine = compiler();
    let mut cache = package::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut package::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        Output::transform_plain(
            &engine,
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
    let output = Output::transform_plain(&engine, &snapshot, &mut allocation, None).unwrap();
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
        &engine,
        &snapshot(&source("Foo")),
        &mut host::TestImportAllocation::default(),
        None,
    )
    .unwrap();
    let edited = source("Bar");
    let next = Output::transform_plain(
        &engine,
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
        &engine,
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
        &engine,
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
        unbound.describe(&engine.host_registry),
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
/// Square`, a native instance of it at each `M` a call fixes.
fn shapes_facade() -> host::facade::Definition {
    let identity = [0x61; 32];
    let own = rawr_import::classify::representability::signature::argument_impl_name(0);
    let mut builder =
        host::facade::Builder::new("shapes", host::facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<Square>("Square", &[], &[]).unwrap();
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
            None,
            Box::default(),
            Box::default(),
        )
        .unwrap()
        .impl_header(host::facade::ImplHeader {
            parameters: Box::from(["M".into()]),
            trait_identity: identity,
            arguments: Box::from([host::type_ref::Type::parameter("M").unwrap()]),
            self_type: host::type_ref::Type::registered("Square").unwrap(),
            bounds: Box::default(),
            projections: Box::default(),
            associated: Box::default(),
            defaulted: Box::default(),
        })
        .unwrap();
    let boxed = |own: Option<&str>| {
        let mut signature = host::signature::Builder::new();
        signature.type_parameter("M", &[]).unwrap();
        if let Some(own) = own {
            signature.type_parameter(own, &[]).unwrap();
            signature.parameter(host::type_ref::Type::parameter(own).unwrap());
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
                crate::receiver::Mode::Owned,
                boxed(None),
            )
            .unwrap()
            .imported(Selector::Function {
                item: Definition::authenticated([0x63; 32]),
            })
            .implementing(Some(identity)),
        )
        .unwrap();
    let mut allocation = host::TestImportAllocation::default();
    builder
        .finish_imported(Box::default(), &mut allocation)
        .unwrap()
        .0
}

/// A save that edits a body binds no crate trait instance again: the
/// instance a call of a trait's method over `Self` fixes, `Shape<Message>`
/// here, is read from the cell the start made, and lowering after reveal
/// reads it too (D1152.1).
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
    let mut cache = package::import::resident::Cache::new();
    let compile = |label: &str, cache: &mut package::import::resident::Cache| {
        let mut allocation = host::TestImportAllocation::default();
        let output = Output::transform_plain(
            &engine,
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
        started
            .iter()
            .any(|(path, _)| path == "shapes::Square::boxed"),
        "the instance binds Square's member: {started:?}"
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

/// A save that edits one module parses only that module: a module parsed
/// with the macros its parent defines before its `mod` item is kept by
/// their texts with its own, and the save keeps both (D1152.2).
#[test]
fn a_module_that_inherits_macros_is_parsed_once() {
    let engine = compiler();
    let root = std::path::Path::new("/inherits");
    let snapshot = |label: &str| {
        package::snapshot::Snapshot::new(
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
    let mut cache = package::import::resident::Cache::new();
    let mut compile = |label: &str| {
        let mut allocation = host::TestImportAllocation::default();
        Output::transform_plain(&engine, &snapshot(label), &mut allocation, Some(&mut cache))
            .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
        cache.parsed()
    };
    let started = compile("Foo");
    assert_eq!(started, 2, "the start parses both modules");
    assert_eq!(compile("Bar") - started, 1, "the save parses only main");
}
