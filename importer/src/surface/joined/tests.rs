use super::*;

/// The identity of the test's type or trait numbered `byte`.
fn definition(byte: u8) -> identity::Definition {
    identity::Definition::authenticated([byte; 32])
}

const ELEMENT: u8 = 9;
const TEXT: u8 = 8;
const CATALOG: u8 = 5;
const FROM: u8 = 4;

fn nominal(byte: u8, arguments: impl Into<Box<[convert::Type]>>) -> convert::Type {
    convert::Type::Nominal {
        definition: definition(byte),
        arguments: arguments.into(),
    }
}

/// A marked type of a native root, held as its mirror.
fn mirror(path: &str) -> convert::Type {
    convert::Type::Script {
        path: path.into(),
        arguments: Box::default(),
        holder: convert::Holder::Mirror,
    }
}

/// `impl<M, T: Catalog> From<Text<T>> for Element<M, T>`, as iced's.
fn from_header() -> Header {
    let (m, t) = (convert::Type::Parameter(0), convert::Type::Parameter(1));
    Header::new(
        Goal::new(
            nominal(ELEMENT, [m, t.clone()]),
            definition(FROM),
            Box::new([nominal(TEXT, [t.clone()])]),
        ),
        Box::new([Goal::new(t, definition(CATALOG), Box::default())]),
    )
}

/// `fn from(text: Text<T>) -> Element<M, T>`.
fn from_signature() -> signature::Signature {
    let parameters = ["M", "T"]
        .into_iter()
        .zip(0..)
        .map(|(name, index)| signature::Parameter::new(index, name.into(), signature::Kind::Type))
        .collect();
    signature::Signature::new(
        parameters,
        Box::new([nominal(TEXT, [convert::Type::Parameter(1)])]),
        nominal(
            ELEMENT,
            [convert::Type::Parameter(0), convert::Type::Parameter(1)],
        ),
    )
}

/// What a start holds of `types`: each, and each type it names.
fn held(types: &[convert::Type]) -> Held {
    let mut held = Held {
        types: BTreeSet::new(),
        by_head: BTreeMap::new(),
        crossing: Vec::new(),
    };
    for ty in types {
        held.insert(ty);
    }
    held
}

/// A graph with no impl of the test's traits, so a bound holds only by
/// what the program carries.
fn graph() -> api::Graph<api::Extracted> {
    crate::test_fixture::graph()
}

/// A start that holds `boxed` at `(Message, Theme, Text<Theme>)`, both
/// mirrors, holds `Element<Message, Theme>` and `Text<Theme>`, so the
/// crate's `From<Text<T>> for Element<M, T>` joins at `(Message, Theme)`
/// once the program's `impl Catalog for Theme` the build carries proves
/// its bound.
#[test]
fn a_member_whose_header_the_start_holds_joins_at_the_mirror_instance() {
    let message = mirror("palette::home::Message");
    let theme = mirror("palette::theme::Theme");
    let held = held(&[
        nominal(TEXT, [theme.clone()]),
        nominal(ELEMENT, [message.clone(), theme.clone()]),
    ]);
    let graph = graph();
    let mut impls = Impls::new(&graph);
    impls.carry(Goal::new(
        theme.clone(),
        definition(CATALOG),
        Box::default(),
    ));
    assert_eq!(
        joined(&from_header(), &from_signature(), &[], &held, &impls),
        vec![Box::from([message, theme])]
    );
}

/// The same member at a theme the program carries no `Catalog` impl for
/// is not written: its bound is never left to rustc.
#[test]
fn a_member_whose_bound_fails_is_not_written() {
    let message = mirror("palette::home::Message");
    let theme = mirror("palette::theme::Theme");
    let held = held(&[
        nominal(TEXT, [theme.clone()]),
        nominal(ELEMENT, [message, theme]),
    ]);
    let graph = graph();
    let impls = Impls::new(&graph);
    assert!(joined(&from_header(), &from_signature(), &[], &held, &impls).is_empty());
}

/// A member whose header names a type the start doesn't hold at the
/// instance, as `Text` at another theme, does not join.
#[test]
fn a_member_whose_header_type_is_not_held_does_not_join() {
    let message = mirror("palette::home::Message");
    let theme = mirror("palette::theme::Theme");
    let other = mirror("palette::theme::Other");
    let held = held(&[
        nominal(TEXT, [other.clone()]),
        nominal(ELEMENT, [message, theme.clone()]),
    ]);
    let graph = graph();
    let mut impls = Impls::new(&graph);
    impls.carry(Goal::new(theme, definition(CATALOG), Box::default()));
    impls.carry(Goal::new(other, definition(CATALOG), Box::default()));
    assert!(joined(&from_header(), &from_signature(), &[], &held, &impls).is_empty());
}

/// A program impl for a type held as the class proves nothing: the class
/// implements no crate trait (D1156.2).
#[test]
fn a_carried_impl_for_the_class_proves_no_bound() {
    let class = convert::Type::Script {
        path: "palette::Message".into(),
        arguments: Box::default(),
        holder: convert::Holder::Proxy,
    };
    let graph = graph();
    let mut impls = Impls::new(&graph);
    let goal = Goal::new(class, definition(CATALOG), Box::default());
    impls.carry(goal.clone());
    assert!(!impls.holds(&goal));
}
