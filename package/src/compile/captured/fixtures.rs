//! The facades and engines the compile pipeline's tests compile against,
//! for the tests here and those of the crates above (D1176.5).

use rawr_identity::{Definition, Selector};
use rawr_runtime::{capability, host, Engine, Shared};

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

pub fn preview_runtime() -> host::runtime::Registry {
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

pub fn compiler() -> Engine {
    let facade = iced_facade();
    let mut engine = Engine::new();
    engine.register_host_facade(facade).unwrap();
    engine.register_host_facade(native_facade()).unwrap();
    engine
}

/// The `native` crate's facade: its imported `fn echo<T>(value: T) -> T`
/// and its module `panel`.
pub fn native_facade() -> host::facade::Definition {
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

/// Register on `engine` the `structure` crate's facade: its tuple struct
/// `Cell(i64)` and its struct `Meter { count: i64 }`, which the program
/// can't construct, with no structural adapter. `Cell`'s constructor's
/// selector.
pub fn structure(engine: &mut Engine) -> rawr_identity::Selector {
    let constructor =
        rawr_identity::Selector::StructConstructor(rawr_identity::Form::Tuple { arity: 1 });
    let field = serde_json::from_str(r#"{"StructField":{"index":0,"name":"0"}}"#).unwrap();
    let count = serde_json::from_str(r#"{"StructField":{"index":0,"name":"count"}}"#).unwrap();
    let mut builder =
        host::facade::Builder::new("structure", host::facade::Abi::new(1).unwrap()).unwrap();
    builder
        .imported_type(
            "Cell",
            host::type_def::import::Identity::new([61; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Struct {
                form: host::type_def::Form::Tuple,
                constructor: Some(constructor.clone()),
                fields: Box::from([host::type_def::Field::new(
                    "0".into(),
                    host::type_ref::Type::builtin(host::type_ref::Builtin::I64),
                    field,
                )]),
                constructible: true,
                unsupported: None,
                layout: None,
                places: Default::default(),
            }),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    builder
        .imported_type(
            "Meter",
            host::type_def::import::Identity::new([65; 32]),
            &[],
            Box::default(),
            Box::default(),
            Shared::new(host::type_def::Shape::Struct {
                form: host::type_def::Form::Record,
                constructor: None,
                fields: Box::from([host::type_def::Field::new(
                    "count".into(),
                    host::type_ref::Type::builtin(host::type_ref::Builtin::I64),
                    count,
                )]),
                constructible: false,
                unsupported: None,
                layout: None,
                places: Default::default(),
            }),
            &mut host::TestImportAllocation::default(),
        )
        .unwrap();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    constructor
}
