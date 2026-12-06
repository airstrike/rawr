//! Same-pass executable lowering and imported-use parity checks.

use super::fixtures::program;
use rawr_import_vocabulary::classify::representability::convert;
use rawr_import_vocabulary::surface::identity;
use rawr_runtime::host::facade;
use rawr_runtime::{host, Engine};

#[test]
fn a_missing_structural_row_names_its_operation() {
    use host::structural::Kind;
    let field: rawr_identity::Selector =
        serde_json::from_str(r#"{"StructField":{"index":0,"name":"children"}}"#).unwrap();
    let variant: rawr_identity::Selector =
        serde_json::from_str(r#"{"EnumVariant":{"index":0,"name":"Leaf","form":"Unit"}}"#).unwrap();
    for (kind, selector, said) in [
        (Kind::LendMut, &field, "lending this field mutably (`&mut`)"),
        (
            Kind::Borrow { field: 0 },
            &field,
            "borrowing this field (`&`)",
        ),
        (Kind::Store, &field, "assigning to this field"),
        (Kind::Match, &variant, "matching on this variant"),
        (Kind::Constructor, &field, "constructing it"),
    ] {
        assert_eq!(super::structural_use(kind, selector), said);
    }
}

#[test]
fn collector_capacity_failures_remain_surface_allocation_errors() {
    let engine = Engine::new();
    let program = program(&engine, "");
    for kind in 0..3 {
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = super::Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let mut allocation = host::TestImportAllocation::default();
        let mut failure = None;
        let mut uses = Vec::new();
        let mut dependencies = std::collections::BTreeSet::new();
        let mut reads = Vec::new();
        let mut parser = super::Parser::new_with_offset(
            &engine,
            "",
            models,
            0,
            0,
            Some(super::ImportedContext {
                native: None,
                allocation: &mut allocation,
                failure: &mut failure,
                source: program.source().entry(),
                uses: &mut uses,
                dependencies: &mut dependencies,
                reads: &mut reads,
            }),
        );
        let result = match kind {
            0 => parser
                .imported_entries::<super::ImportedMapperUse>(usize::MAX)
                .map(|_| ()),
            1 => parser
                .imported_entries::<super::ImportedFunctionUse>(usize::MAX)
                .map(|_| ()),
            _ => parser
                .imported_entries::<convert::Type>(usize::MAX)
                .map(|_| ()),
        };
        drop(parser);
        assert!(matches!(
            super::imported_result(result, &mut failure, program.source().entry()),
            Err(rawr_resolve::ImportedFailure::Surface(
                rawr_import_vocabulary::Error::Allocation
            ))
        ));
    }
}

fn with_import_context<T>(
    allocation: &mut impl host::ImportAllocation,
    action: impl FnOnce(&mut super::ImportedContext<'_>) -> T,
) -> (T, Option<rawr_import_vocabulary::Error>) {
    let mut failure = None;
    let mut uses = Vec::new();
    let mut dependencies = std::collections::BTreeSet::new();
    let mut reads = Vec::new();
    let output = action(&mut super::ImportedContext {
        native: None,
        allocation,
        failure: &mut failure,
        source: rawr_runtime::program::source::Id::from_index(0),
        uses: &mut uses,
        dependencies: &mut dependencies,
        reads: &mut reads,
    });
    (output, failure)
}

#[test]
fn native_evidence_buffers_require_budget_before_reserving_selected_entries() {
    fn check<T>() {
        let bytes = std::mem::size_of::<T>();
        let mut empty = host::TestImportAllocation::new(0, 0);
        let (entries, failure) = with_import_context(&mut empty, |context| context.entries::<T>(0));
        assert_eq!(entries.unwrap().capacity(), 0);
        assert!(failure.is_none());
        assert_eq!(empty.usage(), (0, 0));

        for mut short in [
            host::TestImportAllocation::new(0, bytes),
            host::TestImportAllocation::new(1, bytes - 1),
        ] {
            let (entries, failure) =
                with_import_context(&mut short, |context| context.entries::<T>(1));
            assert!(
                entries.is_err(),
                "unaccepted evidence must not reserve a buffer"
            );
            assert!(matches!(
                failure,
                Some(rawr_import_vocabulary::Error::Allocation)
            ));
            assert_eq!(short.usage(), (0, 0));
        }
        let mut exact = host::TestImportAllocation::new(1, bytes);
        let (entries, failure) = with_import_context(&mut exact, |context| context.entries::<T>(1));
        assert!(entries.is_ok());
        assert!(failure.is_none());
        assert_eq!(exact.usage(), (1, bytes));
    }
    check::<super::ImportedMapperUse>();
    check::<super::ImportedFunctionUse>();
    check::<convert::Type>();
}

/// The models of an empty program, which no script type of these tests
/// names.
fn empty_models() -> super::Models {
    let engine = Engine::new();
    let program = program(&engine, "");
    let runtime = rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
    super::Models::new(
        &program,
        &Default::default(),
        runtime,
        engine.host_registry().share(),
        &engine,
    )
}

#[test]
fn profile_message_evidence_charges_its_box_before_payload_conversion() {
    let mut inference = super::Inference::default();
    let payload = inference.fresh();
    let super::Ty::Infer(id) = payload else {
        unreachable!()
    };
    inference.bind(id, super::Ty::Int(super::Int::I64));
    let message = super::Ty::ProfileMessage {
        payload: Box::new(payload),
        script: Box::new(super::Ty::Unknown),
        seal: [41; 16],
    };
    let bytes = std::mem::size_of::<convert::Type>();
    let mut exact = host::TestImportAllocation::new(2, 2 * bytes);
    let (converted, failure) = with_import_context(&mut exact, |context| {
        let mut types = context.entries(1)?;
        types.push(super::imported_surface_type(
            &inference,
            &empty_models(),
            &message,
            rawr_runtime::Span::NONE,
            context,
        )?);
        Ok::<_, super::Error>(types.into_boxed_slice())
    });
    assert!(failure.is_none());
    assert!(
        matches!(converted.unwrap().as_ref(), [convert::Type::ProfileMessage { mapper, payload }]
        if *mapper == [41; 16] && **payload == convert::Type::Builtin(convert::Builtin::I64))
    );
    assert_eq!(exact.usage(), (2, 2 * bytes));

    let mut short = host::TestImportAllocation::new(2, 2 * bytes - 1);
    let (converted, failure) = with_import_context(&mut short, |context| {
        let mut types = context.entries(1)?;
        types.push(super::imported_surface_type(
            &inference,
            &empty_models(),
            &message,
            rawr_runtime::Span::NONE,
            context,
        )?);
        Ok::<_, super::Error>(types)
    });
    assert!(converted.is_err());
    assert!(matches!(
        failure,
        Some(rawr_import_vocabulary::Error::Allocation)
    ));
    assert_eq!(short.usage(), (1, bytes));

    // A deliberately invalid nested type reveals evaluation order: no budget
    // for its enclosing box must refuse before conversion even inspects it.
    let invalid = super::Ty::ProfileMessage {
        payload: Box::new(super::Ty::Unknown),
        script: Box::new(super::Ty::Unknown),
        seal: [41; 16],
    };
    let mut refused = host::TestImportAllocation::new(0, 0);
    let (converted, failure) = with_import_context(&mut refused, |context| {
        super::imported_surface_type(
            &inference,
            &empty_models(),
            &invalid,
            rawr_runtime::Span::NONE,
            context,
        )
    });
    assert!(matches!(
        converted,
        Err(super::Error::LoweringUnavailable { .. })
    ));
    assert!(matches!(
        failure,
        Some(rawr_import_vocabulary::Error::Allocation)
    ));
    assert_eq!(refused.usage(), (0, 0));
    let mut allowed = host::TestImportAllocation::new(1, bytes);
    let (converted, failure) = with_import_context(&mut allowed, |context| {
        super::imported_surface_type(
            &inference,
            &empty_models(),
            &invalid,
            rawr_runtime::Span::NONE,
            context,
        )
    });
    assert!(matches!(
        converted,
        Err(super::Error::InvalidHostOperation { .. })
    ));
    assert!(failure.is_none());
}

/// A type a crate's generic item can't take yet is named as the program
/// wrote it, and an unknown one is rustc's E0282, never a placeholder for
/// rawr's own data (#523, D664).
#[test]
fn unsupported_type_arguments_name_the_program_type() {
    let inference = super::Inference::default();
    let cases = [
        (
            super::Ty::Int(super::Int::I128),
            "i128",
            "`i128` is not supported in Rawr yet as a crate's type argument",
        ),
        (
            super::Ty::Unknown,
            "_",
            "type annotations needed: a crate's type argument is unknown (E0282)",
        ),
    ];
    for (ty, item, reason) in cases {
        let mut allocation = host::TestImportAllocation::new(4, 4096);
        let (converted, failure) = with_import_context(&mut allocation, |context| {
            super::imported_surface_type(
                &inference,
                &empty_models(),
                &ty,
                rawr_runtime::Span::NONE,
                context,
            )
        });
        assert!(failure.is_none());
        match converted {
            Err(super::Error::InvalidHostOperation {
                item: actual_item,
                reason: actual_reason,
                ..
            }) => {
                assert_eq!(actual_item, item);
                assert_eq!(actual_reason, reason);
                assert!(!actual_reason.contains('<'), "{actual_reason}");
            }
            other => panic!("{ty:?} converted as {other:?}"),
        }
    }
}

/// A script future a crate's `T` holds, as iced's `window::run(id, f)` gives
/// back what a script `f` returns, crosses as rawr's holder for it, which a
/// later `Future` bound polls as the script future (#551).
#[test]
fn a_script_future_crosses_as_a_crate_type_argument_as_its_holder() {
    let engine = rawr_runtime::future::facade::engine();
    let definition = engine
        .host_registry()
        .type_(rawr_runtime::future::facade::FUTURE)
        .expect("the core future facade declares its future")
        .clone();
    let ty = super::Ty::Host {
        proof: super::HostTyProof::new(definition, None, None),
        arguments: Box::new([super::Ty::Unit]),
    };
    let holder = convert::Type::Nominal {
        definition: identity::value(),
        arguments: Box::default(),
    };
    let inference = super::Inference::default();
    let models = empty_models();
    let mut allocation = host::TestImportAllocation::new(4, 4096);
    let (converted, failure) = with_import_context(&mut allocation, |context| {
        super::imported_surface_type(&inference, &models, &ty, rawr_runtime::Span::NONE, context)
    });
    assert!(failure.is_none());
    assert_eq!(converted.ok(), Some(holder.clone()));
    assert_eq!(
        super::instance_surface_type(&inference, &models, &ty),
        Some(holder)
    );
}

/// A trait the program names becomes a module of the imported crate's
/// facade, unless a re-export already names that path: iced's
/// `widget::Component` stays the facade trait it re-exports.
#[test]
fn an_imported_trait_module_leaves_a_re_export_its_path() {
    let mut allocation = host::TestImportAllocation::default();
    let mut builder =
        facade::Builder::new_imported("ui", facade::Abi::new(1).unwrap(), &mut allocation).unwrap();
    builder
        .alias("widget::Component", "widget::component::Component")
        .unwrap();
    let Err(error) = builder.imported_module("widget::Component", &mut allocation) else {
        panic!("a re-export's path is taken");
    };
    assert!(error.to_string().contains("re-export"), "{error}");
    builder
        .imported_module("widget::Other", &mut allocation)
        .unwrap();
}
