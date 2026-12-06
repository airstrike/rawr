use super::*;

/// The identity of the test's type or trait numbered `byte`.
fn definition(byte: u8) -> rawr_identity::Definition {
    rawr_identity::Definition::authenticated([byte; 32])
}

const ELEMENT: u8 = 9;
const TEXT: u8 = 8;
const CATALOG: u8 = 5;
const FROM: u8 = 4;
const WIDGET: u8 = 3;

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
        members: BTreeMap::new(),
        own: BTreeSet::new(),
    };
    for ty in types {
        held.insert(ty);
    }
    held
}

/// A contract with no impl of the test's traits, so a bound holds only by
/// what the program carries.
fn contract() -> crate::Contract<crate::Classified> {
    crate::test_fixture::graph()
        .classify(
            &crate::classify::Policy::standard(),
            &rawr_import_vocabulary::limits::Limits::standard(),
        )
        .expect("fixture graph classifies")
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
    let contract = contract();
    let mut impls = Impls::new(&contract);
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
    let contract = contract();
    let impls = Impls::new(&contract);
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
    let contract = contract();
    let mut impls = Impls::new(&contract);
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
    let contract = contract();
    let mut impls = Impls::new(&contract);
    let goal = Goal::new(class, definition(CATALOG), Box::default());
    impls.carry(goal.clone());
    assert!(!impls.holds(&goal));
}

/// The crates' trait impls are read once for the contract: a second
/// seal's proofs, a save's, index into what the first read.
#[test]
fn a_second_seal_reads_no_trait_impl_again() {
    let contract = contract();
    let goal = Goal::new(
        mirror("palette::theme::Theme"),
        definition(CATALOG),
        Box::default(),
    );
    let before = SCANS.with(std::cell::Cell::get);
    for _ in 0..2 {
        let mut compiler = contract
            .compiler(
                (),
                crate::surface::Snapshot::from_rawr_digest([1; 32]),
                &rawr_import_vocabulary::limits::Limits::standard(),
            )
            .expect("the fixture compiler opens");
        compiler.carry(
            goal.ty.clone(),
            *goal.trait_identity.as_bytes(),
            Box::default(),
        );
        compiler.seal().expect("the fixture demand seals");
        assert!(!Impls::new(&contract).holds(&goal));
    }
    assert_eq!(SCANS.with(std::cell::Cell::get) - before, 1);
}

/// `impl<M, T: Catalog> Widget<M, T> for Text<T>`, whose `M` only the
/// trait names.
fn widget_header() -> Header {
    let (m, t) = (convert::Type::Parameter(0), convert::Type::Parameter(1));
    Header::new(
        Goal::new(
            nominal(TEXT, [t.clone()]),
            definition(WIDGET),
            Box::new([m, t.clone()]),
        ),
        Box::new([Goal::new(t, definition(CATALOG), Box::default())]),
    )
}

/// `fn overlay(&mut self)` of a `Widget<M, T>` impl, and `fn fit<U>` of
/// one with a parameter of its own.
fn member(own: bool) -> signature::Signature {
    let mut names = vec!["M", "T"];
    if own {
        names.push("U");
    }
    let parameters = names
        .into_iter()
        .zip(0..)
        .map(|(name, index)| signature::Parameter::new(index, name.into(), signature::Kind::Type))
        .collect();
    signature::Signature::new(
        parameters,
        Box::new([convert::Type::Borrowed {
            mutable: true,
            ty: Box::new(nominal(TEXT, [convert::Type::Parameter(1)])),
        }]),
        convert::Type::Unit,
    )
}

/// A member of an impl the start holds another member of, as iced's
/// `Widget::overlay` of a `Text` it draws, joins at that member's
/// instance, though only the trait names its message; one with a
/// parameter of its own does not.
#[test]
fn a_sibling_of_a_held_member_joins_at_its_instance() {
    let message = mirror("palette::home::Message");
    let theme = mirror("palette::theme::Theme");
    let contract = contract();
    let mut impls = Impls::new(&contract);
    impls.carry(Goal::new(
        theme.clone(),
        definition(CATALOG),
        Box::default(),
    ));
    let bindings = Bindings::from([
        (0, message.clone()),
        (1, theme.clone()),
        (2, nominal(1, [])),
    ]);
    assert_eq!(
        sibling(&widget_header(), &member(false), &[], &bindings, &impls),
        Some(Box::from([message, theme]))
    );
    assert_eq!(
        sibling(&widget_header(), &member(true), &[], &bindings, &impls),
        None
    );
}

/// An impl's trait reference leads with `Self`, which is left out; a
/// bound's leaves it out already, so its arguments stay, as `T: Catalog`
/// gives none.
#[test]
fn a_trait_reference_s_arguments_are_read_past_self() {
    let ty = |name: &str| model::Type::Primitive(name.into());
    let led = [
        model::Argument::Type(ty("u8")),
        model::Argument::Type(ty("bool")),
    ];
    assert_eq!(past_self(&led, Some(&ty("u8"))), vec![&led[1]]);
    let bare = [model::Argument::Type(ty("bool"))];
    assert_eq!(past_self(&bare, Some(&ty("u8"))), vec![&bare[0]]);
    assert!(past_self(&[], Some(&ty("u8"))).is_empty());
}
