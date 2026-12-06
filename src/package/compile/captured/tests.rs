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
            package::Compiler::new(&engine),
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
            package::Compiler::new(&engine),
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
        package::Compiler::new(&engine),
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
        package::Compiler::new(&engine),
        &snapshot(&source("Foo")),
        &mut host::TestImportAllocation::default(),
        None,
    )
    .unwrap();
    let edited = source("Bar");
    let next = Output::transform_plain(
        package::Compiler::new(&engine),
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
        package::Compiler::new(&engine),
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
        package::Compiler::new(&engine),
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
/// imported `Disc` has `impl<M> Shape<M> for Disc`, whose `size(&self) ->
/// u32` names no `M`, so only a call through the trait fixes it, and whose
/// `visit(&self, visitor: &mut dyn Visit)` takes an object.
fn shapes_facade() -> host::facade::Definition {
    use rawr_import::classify::representability::signature::{
        argument_impl_name, object_input_name,
    };
    let identity = [0x61; 32];
    let own = argument_impl_name(0);
    let mut builder =
        host::facade::Builder::new("shapes", host::facade::Abi::new(1).unwrap()).unwrap();
    let mut allocation = host::TestImportAllocation::default();
    builder.type_::<Square>("Square", &[], &[]).unwrap();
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
            None,
            Box::from(["Size".into()]),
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
            associated: Box::from([(
                "Size".into(),
                host::type_ref::Type::builtin(host::type_ref::Builtin::primitive("u32").unwrap()),
            )]),
            defaulted: Box::default(),
        })
        .unwrap()
        .impl_header(host::facade::ImplHeader {
            parameters: Box::from(["M".into()]),
            trait_identity: identity,
            arguments: Box::from([host::type_ref::Type::parameter("M").unwrap()]),
            self_type: host::type_ref::Type::applied(
                "Boxed",
                [host::type_ref::Type::parameter("M").unwrap()],
            )
            .unwrap(),
            bounds: Box::default(),
            projections: Box::default(),
            associated: Box::default(),
            defaulted: Box::default(),
        })
        .unwrap()
        .impl_header(host::facade::ImplHeader {
            parameters: Box::from(["M".into()]),
            trait_identity: identity,
            arguments: Box::from([host::type_ref::Type::parameter("M").unwrap()]),
            self_type: host::type_ref::Type::registered("Disc").unwrap(),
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
                crate::receiver::Mode::Mutable,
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
            host::item::Definition::method("Disc::size", crate::receiver::Mode::Shared, size(None))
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
                host::signature::Relation::new(&*object, Box::default(), Box::default())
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
                crate::receiver::Mode::Shared,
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
    builder
        .item(
            host::item::Definition::function("square", square.finish())
                .unwrap()
                .imported(Selector::Function {
                    item: Definition::authenticated([0x64; 32]),
                }),
        )
        .unwrap();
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
            package::Compiler::new(&engine),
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
        package::Compiler::new(&engine),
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
/// `labels(&self, ..)`.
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
    let mut allocation = host::TestImportAllocation::default();
    let output = Output::transform_plain(
        package::Compiler::new(&engine),
        &snapshot(source),
        &mut allocation,
        None,
    )
    .unwrap_or_else(|error| panic!("the fixture compiles: {error:?}"));
    let disc = Definition::authenticated([0x69; 32]);
    let uses = output
        .imported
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
        package::Compiler::new(&engine),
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
        package::Compiler::new(&engine),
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
        Output::transform_plain(
            package::Compiler::new(&engine),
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
