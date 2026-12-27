use crate::api;
use rawr_import_vocabulary::api::{identity, ledger, model};

const ICED_SOURCE: &str = "git+https://github.com/iced-rs/iced?rev=be88873d38544455e26c7a104eb757da2cbbac6b#be88873d38544455e26c7a104eb757da2cbbac6b";
/// Return a deterministic extracted graph for cross-crate proof tests.
pub fn graph() -> api::Graph {
    graph_with_support(false)
}

/// `graph` built again from its parts, with `definitions`, `exports` and
/// `implementations`, each sorted, for its own.
#[cfg(test)]
pub(crate) fn rebuilt(
    graph: &api::Graph,
    definitions: Vec<model::Definition>,
    exports: Vec<ledger::Path>,
    implementations: Vec<model::Implementation>,
) -> api::Graph {
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        implementations,
        graph.scalar_predicate_proofs().cloned().collect(),
        graph.support().cloned().collect(),
        &mut allocation,
    )
    .expect("the fixture's parts seal again")
}

/// `graph` built again with only the exports `keep` keeps: the API an
/// earlier demand round had, before a later one named more paths.
#[cfg(test)]
pub(crate) fn with_exports(graph: &api::Graph, keep: impl Fn(usize) -> bool) -> api::Graph {
    let exports = graph
        .exports()
        .enumerate()
        .filter(|(index, _)| keep(*index))
        .map(|(_, path)| path.clone())
        .collect();
    rebuilt(
        graph,
        graph.definitions().cloned().collect(),
        exports,
        graph.implementations().cloned().collect(),
    )
}

/// A crate type's traits, as [`implemented_traits`] gives them: the
/// identities of the type, of its crate's trait and of core's `Deref`.
#[cfg(test)]
pub(crate) struct Implemented {
    pub(crate) graph: api::Graph,
    pub(crate) shape: identity::Definition,
    pub(crate) deref: identity::Definition,
}

/// Return a unit struct `S0` its crate implements the trait `Shape` and
/// core's `Deref` for, exported, whose own crate's impls were read whole
/// (D1190).
#[cfg(test)]
pub(crate) fn implemented_traits() -> Implemented {
    let (graph, shape, _) = projected_implementations(1);
    let target = definition("s0", identity::Namespace::Type);
    let deref = sysroot_definition("deref", identity::Namespace::Type, "core");
    let mut definitions = graph
        .definitions()
        .map(|definition| {
            if definition.id() == &target {
                definition.clone().with_implementations_read()
            } else {
                definition.clone()
            }
        })
        .collect::<Vec<_>>();
    definitions.push(model::Definition::new(
        deref.clone(),
        path(&["core", "ops", "Deref"]),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Trait {
            unsafe_trait: false,
            auto_trait: false,
            supertraits: Box::default(),
            associated: Box::default(),
            provided: Box::default(),
            generics: generics(),
            visible_path: Box::default(),
            elaborated: Box::default(),
        },
        span(102, 103),
        model::Origin::Source,
    ));
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let mut implementations = graph.implementations().cloned().collect::<Vec<_>>();
    implementations.push(model::Implementation::new(
        "fixture-S0-deref".into(),
        definition("s0-deref", identity::Namespace::Type),
        Box::from([target.clone(), deref.clone()]),
        model::Trait::Trait {
            id: deref.clone(),
            arguments: Box::default(),
        },
        model::Type::Definition {
            id: target.clone(),
            arguments: Box::default(),
        },
        model::Safety::Safe,
        model::Polarity::Positive,
        false,
        false,
        generics(),
        Box::default(),
        span(104, 105),
        model::Origin::Source,
    ));
    implementations.sort_by(|left, right| left.id().cmp(right.id()));
    let exports = vec![ledger::Path::Imported(ledger::Export::new(
        identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("S0")]),
            identity::Namespace::Type,
        ),
        target.clone(),
        Box::default(),
        Box::default(),
        span(100, 101),
    ))];
    Implemented {
        graph: rebuilt(&graph, definitions, exports, implementations),
        shape,
        deref,
    }
}

/// Return the trait `Shape` its crate implements for the unit structs `S0`
/// and `S1`, read with the types its crate implements it for, with the
/// identities of `Shape`, `S0` and `S1` (D1190).
#[cfg(test)]
pub(crate) fn trait_implementors() -> (api::Graph, identity::Definition, [identity::Definition; 2])
{
    let (graph, shape, _) = projected_implementations(2);
    let types = [
        definition("s0", identity::Namespace::Type),
        definition("s1", identity::Namespace::Type),
    ];
    let definitions = graph
        .definitions()
        .map(|definition| {
            if definition.id() == &shape {
                definition
                    .clone()
                    .with_implementors(Some(model::Implementors::new(types.to_vec(), false)))
            } else {
                definition.clone()
            }
        })
        .collect();
    let graph = rebuilt(
        &graph,
        definitions,
        graph.exports().cloned().collect(),
        graph.implementations().cloned().collect(),
    );
    (graph, shape, types)
}

/// A generic struct `Surface<S>` of the crate `parts`, whose own crate's
/// impls were read whole, and the trait `Painter` of the crate `natives`,
/// read with the types its crate implements it for, which writes `impl<T>
/// Painter for Surface<T>`. Each crate has its own unit. Returns the graph
/// with the identities of `Surface` and `Painter` (D1210.1).
#[cfg(test)]
pub(crate) fn painted_surface() -> (api::Graph, identity::Definition, identity::Definition) {
    let surface = unit_definition(
        "parts",
        "0000000000000003",
        "surface",
        identity::Namespace::Type,
    );
    let painter = unit_definition(
        "natives",
        "0000000000000004",
        "painter",
        identity::Namespace::Type,
    );
    let implementation = unit_definition(
        "natives",
        "0000000000000004",
        "painter-surface",
        identity::Namespace::Type,
    );
    let mut definitions = vec![
        model::Definition::new(
            surface.clone(),
            path(&["parts", "surface", "Surface"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(model::FieldForm::Unit, Box::default(), true, false),
                generics: type_generics(&surface, 0),
            },
            span(0, 1),
            model::Origin::Source,
        )
        .with_implementations_read(),
        model::Definition::new(
            painter.clone(),
            path(&["natives", "painter", "Painter"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Trait {
                unsafe_trait: false,
                auto_trait: false,
                supertraits: Box::default(),
                associated: Box::default(),
                provided: Box::default(),
                generics: generics(),
                visible_path: Box::default(),
                elaborated: Box::default(),
            },
            span(2, 3),
            model::Origin::Source,
        )
        .with_implementors(Some(model::Implementors::new(vec![surface.clone()], false))),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let implementations = vec![model::Implementation::new(
        "natives-painter-surface".into(),
        implementation.clone(),
        Box::from([surface.clone(), painter.clone()]),
        model::Trait::Trait {
            id: painter.clone(),
            arguments: Box::default(),
        },
        model::Type::Definition {
            id: surface.clone(),
            arguments: Box::from([model::Argument::Type(model::Type::Parameter {
                owner: implementation.clone(),
                index: 0,
            })]),
        },
        model::Safety::Safe,
        model::Polarity::Positive,
        false,
        false,
        type_generics(&implementation, 0),
        Box::default(),
        span(4, 5),
        model::Origin::Source,
    )];
    let exports = vec![ledger::Path::Imported(ledger::Export::new(
        identity::Export::new(
            "parts".into(),
            Box::from([Box::<str>::from("surface"), Box::<str>::from("Surface")]),
            identity::Namespace::Type,
        ),
        surface.clone(),
        Box::default(),
        Box::default(),
        span(6, 7),
    ))];
    let (empty, _, _) = projected_implementations(0);
    (
        rebuilt(&empty, definitions, exports, implementations),
        surface,
        painter,
    )
}

/// Return classifier evidence with both complete and rejected recursive support.
pub fn support_outcomes() -> api::Graph {
    graph_with_support(true)
}

/// Return classifier evidence whose canonical support edge order revisits one provenance.
pub fn interleaved_support_outcomes() -> api::Graph {
    graph_with_support_order(true, true)
}

/// Return the smallest classifier fixture with one exact implementation ledger
/// and one exact associated outcome.
pub fn classification_implementation_outcomes() -> api::Graph {
    implementation_outcomes(None)
}

/// [`classification_implementation_outcomes`], and with `lent`, a trait
/// `Lend` that `Target` implements at `lent`, as bytes' `impl
/// Borrow<[u8]> for Bytes`, with a by-value method its impl writes,
/// `lend`.
/// std's `Option`, which `implementation_outcomes` declares beside its
/// trait for an argument to name.
pub fn implementation_option() -> identity::Definition {
    sysroot_definition("a6", identity::Namespace::Type, "core")
}

pub fn implementation_outcomes(lent: Option<model::Type>) -> api::Graph {
    let target = definition("a0", identity::Namespace::Type);
    let implementation = definition("a1", identity::Namespace::Type);
    let associated = definition("a2", identity::Namespace::Value);
    let mut definitions = vec![
        model::Definition::new(
            target.clone(),
            path(&["fixture", "Target"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(model::FieldForm::Unit, Box::default(), true, false),
                generics: generics(),
            },
            span(500, 501),
            model::Origin::Source,
        ),
        model::Definition::new(
            associated.clone(),
            path(&["fixture", "Target", "method"]),
            model::Owner::Implementation(implementation.clone()),
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::default(),
                    model::Type::Primitive("bool".into()),
                ),
                generics: generics(),
            },
            span(502, 503),
            model::Origin::Source,
        ),
    ];
    let target_type = model::Type::Definition {
        id: target.clone(),
        arguments: Box::default(),
    };
    let lent = lent.map(|argument| {
        definitions.push(model::Definition::new(
            implementation_option(),
            path(&["core", "option", "Option"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: "enum".into(),
                visible_path: Box::default(),
            },
            span(516, 517),
            model::Origin::Source,
        ));
        let lend = definition("a3", identity::Namespace::Type);
        let implementation = definition("a4", identity::Namespace::Type);
        let member = definition("a5", identity::Namespace::Value);
        definitions.push(model::Definition::new(
            lend.clone(),
            path(&["fixture", "Lend"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Trait {
                unsafe_trait: false,
                auto_trait: false,
                supertraits: Box::default(),
                associated: Box::default(),
                provided: Box::default(),
                generics: generics(),
                visible_path: Box::default(),
                elaborated: Box::default(),
            },
            span(510, 511),
            model::Origin::Source,
        ));
        definitions.push(model::Definition::new(
            member.clone(),
            path(&["fixture", "Target", "lend"]),
            model::Owner::Implementation(implementation.clone()),
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::Value {
                        ty: target_type.clone(),
                    },
                    Box::default(),
                    model::Type::Primitive("bool".into()),
                ),
                generics: generics(),
            },
            span(512, 513),
            model::Origin::Source,
        ));
        model::Implementation::new(
            "fixture-target-lend".into(),
            implementation,
            Box::from([target.clone(), lend.clone()]),
            model::Trait::Trait {
                id: lend,
                arguments: Box::from([
                    model::Argument::Type(target_type.clone()),
                    model::Argument::Type(argument),
                ]),
            },
            target_type.clone(),
            model::Safety::Safe,
            model::Polarity::Positive,
            false,
            false,
            generics(),
            Box::from([member]),
            span(514, 515),
            model::Origin::Source,
        )
    });
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let mut implementations = vec![model::Implementation::new(
        "fixture-target-impl".into(),
        implementation,
        Box::from([target.clone()]),
        model::Trait::Inherent,
        model::Type::Definition {
            id: target.clone(),
            arguments: Box::default(),
        },
        model::Safety::Safe,
        model::Polarity::Positive,
        false,
        false,
        generics(),
        Box::from([associated]),
        span(504, 505),
        model::Origin::Source,
    )];
    implementations.extend(lent);
    implementations.sort_by(|left, right| left.id().cmp(right.id()));
    let exports = vec![ledger::Path::Imported(ledger::Export::new(
        identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("Target")]),
            identity::Namespace::Type,
        ),
        target,
        Box::default(),
        Box::default(),
        span(506, 507),
    ))];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        implementations,
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("implementation-outcome classifier fixture seals")
}

/// Return a deterministic graph containing exact pinned iced profile anchors.
pub fn iced_profile() -> api::Graph {
    iced_profile_graph(true, IcedElementCase::Primary).expect("pinned iced profile fixture seals")
}

/// Return the pinned iced anchors under one explicitly selected universe.
pub fn iced_profile_with_universe(universe: [u8; 32]) -> api::Graph {
    iced_profile_graph_with_universe(true, IcedElementCase::Primary, universe)
        .expect("selected iced profile fixture seals")
}

/// Return pinned iced anchors whose `Text` has no `Widget` implementation.
pub fn iced_profile_without_widget_impl() -> api::Graph {
    iced_profile_graph(false, IcedElementCase::Primary)
        .expect("pinned iced profile fixture without a Text Widget impl seals")
}

/// Exact public-Element evidence variants for cross-crate profile tests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IcedElementCase {
    /// The public alias targets the primary Element while its overlay sibling is retained.
    Primary,
    /// The same evidence is constructed in reverse insertion order before canonical sealing.
    Shuffled,
    /// The public Element export is absent.
    MissingAlias,
    /// The public Element export is rejected.
    RejectedAlias,
    /// Two outcomes claim the same public Element export identity.
    DuplicateAlias,
    /// The exported iced definition is not a type alias.
    NonTypeAlias,
    /// The alias normalizes to a non-definition compiler type.
    NonDefinitionTarget,
    /// The alias normalizes to a struct outside the pinned iced source universe.
    ForeignTarget,
    /// The alias normalizes to the distinct overlay Element struct.
    OverlayTarget,
    /// The alias normalizes to a pinned iced_core definition that is not a struct.
    NonStructTarget,
    /// The alias reorders its otherwise exact generic parameter mapping.
    MisorderedArguments,
}

/// Return one exact public-Element fixture outcome.
pub fn iced_profile_element_case(case: IcedElementCase) -> api::Result<api::Graph> {
    iced_profile_graph(true, case)
}

/// Return an encoded imported facade with the iced semantic anchor types.
pub fn iced_semantic_facade_plan() -> Box<[u8]> {
    crate::surface::facade::iced_semantic_fixture()
}

/// Add ordinary sibling children that force module bindings beside the iced
/// text operation endpoint while preserving the sealed proof rows.
pub fn iced_text_module_facade_plan(bytes: &[u8]) -> Box<[u8]> {
    crate::surface::facade::iced_text_module_fixture(bytes)
}

/// Return an encoded custom-widget facade preceding its iced projection target.
pub fn iced_projection_facade_plan() -> Box<[u8]> {
    crate::surface::facade::iced_projection_fixture()
}

/// Return an encoded runner plan: a `native` root with a constructible unit
/// `Source` and `produce() -> Source`, and a `target` root with `Event<Message>`.
pub fn runner_native_facade_plan() -> Box<[u8]> {
    crate::surface::facade::runner_image_fixture(
        &crate::surface::facade::runner_native_fixture(),
        false,
    )
}

/// Return the plan a runner embeds for the native plan whose `Source` and
/// `produce` lie in one module `native` reaches at `renderer::wgpu`, `wgpu`
/// and a crate's hidden segment: the two later paths re-export the first.
pub fn runner_reexported_facade_plan() -> Box<[u8]> {
    crate::surface::facade::runner_image_fixture(
        &crate::surface::facade::runner_reexported_fixture(),
        true,
    )
}

/// The runner's plan of [`runner_native_facade_plan`] as JSON, which a
/// runner built whole before its image held it.
pub fn runner_native_plan_json() -> Box<[u8]> {
    crate::surface::facade::runner_json_fixture(&crate::surface::facade::runner_native_fixture())
}

/// The runner's plan of [`runner_reexported_facade_plan`] as JSON.
pub fn runner_reexported_plan_json() -> Box<[u8]> {
    crate::surface::facade::runner_reexported_fixture()
}

/// The runner's plan of [`runner_foreign_facade_plan`] as JSON.
pub fn runner_foreign_plan_json() -> Box<[u8]> {
    crate::surface::facade::runner_json_fixture(&crate::surface::facade::runner_foreign_fixture())
}

/// Return the runner plan with `Source` declared by `target`, so `native`'s
/// `produce() -> Source` resolves through a facade after it in root order.
pub fn runner_foreign_facade_plan() -> Box<[u8]> {
    crate::surface::facade::runner_image_fixture(
        &crate::surface::facade::runner_foreign_fixture(),
        false,
    )
}

/// The universe the iced fixtures resolve in: a fixed one, as a fixture
/// names no toolchain's.
const ICED_UNIVERSE: [u8; 32] = *b"rawr.test_fixture.iced.universe!";

fn iced_profile_graph(retain_text_widget: bool, case: IcedElementCase) -> api::Result<api::Graph> {
    iced_profile_graph_with_universe(retain_text_widget, case, ICED_UNIVERSE)
}

/// iced master's shapes: `iced::Element` is iced_widget's alias,
/// `Text<'a, Theme>` has no `Renderer`, `text` takes `impl IntoFragment<'a>`,
/// and a widget becomes an Element through `Widget::_boxed`, not `From`.
fn iced_profile_graph_with_universe(
    retain_text_widget: bool,
    case: IcedElementCase,
    universe: [u8; 32],
) -> api::Result<api::Graph> {
    let widget = package_definition("iced_core", "10", identity::Namespace::Type, ICED_SOURCE);
    let element = package_definition("iced_core", "11", identity::Namespace::Type, ICED_SOURCE);
    let dial = package_definition(
        "rawr-iced-dial-fixture",
        "13",
        identity::Namespace::Type,
        "path+file:///dial",
    );
    let button = package_definition("iced_widget", "14", identity::Namespace::Value, ICED_SOURCE);
    let primary = package_definition("iced_widget", "15", identity::Namespace::Value, ICED_SOURCE);
    let widget_impl = package_definition(
        "rawr-iced-dial-fixture",
        "16",
        identity::Namespace::Type,
        "path+file:///dial",
    );
    let element_alias =
        package_definition("iced_widget", "18", identity::Namespace::Type, ICED_SOURCE);
    let overlay = package_definition("iced_core", "19", identity::Namespace::Type, ICED_SOURCE);
    let foreign = package_definition(
        "foreign-element",
        "20",
        identity::Namespace::Type,
        "path+file:///foreign-element",
    );
    let non_struct = package_definition("iced_core", "21", identity::Namespace::Type, ICED_SOURCE);
    let text = package_definition("iced_core", "24", identity::Namespace::Type, ICED_SOURCE);
    let text_alias =
        package_definition("iced_widget", "25", identity::Namespace::Type, ICED_SOURCE);
    let text_widget_impl =
        package_definition("iced_core", "26", identity::Namespace::Type, ICED_SOURCE);
    let text_operation =
        package_definition("iced_widget", "40", identity::Namespace::Value, ICED_SOURCE);
    let theme = package_definition("iced_core", "41", identity::Namespace::Type, ICED_SOURCE);
    let color = package_definition("iced_core", "46", identity::Namespace::Type, ICED_SOURCE);
    let length = package_definition("iced_core", "47", identity::Namespace::Type, ICED_SOURCE);
    let rectangle = package_definition("iced_core", "48", identity::Namespace::Type, ICED_SOURCE);
    let vector = package_definition("iced_core", "49", identity::Namespace::Type, ICED_SOURCE);
    let alias_target = match case {
        IcedElementCase::ForeignTarget => &foreign,
        IcedElementCase::OverlayTarget => &overlay,
        IcedElementCase::NonStructTarget => &non_struct,
        IcedElementCase::Primary
        | IcedElementCase::Shuffled
        | IcedElementCase::MissingAlias
        | IcedElementCase::RejectedAlias
        | IcedElementCase::DuplicateAlias
        | IcedElementCase::NonTypeAlias
        | IcedElementCase::NonDefinitionTarget
        | IcedElementCase::MisorderedArguments => &element,
    };
    let alias_kind = if case == IcedElementCase::NonTypeAlias {
        model::Kind::Struct {
            fields: model::FieldSet::new(model::FieldForm::Record, Box::default(), false, false),
            generics: element_generics(&element_alias),
        }
    } else {
        let ty = if case == IcedElementCase::NonDefinitionTarget {
            model::Type::Primitive("u8".into())
        } else {
            model::Type::Definition {
                id: alias_target.clone(),
                arguments: element_arguments(
                    &element_alias,
                    case == IcedElementCase::MisorderedArguments,
                ),
            }
        };
        model::Kind::TypeAlias {
            ty,
            generics: element_generics(&element_alias),
        }
    };
    let mut definitions = vec![
        model::Definition::new(
            widget.clone(),
            path(&["iced_core", "widget", "Widget"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Trait {
                unsafe_trait: false,
                auto_trait: false,
                supertraits: Box::default(),
                associated: Box::default(),
                provided: Box::default(),
                generics: generics(),
                visible_path: Box::default(),
                elaborated: Box::default(),
            },
            span(300, 310),
            model::Origin::Source,
        ),
        model::Definition::new(
            element.clone(),
            path(&["iced_core", "widget", "element", "Element"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::default(),
                    false,
                    false,
                ),
                generics: element_generics(&element),
            },
            span(311, 320),
            model::Origin::Source,
        ),
        model::Definition::new(
            overlay.clone(),
            path(&["iced_core", "overlay", "element", "Element"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::default(),
                    false,
                    false,
                ),
                generics: element_generics(&overlay),
            },
            span(321, 330),
            model::Origin::Source,
        ),
        model::Definition::new(
            element_alias.clone(),
            path(&["iced_widget", "Element"]),
            model::Owner::Free,
            model::Visibility::Public,
            alias_kind,
            span(331, 340),
            model::Origin::Source,
        ),
        model::Definition::new(
            text.clone(),
            path(&["iced_core", "widget", "text", "Text"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::default(),
                    false,
                    false,
                ),
                generics: text_generics(&text),
            },
            span(331, 332),
            model::Origin::Source,
        ),
        model::Definition::new(
            text_alias.clone(),
            path(&["iced_widget", "text", "Text"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::TypeAlias {
                ty: model::Type::Definition {
                    id: text.clone(),
                    arguments: text_arguments(&text_alias),
                },
                generics: text_generics(&text_alias),
            },
            span(332, 333),
            model::Origin::Source,
        ),
        text_operation_definition(text_operation.clone(), &text),
        model::Definition::new(
            theme.clone(),
            path(&["iced_core", "theme", "Theme"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Enum {
                variants: Box::default(),
                non_exhaustive: false,
                generics: generics(),
            },
            span(333, 334),
            model::Origin::Source,
        ),
        model::Definition::new(
            dial.clone(),
            path(&["dial", "Dial"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::default(),
                    false,
                    false,
                ),
                generics: type_generics(&dial, 0),
            },
            span(351, 360),
            model::Origin::Source,
        ),
        function_definition(
            button.clone(),
            &["iced_widget", "helpers", "button"],
            model::Type::Definition {
                id: element.clone(),
                arguments: Box::default(),
            },
            span(361, 370),
        ),
        function_definition(
            primary.clone(),
            &["iced_widget", "button", "primary"],
            model::Type::Primitive("i64".into()),
            span(371, 380),
        ),
    ];
    definitions.extend(iced_abi_definitions(&color, &length, &rectangle, &vector));
    if case == IcedElementCase::ForeignTarget {
        definitions.push(model::Definition::new(
            foreign.clone(),
            path(&["foreign_element", "Element"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::default(),
                    false,
                    false,
                ),
                generics: element_generics(&foreign),
            },
            span(381, 390),
            model::Origin::Source,
        ));
    }
    if case == IcedElementCase::NonStructTarget {
        definitions.push(model::Definition::new(
            non_struct.clone(),
            path(&["iced_core", "element", "NotElement"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Enum {
                variants: Box::default(),
                non_exhaustive: false,
                generics: element_generics(&non_struct),
            },
            span(391, 400),
            model::Origin::Source,
        ));
    }
    if case == IcedElementCase::Shuffled {
        definitions.reverse();
    }
    definitions.sort_unstable_by(|left, right| left.id().cmp(right.id()));
    let mut implementations = vec![
        model::Implementation::new(
            "dial-widget".into(),
            widget_impl.clone(),
            Box::from([widget.clone(), dial.clone()]),
            model::Trait::Trait {
                id: widget.clone(),
                arguments: Box::default(),
            },
            model::Type::Definition {
                id: dial.clone(),
                arguments: Box::from([model::Argument::Type(model::Type::Parameter {
                    owner: widget_impl.clone(),
                    index: 0,
                })]),
            },
            model::Safety::Safe,
            model::Polarity::Positive,
            false,
            false,
            type_generics(&widget_impl, 0),
            Box::default(),
            span(361, 370),
            model::Origin::Source,
        ),
        model::Implementation::new(
            "text-widget".into(),
            text_widget_impl.clone(),
            Box::from([widget.clone(), text.clone()]),
            model::Trait::Trait {
                id: widget.clone(),
                arguments: Box::default(),
            },
            model::Type::Definition {
                id: text.clone(),
                arguments: text_arguments(&text_widget_impl),
            },
            model::Safety::Safe,
            model::Polarity::Positive,
            false,
            false,
            text_generics(&text_widget_impl),
            Box::default(),
            span(381, 382),
            model::Origin::Source,
        ),
    ];
    if !retain_text_widget {
        implementations.retain(|implementation| implementation.key() != "text-widget");
    }
    if case == IcedElementCase::Shuffled {
        implementations.reverse();
    }
    implementations.sort_unstable_by(|left, right| left.id().cmp(right.id()));
    let mut exports = [
        (dial, "Dial"),
        (button, "widget::button"),
        (primary, "widget::button::primary"),
        (text_alias.clone(), "widget::Text"),
        (text_alias, "widget::text::Text"),
        (text_operation, "widget::text"),
        (text.clone(), "advanced::graphics::core::widget::Text"),
        (text.clone(), "advanced::graphics::core::widget::text::Text"),
        (
            text.clone(),
            "advanced::graphics::futures::core::widget::Text",
        ),
        (
            text.clone(),
            "advanced::graphics::futures::core::widget::text::Text",
        ),
        (text.clone(), "advanced::widget::Text"),
        (text, "advanced::widget::text::Text"),
        (element.clone(), "advanced::graphics::core::Element"),
        (
            element.clone(),
            "advanced::graphics::futures::core::Element",
        ),
        (color, "Color"),
        (length, "Length"),
        (rectangle, "Rectangle"),
        (vector, "Vector"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (target, name))| {
        ledger::Path::Imported(ledger::Export::new(
            identity::Export::new(
                if name == "Dial" { "dial" } else { "iced" }.into(),
                name.split("::")
                    .map(Into::into)
                    .collect::<Vec<Box<str>>>()
                    .into_boxed_slice(),
                target.namespace(),
            ),
            target,
            Box::default(),
            Box::default(),
            span(390 + index as u32, 391 + index as u32),
        ))
    })
    .collect::<Vec<_>>();
    let element_key = || {
        identity::Export::new(
            "iced".into(),
            Box::from([Box::<str>::from("Element")]),
            identity::Namespace::Type,
        )
    };
    match case {
        IcedElementCase::MissingAlias => {}
        IcedElementCase::RejectedAlias => exports.push(ledger::Path::Rejected {
            key: element_key(),
            reason: ledger::Reason::UnresolvedDefinition(element_alias.clone()),
            span: span(401, 402),
        }),
        IcedElementCase::Primary
        | IcedElementCase::Shuffled
        | IcedElementCase::NonTypeAlias
        | IcedElementCase::NonDefinitionTarget
        | IcedElementCase::ForeignTarget
        | IcedElementCase::OverlayTarget
        | IcedElementCase::NonStructTarget
        | IcedElementCase::MisorderedArguments
        | IcedElementCase::DuplicateAlias => {
            exports.push(ledger::Path::Imported(ledger::Export::new(
                element_key(),
                element_alias.clone(),
                Box::default(),
                Box::default(),
                span(403, 404),
            )));
            if case == IcedElementCase::DuplicateAlias {
                exports.push(ledger::Path::Imported(ledger::Export::new(
                    element_key(),
                    element_alias.clone(),
                    Box::default(),
                    Box::default(),
                    span(405, 406),
                )));
            }
        }
    }
    if case == IcedElementCase::Shuffled {
        exports.reverse();
    }
    exports.sort_unstable_by(|left, right| left.key().cmp(right.key()));
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture_with_universe(Some(universe)),
        Vec::new(),
        definitions,
        exports,
        implementations,
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
}

fn iced_abi_definitions(
    color: &identity::Definition,
    length: &identity::Definition,
    rectangle: &identity::Definition,
    vector: &identity::Definition,
) -> Vec<model::Definition> {
    let bounds = package_definition("iced_core", "50", identity::Namespace::Type, ICED_SOURCE);
    let sizing = package_definition("iced_core", "51", identity::Namespace::Type, ICED_SOURCE);
    let fluid = package_definition("iced_core", "52", identity::Namespace::Type, ICED_SOURCE);
    let public_field = |name: &str, index: u32, ty: model::Type| {
        model::Field::new(
            name.into(),
            index,
            model::Visibility::Public,
            ty,
            span(600 + index, 601 + index),
        )
    };
    let variant = |name: &str, form: model::FieldForm, fields: Box<[model::Field]>, index: u32| {
        model::Variant::new(
            name.into(),
            model::FieldSet::new(form, fields, true, false),
            model::Default::Absent,
            span(620 + index, 621 + index),
        )
    };
    vec![
        model::Definition::new(
            color.clone(),
            path(&["iced_core", "color", "Color"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::from([
                        public_field("r", 0, model::Type::Primitive("f32".into())),
                        public_field("g", 1, model::Type::Primitive("f32".into())),
                        public_field("b", 2, model::Type::Primitive("f32".into())),
                        public_field("a", 3, model::Type::Primitive("f32".into())),
                    ]),
                    true,
                    false,
                ),
                generics: generics(),
            },
            span(600, 610),
            model::Origin::Source,
        ),
        model::Definition::new(
            length.clone(),
            path(&["iced_core", "length", "Length"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Enum {
                variants: Box::from([
                    variant("Fit", model::FieldForm::Unit, Box::default(), 0),
                    variant("Fill", model::FieldForm::Unit, Box::default(), 1),
                    variant(
                        "FillPortion",
                        model::FieldForm::Tuple,
                        Box::from([public_field("0", 0, model::Type::Primitive("u16".into()))]),
                        2,
                    ),
                    variant("Shrink", model::FieldForm::Unit, Box::default(), 3),
                    variant(
                        "Fixed",
                        model::FieldForm::Tuple,
                        Box::from([public_field("0", 0, model::Type::Primitive("f32".into()))]),
                        4,
                    ),
                    variant(
                        "Bounded",
                        model::FieldForm::Record,
                        Box::from([
                            public_field(
                                "bounds",
                                0,
                                model::Type::Definition {
                                    id: bounds.clone(),
                                    arguments: Box::default(),
                                },
                            ),
                            public_field(
                                "sizing",
                                1,
                                model::Type::Definition {
                                    id: sizing.clone(),
                                    arguments: Box::default(),
                                },
                            ),
                        ]),
                        5,
                    ),
                    variant(
                        "Fluid",
                        model::FieldForm::Tuple,
                        Box::from([public_field(
                            "0",
                            0,
                            model::Type::Definition {
                                id: fluid.clone(),
                                arguments: Box::default(),
                            },
                        )]),
                        6,
                    ),
                ]),
                non_exhaustive: false,
                generics: generics(),
            },
            span(611, 640),
            model::Origin::Source,
        ),
        abi_generic_struct(
            rectangle,
            &["iced_core", "rectangle", "Rectangle"],
            &["x", "y", "width", "height"],
            641,
        ),
        abi_generic_struct(vector, &["iced_core", "vector", "Vector"], &["x", "y"], 650),
        abi_support_struct(bounds, &["iced_core", "length", "Bounds"], 660),
        abi_support_struct(sizing, &["iced_core", "length", "Sizing"], 670),
        abi_support_struct(fluid, &["iced_core", "length", "Fluid"], 680),
    ]
}

fn abi_generic_struct(
    id: &identity::Definition,
    display: &[&str],
    names: &[&str],
    start: u32,
) -> model::Definition {
    let fields = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            model::Field::new(
                (*name).into(),
                u32::try_from(index).expect("ABI fixture field index fits"),
                model::Visibility::Public,
                model::Type::Parameter {
                    owner: id.clone(),
                    index: 0,
                },
                span(start + index as u32, start + index as u32 + 1),
            )
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();
    model::Definition::new(
        id.clone(),
        path(display),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Struct {
            fields: model::FieldSet::new(model::FieldForm::Record, fields, true, false),
            generics: model::Generics::new(
                Box::from([model::Parameter::new(
                    id.clone(),
                    0,
                    "T".into(),
                    model::ParameterKind::Type {
                        bounds: Box::default(),
                        default: model::Default::Present(model::Type::Primitive("f32".into())),
                    },
                )]),
                Box::default(),
            ),
        },
        span(start, start + 8),
        model::Origin::Source,
    )
}

fn abi_support_struct(id: identity::Definition, display: &[&str], start: u32) -> model::Definition {
    model::Definition::new(
        id,
        path(display),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Struct {
            fields: model::FieldSet::new(model::FieldForm::Unit, Box::default(), true, false),
            generics: generics(),
        },
        span(start, start + 1),
        model::Origin::Source,
    )
}

fn graph_with_support(retain_support: bool) -> api::Graph {
    graph_with_support_order(retain_support, false)
}

fn graph_with_support_order(retain_support: bool, interleave_provenance: bool) -> api::Graph {
    captured_graph_with_support_order(retain_support, interleave_provenance)
}

pub fn captured_support_outcomes() -> api::Graph {
    captured_graph_with_support_order(true, false)
}

fn captured_graph_with_support_order(
    retain_support: bool,
    interleave_provenance: bool,
) -> api::Graph {
    let pair = definition("01", identity::Namespace::Type);
    let choice = definition("02", identity::Namespace::Type);
    let maximum = definition("03", identity::Namespace::Value);
    let accept = definition("04", identity::Namespace::Value);
    let unsafe_call = definition("05", identity::Namespace::Value);
    let module = definition("06", identity::Namespace::Type);
    let mut definitions = vec![
        model::Definition::new(
            pair.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("Pair")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::from([
                        model::Field::new(
                            "left".into(),
                            0,
                            model::Visibility::Public,
                            model::Type::Primitive("i64".into()),
                            span(10, 14),
                        ),
                        model::Field::new(
                            "flag".into(),
                            1,
                            model::Visibility::Public,
                            model::Type::Primitive("bool".into()),
                            span(16, 20),
                        ),
                    ]),
                    true,
                    false,
                ),
                generics: generics(),
            },
            span(0, 22),
            model::Origin::Source,
        ),
        model::Definition::new(
            choice.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("Choice")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Enum {
                variants: Box::from([
                    model::Variant::new(
                        "Empty".into(),
                        model::FieldSet::new(model::FieldForm::Unit, Box::default(), true, false),
                        model::Default::Absent,
                        span(30, 35),
                    ),
                    model::Variant::new(
                        "Count".into(),
                        model::FieldSet::new(
                            model::FieldForm::Tuple,
                            Box::from([model::Field::new(
                                "0".into(),
                                0,
                                model::Visibility::Public,
                                model::Type::Primitive("i64".into()),
                                span(37, 40),
                            )]),
                            true,
                            false,
                        ),
                        model::Default::Absent,
                        span(36, 41),
                    ),
                ]),
                non_exhaustive: false,
                generics: generics(),
            },
            span(24, 42),
            model::Origin::Source,
        ),
        model::Definition::new(
            maximum.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("MAX")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Const {
                ty: model::Type::Primitive("i64".into()),
                value: model::Default::Present(model::Const::Literal {
                    ty: "i64".into(),
                    value: "42".into(),
                }),
            },
            span(44, 50),
            model::Origin::Source,
        ),
        function(
            accept.clone(),
            model::Safety::Safe,
            model::Type::Definition {
                id: pair.clone(),
                arguments: Box::default(),
            },
        ),
        function(
            unsafe_call.clone(),
            model::Safety::Unsafe,
            model::Type::Primitive("i64".into()),
        ),
        model::Definition::new(
            module.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("nested")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Module,
            span(80, 86),
            model::Origin::Source,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let support = if retain_support {
        let unresolved = definition("07", identity::Namespace::Type);
        let mut support = vec![
            ledger::Support::Complete {
                id: choice.clone(),
                provenance: pair.clone(),
                role: ledger::SupportRole::Definition,
            },
            ledger::Support::Rejected {
                id: unresolved.clone(),
                provenance: pair.clone(),
                role: ledger::SupportRole::Definition,
                reason: ledger::Reason::UnresolvedDefinition(unresolved),
                span: span(88, 92),
            },
        ];
        if interleave_provenance {
            support.insert(
                1,
                ledger::Support::Complete {
                    id: maximum.clone(),
                    provenance: choice.clone(),
                    role: ledger::SupportRole::Definition,
                },
            );
        }
        support
    } else {
        Vec::new()
    };
    let pair_alias = pair.clone();
    let exports = [
        pair,
        choice,
        maximum,
        accept,
        unsafe_call,
        module,
        pair_alias,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, target)| {
        let namespace = target.namespace();
        ledger::Path::Imported(ledger::Export::new(
            identity::Export::new(
                "fixture".into(),
                Box::from([format!("item_{index}").into_boxed_str()]),
                namespace,
            ),
            target,
            Box::default(),
            Box::default(),
            span(100 + index as u32, 101 + index as u32),
        ))
    })
    .collect();
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        support,
        &mut allocation,
    )
    .expect("canonical classifier fixture seals")
}

/// Return one graph spanning the remaining closed representability families.
pub fn representability_families() -> api::Graph {
    let alias = definition("10", identity::Namespace::Type);
    let method = definition("11", identity::Namespace::Value);
    let generic = definition("12", identity::Namespace::Value);
    let mut definitions = vec![
        model::Definition::new(
            alias.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("Alias")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::TypeAlias {
                ty: model::Type::Primitive("i64".into()),
                generics: generics(),
            },
            span(200, 210),
            model::Origin::Source,
        ),
        model::Definition::new(
            method.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("borrow")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::Reference {
                        lifetime: model::Lifetime::Erased,
                        mutability: model::Mutability::Shared,
                        ty: model::Type::Primitive("i64".into()),
                    },
                    Box::default(),
                    model::Type::Primitive("bool".into()),
                ),
                generics: generics(),
            },
            span(212, 230),
            model::Origin::Source,
        ),
        model::Definition::new(
            generic.clone(),
            Box::from([Box::<str>::from("fixture"), Box::<str>::from("generic")]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::from([model::Type::Parameter {
                        owner: generic.clone(),
                        index: 0,
                    }]),
                    model::Type::Primitive("bool".into()),
                ),
                generics: model::Generics::new(
                    Box::from([model::Parameter::new(
                        generic.clone(),
                        0,
                        "T".into(),
                        model::ParameterKind::Type {
                            bounds: Box::default(),
                            default: model::Default::Absent,
                        },
                    )]),
                    Box::default(),
                ),
            },
            span(232, 250),
            model::Origin::Source,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let mut exports = [alias, method, generic]
        .into_iter()
        .enumerate()
        .map(|(index, target)| {
            ledger::Path::Imported(ledger::Export::new(
                identity::Export::new(
                    "fixture".into(),
                    Box::from([format!("family_{index}").into_boxed_str()]),
                    target.namespace(),
                ),
                target,
                Box::default(),
                Box::default(),
                span(260 + index as u32, 261 + index as u32),
            ))
        })
        .collect::<Vec<_>>();
    exports.push(ledger::Path::Excluded {
        key: identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("excluded")]),
            identity::Namespace::Value,
        ),
        reason: "fixture policy".into(),
        policy_span: span(270, 271),
        source_span: span(272, 273),
    });
    exports.push(ledger::Path::Rejected {
        key: identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("rejected")]),
            identity::Namespace::Value,
        ),
        reason: ledger::Reason::InvalidAliasChain,
        span: span(274, 275),
    });
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("representability-family fixture seals")
}

/// A crate whose root exports a derive macro, `fixture::Serialize`, an
/// attribute macro, `fixture::main`, from a proc-macro crate, and a value
/// rejected with the derive kind, as the extraction reports them.
pub fn derive_exports() -> api::Graph {
    let export = |name: &str, namespace| {
        identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from(name)]),
            namespace,
        )
    };
    let derive = || ledger::Reason::UnsupportedPublicPath {
        compiler_kind: rawr_import_vocabulary::api::ledger::DERIVE_MACRO.into(),
    };
    let exports = vec![
        ledger::Path::Rejected {
            key: export("Serialize", identity::Namespace::Macro),
            reason: derive(),
            span: span(1, 2),
        },
        ledger::Path::Rejected {
            key: export("main", identity::Namespace::Macro),
            reason: ledger::Reason::ExternalAuthorityUnavailable {
                crate_name: "fixture_macros".into(),
                stable_crate_id: "0123456789abcdef".into(),
            },
            span: span(3, 4),
        },
        ledger::Path::Rejected {
            key: export("value", identity::Namespace::Value),
            reason: derive(),
            span: span(5, 6),
        },
    ];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        Vec::new(),
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("derive fixture seals")
}

/// A free function taking and returning core's `Option`:
/// `fixture::pick(Option<i64>) -> Option<Option<bool>>`.
pub fn option_function() -> api::Graph {
    let option = sysroot_definition("30", identity::Namespace::Type, "core");
    let pick = definition("31", identity::Namespace::Value);
    let of = |ty: model::Type| model::Type::Definition {
        id: option.clone(),
        arguments: Box::from([model::Argument::Type(ty)]),
    };
    let mut definitions = vec![
        model::Definition::new(
            pick.clone(),
            path(&["fixture", "pick"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::from([of(model::Type::Primitive("i64".into()))]),
                    of(of(model::Type::Primitive("bool".into()))),
                ),
                generics: generics(),
            },
            span(312, 330),
            model::Origin::Source,
        ),
        model::Definition::new(
            option.clone(),
            path(&["core", "option", "Option"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: "enum".into(),
                visible_path: Box::default(),
            },
            span(300, 310),
            model::Origin::Source,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let exports = vec![ledger::Path::Imported(ledger::Export::new(
        identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("pick")]),
            identity::Namespace::Value,
        ),
        pick,
        Box::default(),
        Box::default(),
        span(332, 333),
    ))];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("option fixture seals")
}

/// A struct whose private field holds a shared callable, as iced_core's
/// `shell::Waker`: `fixture::Waker { wake: Arc<dyn Fn() + Send + Sync +
/// 'static> }`.
#[cfg(test)]
pub(crate) fn waker_field() -> api::Graph {
    let waker = definition("70", identity::Namespace::Type);
    let arc = sysroot_definition("71", identity::Namespace::Type, "alloc");
    let fn_ = sysroot_definition("72", identity::Namespace::Type, "core");
    let send = sysroot_definition("73", identity::Namespace::Type, "core");
    let sync = sysroot_definition("74", identity::Namespace::Type, "core");
    let bound = |id: &identity::Definition, arguments: Box<[model::Argument]>| {
        model::ObjectBound::Trait(model::Bound::Trait {
            trait_id: id.clone(),
            arguments,
            polarity: model::Polarity::Positive,
            binders: Box::default(),
        })
    };
    let object = model::Type::TraitObject {
        bounds: Box::from([
            bound(
                &fn_,
                Box::from([model::Argument::Type(model::Type::Tuple(Box::default()))]),
            ),
            bound(&send, Box::default()),
            bound(&sync, Box::default()),
        ]),
        lifetime: model::Lifetime::Static,
    };
    let wake = model::Type::Definition {
        id: arc.clone(),
        arguments: Box::from([model::Argument::Type(object)]),
    };
    let sysroot = |id: &identity::Definition, segments: &[&str], kind: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: kind.into(),
                visible_path: Box::default(),
            },
            span(at, at + 5),
            model::Origin::Source,
        )
    };
    let mut definitions = vec![
        model::Definition::new(
            waker.clone(),
            path(&["fixture", "Waker"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::from([model::Field::new(
                        "wake".into(),
                        0,
                        model::Visibility::Restricted(waker.clone()),
                        wake,
                        span(720, 724),
                    )]),
                    false,
                    false,
                ),
                generics: generics(),
            },
            span(700, 730),
            model::Origin::Source,
        ),
        sysroot(&arc, &["alloc", "rcs", "arc", "Arc"], "struct", 740),
        sysroot(&fn_, &["core", "ops", "function", "Fn"], "trait", 750),
        sysroot(&send, &["core", "marker", "Send"], "trait", 760),
        sysroot(&sync, &["core", "marker", "Sync"], "trait", 770),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let exports = vec![ledger::Path::Imported(ledger::Export::new(
        identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("Waker")]),
            identity::Namespace::Type,
        ),
        waker,
        Box::default(),
        Box::default(),
        span(780, 781),
    ))];
    rebuilt(&option_function(), definitions, exports, Vec::new())
}

/// A free function taking and returning core's `Result`:
/// `fixture::check(Result<i64, String>) -> Result<Option<bool>, i64>`.
pub fn result_function() -> api::Graph {
    let result = sysroot_definition("40", identity::Namespace::Type, "core");
    let option = sysroot_definition("41", identity::Namespace::Type, "core");
    let string = sysroot_definition("42", identity::Namespace::Type, "alloc");
    let check = definition("43", identity::Namespace::Value);
    let of = |id: &identity::Definition, arguments: Vec<model::Type>| model::Type::Definition {
        id: id.clone(),
        arguments: arguments.into_iter().map(model::Argument::Type).collect(),
    };
    let i64 = || model::Type::Primitive("i64".into());
    let sysroot = |id: &identity::Definition, segments: &[&str], kind: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: kind.into(),
                visible_path: Box::default(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let definitions = vec![
        model::Definition::new(
            check.clone(),
            path(&["fixture", "check"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::from([of(&result, vec![i64(), of(&string, Vec::new())])]),
                    of(
                        &result,
                        vec![
                            of(&option, vec![model::Type::Primitive("bool".into())]),
                            i64(),
                        ],
                    ),
                ),
                generics: generics(),
            },
            span(342, 360),
            model::Origin::Source,
        ),
        sysroot(&result, &["core", "result", "Result"], "enum", 300),
        sysroot(&option, &["core", "option", "Option"], "enum", 311),
        sysroot(&string, &["alloc", "string", "String"], "struct", 322),
    ];
    let mut definitions = definitions;
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let exports = vec![ledger::Path::Imported(ledger::Export::new(
        identity::Export::new(
            "fixture".into(),
            Box::from([Box::<str>::from("check")]),
            identity::Namespace::Value,
        ),
        check,
        Box::default(),
        Box::default(),
        span(362, 363),
    ))];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("result fixture seals")
}

/// Two free functions generic over `F: Future`, as tokio's
/// `LocalKey::scope` is: `fixture::run<F: Future>(f: F) -> F::Output` and
/// `fixture::scope<F: Future>(f: F) -> Wrap<F>`, whose output names `F`
/// itself.
pub fn future_parameter_functions() -> api::Graph {
    let future = sysroot_definition("90", identity::Namespace::Type, "core");
    let output = sysroot_definition("91", identity::Namespace::Type, "core");
    let wrap = definition("92", identity::Namespace::Type);
    let run = definition("93", identity::Namespace::Value);
    let scope = definition("94", identity::Namespace::Value);
    let future_generics = |owner: &identity::Definition| {
        model::Generics::new(
            Box::from([model::Parameter::new(
                owner.clone(),
                0,
                "F".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            )]),
            Box::from([model::Predicate::Bound {
                ty: model::Type::Parameter {
                    owner: owner.clone(),
                    index: 0,
                },
                bound: model::Bound::Trait {
                    trait_id: future.clone(),
                    arguments: Box::default(),
                    polarity: model::Polarity::Positive,
                    binders: Box::default(),
                },
            }]),
        )
    };
    let function = |id: &identity::Definition, name: &str, output: model::Type, at: u32| {
        model::Definition::new(
            id.clone(),
            path(&["fixture", name]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::from([model::Type::Parameter {
                        owner: id.clone(),
                        index: 0,
                    }]),
                    output,
                ),
                generics: future_generics(id),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let sysroot = |id: &identity::Definition, segments: &[&str], kind: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: kind.into(),
                visible_path: Box::default(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let mut definitions = vec![
        sysroot(&future, &["core", "future", "Future"], "trait", 600),
        sysroot(
            &output,
            &["core", "future", "Future", "Output"],
            "associated-type",
            611,
        ),
        model::Definition::new(
            wrap.clone(),
            path(&["fixture", "Wrap"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::default(),
                    false,
                    false,
                ),
                generics: type_generics(&wrap, 0),
            },
            span(622, 632),
            model::Origin::Source,
        ),
        function(
            &run,
            "run",
            model::Type::Projection {
                trait_id: future.clone(),
                associated: output.clone(),
                arguments: Box::from([model::Argument::Type(model::Type::Parameter {
                    owner: run.clone(),
                    index: 0,
                })]),
            },
            633,
        ),
        function(
            &scope,
            "scope",
            model::Type::Definition {
                id: wrap.clone(),
                arguments: Box::from([model::Argument::Type(model::Type::Parameter {
                    owner: scope.clone(),
                    index: 0,
                })]),
            },
            644,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let export = |name: &str, namespace, id: &identity::Definition, at: u32| {
        ledger::Path::Imported(ledger::Export::new(
            identity::Export::new(
                "fixture".into(),
                Box::from([Box::<str>::from(name)]),
                namespace,
            ),
            id.clone(),
            Box::default(),
            Box::default(),
            span(at, at + 1),
        ))
    };
    let exports = vec![
        export("Wrap", identity::Namespace::Type, &wrap, 653),
        export("run", identity::Namespace::Value, &run, 655),
        export("scope", identity::Namespace::Value, &scope, 657),
    ];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("future parameter fixture seals")
}

/// Two crates' functions that give one opaque type, each leaving out
/// another of its captures: `fixture::wait<F: Future>(future: F) -> impl
/// Sized`, which captures `F`, and `holder::hold<A, F: Future>(value: A,
/// future: F)`, which gives the same opaque type at `A, F`. A script future
/// fills each `F`, so `wait` leaves out the opaque type's capture 0 and
/// `hold` its capture 1.
pub fn opaque_left_out_functions() -> api::Graph {
    let future = sysroot_definition("c0", identity::Namespace::Type, "core");
    let output = sysroot_definition("c1", identity::Namespace::Type, "core");
    let wait = definition("c2", identity::Namespace::Value);
    let hold = package_definition(
        "holder",
        "c3",
        identity::Namespace::Value,
        "path+file:///holder",
    );
    let opaque = definition("c4", identity::Namespace::Type);
    let parameter = |owner: &identity::Definition, index: u32| model::Type::Parameter {
        owner: owner.clone(),
        index,
    };
    // Each name a parameter of `owner`, the last one `F: Future`.
    let generics = |owner: &identity::Definition, names: &[&str]| {
        let parameters = names
            .iter()
            .zip(0_u32..)
            .map(|(name, index)| {
                model::Parameter::new(
                    owner.clone(),
                    index,
                    (*name).into(),
                    model::ParameterKind::Type {
                        bounds: Box::default(),
                        default: model::Default::Absent,
                    },
                )
            })
            .collect::<Box<[_]>>();
        let future_index = u32::try_from(names.len() - 1).expect("a fixture has few parameters");
        model::Generics::new(
            parameters,
            Box::from([model::Predicate::Bound {
                ty: parameter(owner, future_index),
                bound: model::Bound::Trait {
                    trait_id: future.clone(),
                    arguments: Box::default(),
                    polarity: model::Polarity::Positive,
                    binders: Box::default(),
                },
            }]),
        )
    };
    let function = |id: &identity::Definition, segments: &[&str], names: &[&str], at: u32| {
        let inputs = (0..u32::try_from(names.len()).expect("a fixture has few parameters"))
            .map(|index| parameter(id, index))
            .collect::<Box<[_]>>();
        // `hold`'s captures are its own parameters in order, as `wait`'s
        // are: the future is the last.
        let captures = inputs
            .iter()
            .cloned()
            .map(model::Argument::Type)
            .collect::<Box<[_]>>();
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    inputs,
                    model::Type::ImplTrait {
                        id: opaque.clone(),
                        bounds: Box::default(),
                        captures,
                    },
                ),
                generics: generics(id, names),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let sysroot = |id: &identity::Definition, segments: &[&str], kind: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: kind.into(),
                visible_path: Box::default(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let mut definitions = vec![
        sysroot(&future, &["core", "future", "Future"], "trait", 1000),
        sysroot(
            &output,
            &["core", "future", "Future", "Output"],
            "associated-type",
            1011,
        ),
        function(&wait, &["fixture", "wait"], &["F"], 1022),
        function(&hold, &["holder", "hold"], &["A", "F"], 1033),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let export = |crate_name: &str, name: &str, id: &identity::Definition, at: u32| {
        ledger::Path::Imported(ledger::Export::new(
            identity::Export::new(
                crate_name.into(),
                Box::from([Box::<str>::from(name)]),
                identity::Namespace::Value,
            ),
            id.clone(),
            Box::default(),
            Box::default(),
            span(at, at + 1),
        ))
    };
    let exports = vec![
        export("fixture", "wait", &wait, 1044),
        export("holder", "hold", &hold, 1046),
    ];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("opaque left-out fixture seals")
}

/// Free functions that take a closure, as iced's `sipper` does:
/// `fixture::sip<F, R>(make: F) -> i64` with `F: FnOnce() -> R, R:
/// Future`, whose closure returns a future, `fixture::sip_core<F, R>(make:
/// F) -> i64` with `R: Core` and `trait Core: Future`, whose closure returns
/// one through a supertrait, as sipper's `Sipper` is one (#1149), and
/// `fixture::ready<F, R>(make: F) -> i64` with `F: FnOnce() -> R`, whose
/// closure returns a value (#545).
pub fn future_closure_functions() -> api::Graph {
    let future = sysroot_definition("a0", identity::Namespace::Type, "core");
    let fn_once = sysroot_definition("a1", identity::Namespace::Type, "core");
    let output = sysroot_definition("a2", identity::Namespace::Type, "core");
    let sip = definition("a3", identity::Namespace::Value);
    let ready = definition("a4", identity::Namespace::Value);
    let core = definition("a5", identity::Namespace::Type);
    let sip_core = definition("a6", identity::Namespace::Value);
    let parameter = |owner: &identity::Definition, index: u32| model::Type::Parameter {
        owner: owner.clone(),
        index,
    };
    let bound = |owner: &identity::Definition,
                 index: u32,
                 trait_id: &identity::Definition,
                 arguments: Box<[model::Argument]>| model::Predicate::Bound {
        ty: parameter(owner, index),
        bound: model::Bound::Trait {
            trait_id: trait_id.clone(),
            arguments,
            polarity: model::Polarity::Positive,
            binders: Box::default(),
        },
    };
    let generics = |owner: &identity::Definition, output_bound: Option<&identity::Definition>| {
        let type_parameter = |index: u32, name: &str| {
            model::Parameter::new(
                owner.clone(),
                index,
                name.into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            )
        };
        let mut predicates = vec![
            bound(
                owner,
                0,
                &fn_once,
                Box::from([model::Argument::Type(model::Type::Tuple(Box::default()))]),
            ),
            model::Predicate::ProjectionEquality {
                projection: model::Type::Projection {
                    trait_id: fn_once.clone(),
                    associated: output.clone(),
                    arguments: Box::from([model::Argument::Type(parameter(owner, 0))]),
                },
                ty: parameter(owner, 1),
            },
        ];
        if let Some(trait_id) = output_bound {
            predicates.push(bound(owner, 1, trait_id, Box::default()));
        }
        model::Generics::new(
            Box::from([type_parameter(0, "F"), type_parameter(1, "R")]),
            predicates.into_boxed_slice(),
        )
    };
    let function = |id: &identity::Definition,
                    name: &str,
                    output_bound: Option<&identity::Definition>,
                    at: u32| {
        model::Definition::new(
            id.clone(),
            path(&["fixture", name]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::from([parameter(id, 0)]),
                    model::Type::Primitive("i64".into()),
                ),
                generics: generics(id, output_bound),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let sysroot = |id: &identity::Definition, segments: &[&str], kind: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: kind.into(),
                visible_path: Box::default(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let mut definitions = vec![
        sysroot(&future, &["core", "future", "Future"], "trait", 700),
        sysroot(&fn_once, &["core", "ops", "FnOnce"], "trait", 711),
        sysroot(
            &output,
            &["core", "ops", "FnOnce", "Output"],
            "associated-type",
            722,
        ),
        function(&sip, "sip", Some(&future), 733),
        function(&ready, "ready", None, 744),
        function(&sip_core, "sip_core", Some(&core), 760),
        model::Definition::new(
            core.clone(),
            path(&["fixture", "Core"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Trait {
                unsafe_trait: false,
                auto_trait: false,
                supertraits: Box::from([bound(&core, 0, &future, Box::default())]),
                associated: Box::default(),
                provided: Box::default(),
                generics: model::Generics::new(
                    Box::from([model::Parameter::new(
                        core.clone(),
                        0,
                        "Self".into(),
                        model::ParameterKind::Type {
                            bounds: Box::default(),
                            default: model::Default::Absent,
                        },
                    )]),
                    Box::default(),
                ),
                visible_path: Box::default(),
                elaborated: Box::default(),
            },
            span(771, 781),
            model::Origin::Source,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let export = |name: &str, id: &identity::Definition, at: u32| {
        ledger::Path::Imported(ledger::Export::new(
            identity::Export::new(
                "fixture".into(),
                Box::from([Box::<str>::from(name)]),
                identity::Namespace::Value,
            ),
            id.clone(),
            Box::default(),
            Box::default(),
            span(at, at + 1),
        ))
    };
    let exports = vec![
        export("sip", &sip, 755),
        export("ready", &ready, 757),
        export("sip_core", &sip_core, 759),
    ];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("future closure fixture seals")
}

/// The item shapes upstream iced examples reach (T204):
/// - `fixture::Rgb<S = Srgb, T = f32> { pub red: T, pub standard:
///   PhantomData<S> }`, as palette's `Rgb`;
/// - `fixture::inside(&(f64, f64), &[(f64, f64)]) -> Option<usize>`, as
///   voronator's `from_tuple`;
/// - `fixture::checksum(&[u8]) -> u64`, as image's `save_buffer` takes;
/// - `async fn fixture::list() -> Result<(Listing, Vec<Entry>), Listing>`,
///   as changelog's `Changelog::list`.
pub fn native_shapes() -> api::Graph {
    let option = sysroot_definition("70", identity::Namespace::Type, "core");
    let result = sysroot_definition("71", identity::Namespace::Type, "core");
    let vec = sysroot_definition("72", identity::Namespace::Type, "alloc");
    let phantom = sysroot_definition("73", identity::Namespace::Type, "core");
    let future = sysroot_definition("74", identity::Namespace::Type, "core");
    let output = sysroot_definition("75", identity::Namespace::Type, "core");
    let srgb = definition("76", identity::Namespace::Type);
    let rgb = definition("77", identity::Namespace::Type);
    let inside = definition("78", identity::Namespace::Value);
    let checksum = definition("79", identity::Namespace::Value);
    let listing = definition("7a", identity::Namespace::Type);
    let entry = definition("7b", identity::Namespace::Type);
    let list = definition("7c", identity::Namespace::Value);
    let opaque = definition("7d", identity::Namespace::Type);
    let pair = definition("7e", identity::Namespace::Type);
    let straw = sysroot_definition("7f", identity::Namespace::Type, "sipper");
    let download = definition("80", identity::Namespace::Value);
    let sipped = definition("81", identity::Namespace::Type);
    let of = |id: &identity::Definition, arguments: Vec<model::Type>| model::Type::Definition {
        id: id.clone(),
        arguments: arguments.into_iter().map(model::Argument::Type).collect(),
    };
    let primitive = |name: &str| model::Type::Primitive(name.into());
    let shared = |ty: model::Type| model::Type::Reference {
        lifetime: model::Lifetime::Erased,
        mutability: model::Mutability::Shared,
        ty: Box::new(ty),
    };
    let point = || model::Type::Tuple(Box::from([primitive("f64"), primitive("f64")]));
    let sysroot = |id: &identity::Definition, segments: &[&str], kind: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(segments),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Sysroot {
                compiler_kind: kind.into(),
                visible_path: Box::default(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let unit_struct = |id: &identity::Definition, name: &str, at: u32| {
        model::Definition::new(
            id.clone(),
            path(&["fixture", name]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(model::FieldForm::Unit, Box::default(), true, false),
                generics: generics(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let function = |id: &identity::Definition,
                    name: &str,
                    asynchronous: bool,
                    inputs: Vec<model::Type>,
                    output,
                    at| {
        model::Definition::new(
            id.clone(),
            path(&["fixture", name]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    asynchronous,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    inputs.into_boxed_slice(),
                    output,
                ),
                generics: generics(),
            },
            span(at, at + 10),
            model::Origin::Source,
        )
    };
    let rgb_parameter = |index: u32| model::Type::Parameter {
        owner: rgb.clone(),
        index,
    };
    let rgb_generics = model::Generics::new(
        Box::from([
            model::Parameter::new(
                rgb.clone(),
                0,
                "S".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Present(of(&srgb, Vec::new())),
                },
            ),
            model::Parameter::new(
                rgb.clone(),
                1,
                "T".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Present(primitive("f32")),
                },
            ),
        ]),
        Box::default(),
    );
    let listed = of(
        &result,
        vec![
            model::Type::Tuple(Box::from([
                of(&listing, Vec::new()),
                of(&vec, vec![of(&entry, Vec::new())]),
            ])),
            of(&listing, Vec::new()),
        ],
    );
    let mut definitions = vec![
        sysroot(&option, &["core", "option", "Option"], "enum", 700),
        sysroot(&result, &["core", "result", "Result"], "enum", 711),
        sysroot(&vec, &["alloc", "vec", "Vec"], "struct", 722),
        sysroot(&phantom, &["core", "marker", "PhantomData"], "struct", 733),
        sysroot(&future, &["core", "future", "Future"], "trait", 744),
        sysroot(
            &output,
            &["core", "future", "Future", "Output"],
            "associated-type",
            755,
        ),
        unit_struct(&srgb, "Srgb", 766),
        model::Definition::new(
            rgb.clone(),
            path(&["fixture", "Rgb"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::from([
                        model::Field::new(
                            "red".into(),
                            0,
                            model::Visibility::Public,
                            rgb_parameter(1),
                            span(777, 780),
                        ),
                        model::Field::new(
                            "standard".into(),
                            1,
                            model::Visibility::Public,
                            of(&phantom, vec![rgb_parameter(0)]),
                            span(781, 790),
                        ),
                    ]),
                    true,
                    false,
                ),
                generics: rgb_generics,
            },
            span(777, 799),
            model::Origin::Source,
        ),
        function(
            &inside,
            "inside",
            false,
            vec![
                shared(point()),
                shared(model::Type::Slice(Box::new(point()))),
            ],
            of(&option, vec![primitive("usize")]),
            800,
        ),
        function(
            &checksum,
            "checksum",
            false,
            vec![shared(model::Type::Slice(Box::new(primitive("u8"))))],
            primitive("u64"),
            811,
        ),
        unit_struct(&listing, "Listing", 822),
        unit_struct(&entry, "Entry", 833),
        // `Pair<T> { pub first: T }`: a parameter without a default leaves
        // the struct unconstrained until a use names its argument.
        model::Definition::new(
            pair.clone(),
            path(&["fixture", "Pair"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(
                    model::FieldForm::Record,
                    Box::from([model::Field::new(
                        "first".into(),
                        0,
                        model::Visibility::Public,
                        model::Type::Parameter {
                            owner: pair.clone(),
                            index: 0,
                        },
                        span(855, 860),
                    )]),
                    true,
                    false,
                ),
                generics: type_generics(&pair, 0),
            },
            span(855, 866),
            model::Origin::Source,
        ),
        function(
            &list,
            "list",
            true,
            Vec::new(),
            model::Type::ImplTrait {
                id: opaque,
                bounds: Box::from([
                    model::Predicate::Bound {
                        ty: model::Type::Tuple(Box::default()),
                        bound: model::Bound::Trait {
                            trait_id: future.clone(),
                            arguments: Box::default(),
                            polarity: model::Polarity::Positive,
                            binders: Box::default(),
                        },
                    },
                    model::Predicate::ProjectionEquality {
                        projection: model::Type::Projection {
                            trait_id: future.clone(),
                            associated: output.clone(),
                            arguments: Box::default(),
                        },
                        ty: listed,
                    },
                ]),
                captures: Box::default(),
            },
            844,
        ),
        sysroot(&straw, &["sipper", "Straw"], "trait", 870),
        // `fn download() -> impl Straw<(), i64, i64>`, as iced's examples
        // give their own sippers (#561).
        function(
            &download,
            "download",
            false,
            Vec::new(),
            model::Type::ImplTrait {
                id: sipped,
                bounds: Box::from([model::Predicate::Bound {
                    ty: model::Type::Tuple(Box::default()),
                    bound: model::Bound::Trait {
                        trait_id: straw.clone(),
                        arguments: Box::from([
                            model::Argument::Type(model::Type::Tuple(Box::default())),
                            model::Argument::Type(primitive("i64")),
                            model::Argument::Type(primitive("i64")),
                        ]),
                        polarity: model::Polarity::Positive,
                        binders: Box::default(),
                    },
                }]),
                captures: Box::default(),
            },
            881,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let export = |name: &str, id: &identity::Definition, at: u32| {
        ledger::Path::Imported(ledger::Export::new(
            identity::Export::new(
                "fixture".into(),
                Box::from([Box::<str>::from(name)]),
                id.namespace(),
            ),
            id.clone(),
            Box::default(),
            Box::default(),
            span(at, at + 1),
        ))
    };
    let exports = vec![
        export("Srgb", &srgb, 900),
        export("Rgb", &rgb, 902),
        export("inside", &inside, 904),
        export("checksum", &checksum, 906),
        export("Listing", &listing, 908),
        export("Entry", &entry, 910),
        export("list", &list, 912),
        export("Pair", &pair, 914),
        export("download", &download, 916),
    ];
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        exports,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("native shapes fixture seals")
}

/// Return the generic free function from the family fixture as an installable
/// facade, without the classifier-only primitive receiver method.
pub fn representability_generic() -> api::Graph {
    let graph = representability_families();
    let generic = definition("12", identity::Namespace::Value);
    let mut allocation = api::Account::new();
    api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        graph
            .definitions()
            .filter(|definition| definition.id() == &generic)
            .cloned()
            .collect(),
        graph
            .exports()
            .filter(|export| export.key().path().eq(["family_2"]))
            .cloned()
            .collect(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("generic free-function fixture seals")
}

/// Return a trait `Shape` that declares the associated function `area`
/// and the associated type `Out`, with the trait's identity: what a
/// trait header lists as the trait's methods (D1190).
pub fn trait_methods() -> (api::Graph, identity::Definition) {
    let shape = definition("methods-shape", identity::Namespace::Type);
    let area = definition("methods-area", identity::Namespace::Value);
    let out = definition("methods-out", identity::Namespace::Type);
    let mut definitions = vec![
        model::Definition::new(
            shape.clone(),
            path(&["fixture", "Shape"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Trait {
                unsafe_trait: false,
                auto_trait: false,
                supertraits: Box::default(),
                associated: Box::from([area.clone(), out.clone()]),
                provided: Box::default(),
                generics: generics(),
                visible_path: Box::default(),
                elaborated: Box::default(),
            },
            span(0, 1),
            model::Origin::Source,
        ),
        model::Definition::new(
            area,
            path(&["fixture", "Shape", "area"]),
            model::Owner::Definition(shape.clone()),
            model::Visibility::Public,
            model::Kind::Function {
                signature: model::Signature::new(
                    model::Safety::Safe,
                    false,
                    false,
                    "\"Rust\"".into(),
                    false,
                    Box::default(),
                    model::Receiver::None,
                    Box::default(),
                    model::Type::Primitive("i64".into()),
                ),
                generics: generics(),
            },
            span(2, 3),
            model::Origin::Source,
        ),
        model::Definition::new(
            out,
            path(&["fixture", "Shape", "Out"]),
            model::Owner::Definition(shape.clone()),
            model::Visibility::Public,
            model::Kind::AssociatedType {
                bounds: Box::default(),
                default: model::Default::Absent,
                generics: generics(),
            },
            span(4, 5),
            model::Origin::Source,
        ),
    ];
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let mut allocation = api::Account::new();
    let graph = api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("trait methods fixture seals");
    (graph, shape)
}

/// `trait_methods`' crate trait `Shape` beside std's `Box`, and `Box<dyn
/// Shape + 'a>` at an early lifetime, as iced_core's
/// `overlay::Element::new` takes a `Box<dyn Overlay<..> + 'a>`.
#[cfg(test)]
pub(crate) fn boxed_shape() -> (api::Graph, model::Type) {
    let (graph, shape) = trait_methods();
    let boxed = sysroot_definition("boxed-shape-box", identity::Namespace::Type, "alloc");
    let mut definitions = graph.definitions().cloned().collect::<Vec<_>>();
    definitions.push(model::Definition::new(
        boxed.clone(),
        path(&["alloc", "boxed", "Box"]),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Sysroot {
            compiler_kind: "struct".into(),
            visible_path: Box::default(),
        },
        span(10, 15),
        model::Origin::Source,
    ));
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    let graph = rebuilt(&graph, definitions, Vec::new(), Vec::new());
    let object = model::Type::TraitObject {
        bounds: Box::from([model::ObjectBound::Trait(model::Bound::Trait {
            trait_id: shape.clone(),
            arguments: Box::default(),
            polarity: model::Polarity::Positive,
            binders: Box::default(),
        })]),
        lifetime: model::Lifetime::Early {
            owner: shape,
            index: 0,
        },
    };
    let ty = model::Type::Definition {
        id: boxed,
        arguments: Box::from([model::Argument::Type(object)]),
    };
    (graph, ty)
}

/// Return a trait `Shape` with an associated type `Out` and `count` unit
/// structs `S0`.. each implementing it with `type Out = u8`, as a crate's
/// trait implemented for many of its types is, with the trait's and its
/// associated type's identities.
pub fn projected_implementations(
    count: u32,
) -> (api::Graph, identity::Definition, identity::Definition) {
    let shape = definition("shape", identity::Namespace::Type);
    let out = definition("shape-out", identity::Namespace::Type);
    let associated_type = |id: &identity::Definition, owner, display: &[&str], default, at| {
        model::Definition::new(
            id.clone(),
            path(display),
            owner,
            model::Visibility::Public,
            model::Kind::AssociatedType {
                bounds: Box::default(),
                default,
                generics: generics(),
            },
            span(at, at + 1),
            model::Origin::Source,
        )
    };
    let mut definitions = vec![
        model::Definition::new(
            shape.clone(),
            path(&["fixture", "Shape"]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Trait {
                unsafe_trait: false,
                auto_trait: false,
                supertraits: Box::default(),
                associated: Box::from([out.clone()]),
                provided: Box::default(),
                generics: generics(),
                visible_path: Box::default(),
                elaborated: Box::default(),
            },
            span(0, 1),
            model::Origin::Source,
        ),
        associated_type(
            &out,
            model::Owner::Definition(shape.clone()),
            &["fixture", "Shape", "Out"],
            model::Default::Absent,
            2,
        ),
    ];
    let mut implementations = Vec::new();
    for index in 0..count {
        let name = format!("S{index}");
        let ty = definition(&format!("s{index}"), identity::Namespace::Type);
        let implementation = definition(&format!("s{index}-shape"), identity::Namespace::Type);
        let value = definition(&format!("s{index}-out"), identity::Namespace::Type);
        let at = 10 + index * 10;
        definitions.push(model::Definition::new(
            ty.clone(),
            path(&["fixture", &name]),
            model::Owner::Free,
            model::Visibility::Public,
            model::Kind::Struct {
                fields: model::FieldSet::new(model::FieldForm::Unit, Box::default(), true, false),
                generics: generics(),
            },
            span(at, at + 1),
            model::Origin::Source,
        ));
        definitions.push(associated_type(
            &value,
            model::Owner::Implementation(implementation.clone()),
            &["fixture", &name, "Out"],
            model::Default::Present(model::Type::Primitive("u8".into())),
            at + 2,
        ));
        let self_type = model::Type::Definition {
            id: ty.clone(),
            arguments: Box::default(),
        };
        implementations.push(model::Implementation::new(
            format!("fixture-{name}-shape").into_boxed_str(),
            implementation,
            Box::from([ty, shape.clone()]),
            model::Trait::Trait {
                id: shape.clone(),
                arguments: Box::from([model::Argument::Type(self_type.clone())]),
            },
            self_type,
            model::Safety::Safe,
            model::Polarity::Positive,
            false,
            false,
            generics(),
            Box::from([value]),
            span(at + 4, at + 5),
            model::Origin::Source,
        ));
    }
    definitions.sort_by(|left, right| left.id().cmp(right.id()));
    implementations.sort_by(|left, right| left.id().cmp(right.id()));
    let mut allocation = api::Account::new();
    let graph = api::Graph::seal(
        &api::Context::fixture(),
        Vec::new(),
        definitions,
        Vec::new(),
        implementations,
        Vec::new(),
        Vec::new(),
        &mut allocation,
    )
    .expect("projected implementations fixture seals");
    (graph, shape, out)
}

fn function(
    id: identity::Definition,
    safety: model::Safety,
    input: model::Type,
) -> model::Definition {
    model::Definition::new(
        id,
        Box::from([Box::<str>::from("fixture"), Box::<str>::from("call")]),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Function {
            signature: model::Signature::new(
                safety,
                false,
                false,
                "\"Rust\"".into(),
                false,
                Box::default(),
                model::Receiver::None,
                Box::from([input]),
                model::Type::Primitive("bool".into()),
            ),
            generics: generics(),
        },
        span(60, 78),
        model::Origin::Source,
    )
}

fn function_definition(
    id: identity::Definition,
    display_path: &[&str],
    output: model::Type,
    source: model::Span,
) -> model::Definition {
    model::Definition::new(
        id,
        path(display_path),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Function {
            signature: model::Signature::new(
                model::Safety::Safe,
                false,
                false,
                "\"Rust\"".into(),
                false,
                Box::default(),
                model::Receiver::None,
                Box::default(),
                output,
            ),
            generics: generics(),
        },
        source,
        model::Origin::Source,
    )
}

fn text_operation_definition(
    id: identity::Definition,
    text: &identity::Definition,
) -> model::Definition {
    let lifetime = model::Lifetime::Early {
        owner: id.clone(),
        index: 0,
    };
    let parameter = |index| model::Type::Parameter {
        owner: id.clone(),
        index,
    };
    let trait_predicate =
        |parameter: u32, hash: &str, arguments: Box<[model::Argument]>| model::Predicate::Bound {
            ty: model::Type::Parameter {
                owner: id.clone(),
                index: parameter,
            },
            bound: model::Bound::Trait {
                trait_id: package_definition(
                    "iced_core",
                    hash,
                    identity::Namespace::Type,
                    ICED_SOURCE,
                ),
                arguments,
                polarity: model::Polarity::Positive,
                binders: Box::default(),
            },
        };
    let generics = model::Generics::new(
        Box::from([
            model::Parameter::new(
                id.clone(),
                0,
                "'a".into(),
                model::ParameterKind::Lifetime {
                    bounds: Box::default(),
                },
            ),
            model::Parameter::new(
                id.clone(),
                1,
                "Theme".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            ),
            model::Parameter::new(
                id.clone(),
                2,
                "impl IntoFragment<'a>".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            ),
        ]),
        Box::from([
            trait_predicate(1, "53", Box::default()),
            trait_predicate(
                2,
                "55",
                Box::from([model::Argument::Lifetime(lifetime.clone())]),
            ),
            model::Predicate::TypeOutlives {
                ty: parameter(1),
                lifetime: lifetime.clone(),
            },
        ]),
    );
    model::Definition::new(
        id.clone(),
        path(&["iced_widget", "helpers", "text"]),
        model::Owner::Free,
        model::Visibility::Public,
        model::Kind::Function {
            signature: model::Signature::new(
                model::Safety::Safe,
                false,
                false,
                "\"Rust\"".into(),
                false,
                Box::default(),
                model::Receiver::None,
                Box::from([parameter(2)]),
                model::Type::Definition {
                    id: text.clone(),
                    arguments: Box::from([
                        model::Argument::Lifetime(lifetime),
                        model::Argument::Type(parameter(1)),
                    ]),
                },
            ),
            generics,
        },
        span(335, 336),
        model::Origin::Source,
    )
}

fn definition(hash: &str, namespace: identity::Namespace) -> identity::Definition {
    package_definition("fixture", hash, namespace, "path+file:///fixture")
}

fn package_definition(
    package: &str,
    hash: &str,
    namespace: identity::Namespace,
    source: &str,
) -> identity::Definition {
    let version = if source == ICED_SOURCE {
        "0.15.0-dev"
    } else {
        "0.1.0"
    };
    identity::Definition::new(
        identity::Unit::new(
            identity::Authority::Cargo(identity::Package::new(
                format!("{source}#{package}@{version}").into_boxed_str(),
                package.into(),
                version.into(),
                source.into(),
            )),
            "fixture-target".into(),
            "lib".into(),
            package.replace('-', "_").into_boxed_str(),
            identity::Compilation::Target,
            Box::default(),
            "0000000000000001".into(),
        ),
        hash.into(),
        namespace,
    )
}

/// A definition of the crate `package` whose unit has the stable crate id
/// `stable_crate_id`, apart from [`definition`]'s.
#[cfg(test)]
fn unit_definition(
    package: &str,
    stable_crate_id: &str,
    hash: &str,
    namespace: identity::Namespace,
) -> identity::Definition {
    let source = format!("path+file:///{package}");
    identity::Definition::new(
        identity::Unit::new(
            identity::Authority::Cargo(identity::Package::new(
                format!("{source}#{package}@0.1.0").into_boxed_str(),
                package.into(),
                "0.1.0".into(),
                source.into_boxed_str(),
            )),
            "fixture-target".into(),
            "lib".into(),
            package.into(),
            identity::Compilation::Target,
            Box::default(),
            stable_crate_id.into(),
        ),
        hash.into(),
        namespace,
    )
}

fn sysroot_definition(
    hash: &str,
    namespace: identity::Namespace,
    crate_name: &str,
) -> identity::Definition {
    identity::Definition::new(
        identity::Unit::new(
            identity::Authority::Sysroot(identity::Sysroot::new(
                "9e091e6fd37c34b05f1bc4099a208921b4bb11ba".into(),
                "aarch64-apple-darwin".into(),
                crate_name.into(),
                "0000000000000002".into(),
            )),
            "aarch64-apple-darwin".into(),
            "lib".into(),
            crate_name.into(),
            identity::Compilation::Target,
            Box::default(),
            "0000000000000002".into(),
        ),
        hash.into(),
        namespace,
    )
}

fn generics() -> model::Generics {
    model::Generics::new(Box::default(), Box::default())
}

fn type_generics(owner: &identity::Definition, index: u32) -> model::Generics {
    model::Generics::new(
        Box::from([model::Parameter::new(
            owner.clone(),
            index,
            "T".into(),
            model::ParameterKind::Type {
                bounds: Box::default(),
                default: model::Default::Absent,
            },
        )]),
        Box::default(),
    )
}

fn element_generics(owner: &identity::Definition) -> model::Generics {
    model::Generics::new(
        Box::from([
            model::Parameter::new(
                owner.clone(),
                0,
                "'a".into(),
                model::ParameterKind::Lifetime {
                    bounds: Box::default(),
                },
            ),
            model::Parameter::new(
                owner.clone(),
                1,
                "Message".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            ),
            model::Parameter::new(
                owner.clone(),
                2,
                "Theme".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            ),
            model::Parameter::new(
                owner.clone(),
                3,
                "Renderer".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            ),
        ]),
        Box::default(),
    )
}

fn element_arguments(owner: &identity::Definition, misordered: bool) -> Box<[model::Argument]> {
    let mut arguments = vec![
        model::Argument::Lifetime(model::Lifetime::Early {
            owner: owner.clone(),
            index: 0,
        }),
        model::Argument::Type(model::Type::Parameter {
            owner: owner.clone(),
            index: 1,
        }),
        model::Argument::Type(model::Type::Parameter {
            owner: owner.clone(),
            index: 2,
        }),
        model::Argument::Type(model::Type::Parameter {
            owner: owner.clone(),
            index: 3,
        }),
    ];
    if misordered {
        arguments.swap(1, 2);
    }
    arguments.into_boxed_slice()
}

fn text_generics(owner: &identity::Definition) -> model::Generics {
    model::Generics::new(
        Box::from([
            model::Parameter::new(
                owner.clone(),
                0,
                "'a".into(),
                model::ParameterKind::Lifetime {
                    bounds: Box::default(),
                },
            ),
            model::Parameter::new(
                owner.clone(),
                1,
                "Theme".into(),
                model::ParameterKind::Type {
                    bounds: Box::default(),
                    default: model::Default::Absent,
                },
            ),
        ]),
        Box::default(),
    )
}

fn text_arguments(owner: &identity::Definition) -> Box<[model::Argument]> {
    Box::from([
        model::Argument::Lifetime(model::Lifetime::Early {
            owner: owner.clone(),
            index: 0,
        }),
        model::Argument::Type(model::Type::Parameter {
            owner: owner.clone(),
            index: 1,
        }),
    ])
}

fn span(start: u32, end: u32) -> model::Span {
    model::Span::new("fixture/src/lib.rs".into(), start, end, 1, start, 1, end)
}

fn path(segments: &[&str]) -> Box<[Box<str>]> {
    segments
        .iter()
        .map(|segment| Box::<str>::from(*segment))
        .collect::<Vec<_>>()
        .into_boxed_slice()
}
