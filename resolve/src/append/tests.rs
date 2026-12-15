use super::Fragment;
use crate::item::{Kind, Lowering, Shell};
use crate::{resolve, Program};
use rawr_runtime::{host, Engine};

/// The program of `text`, one unit at the root.
fn program(text: &str) -> Program {
    resolve(
        Engine::new().parse_unit(text).unwrap(),
        &host::Registry::new(),
    )
    .unwrap()
}

/// The item of `program` named `name`, as its unit's resolution left it,
/// before the functions pass.
fn unresolved(program: &Program, name: &str) -> Shell {
    let mut shell = program
        .items()
        .iter()
        .find(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
        .unwrap()
        .clone();
    if let Kind::Function(function) = &mut shell.kind {
        function.body.lowering = Lowering::Unavailable;
    }
    shell
}

#[test]
fn an_appended_function_takes_the_next_id_and_the_functions_pass() {
    let mut appended = program("pub fn work() -> i64 { 40 + 2 }");
    let fragment = unresolved(&program("pub fn more<T>(value: T) -> T { value }"), "more");
    let Ok(at) = appended.append(vec![Fragment::of(fragment)]) else {
        panic!("a function joins");
    };
    assert_eq!(at, [1]);
    let shell = &appended.items()[1];
    assert_eq!(shell.key.as_ref().unwrap().name(), "more");
    assert!(shell.id.index() > appended.items()[0].id.index());
    let Kind::Function(function) = &shell.kind else {
        panic!("the fragment is a function");
    };
    assert_eq!(function.body.lowering, Lowering::NominalFunction);
}

#[test]
fn a_type_never_joins_and_a_refusal_publishes_nothing() {
    let mut appended = program("pub fn work() -> i64 { 40 + 2 }");
    let fragments = program("pub fn more() -> i64 { 1 } pub struct Kept;");
    let refused = appended.append(vec![
        Fragment::of(unresolved(&fragments, "more")),
        Fragment::of(unresolved(&fragments, "Kept")),
    ]);
    assert!(refused.is_err());
    assert_eq!(
        appended.item_count(),
        1,
        "the function before it joins neither"
    );
}

#[test]
fn a_function_whose_key_the_program_holds_is_refused() {
    let mut appended = program("pub fn work() -> i64 { 40 + 2 }");
    let again = unresolved(&appended, "work");
    assert!(appended.append(vec![Fragment::of(again)]).is_err());
    assert_eq!(appended.item_count(), 1);
}

/// The impls of `program` for its type named `owner`, as its resolution
/// left them.
fn impls_of(program: &Program, owner: &str) -> Vec<Shell> {
    program
        .items()
        .iter()
        .filter(|shell| {
            matches!(&shell.kind, Kind::Impl(implementation)
                if matches!(&implementation.owner, rawr_runtime::resolved::Type::Path(path)
                    if path.name.as_str() == owner))
        })
        .cloned()
        .collect()
}

/// The declaration of `program`'s type named `name`, as its resolution
/// declared it.
fn declaration(program: &Program, name: &str) -> rawr_runtime::type_def::Declaration {
    let definition = program
        .types
        .iter()
        .find(|definition| definition.name() == name)
        .unwrap();
    rawr_runtime::type_def::Declaration::new(
        definition.id(),
        definition.item(),
        definition.key().clone(),
        definition.name().into(),
        rawr_runtime::Span::NONE,
        definition.kind(),
    )
}

/// The piece of `program`'s type `name` and its impls, with `functions`,
/// admitted into `appended` as a piece's batch (D1186 (d)).
fn admit_type(
    appended: &mut Program,
    program: &Program,
    name: &str,
    functions: &[&str],
) -> Result<Vec<usize>, crate::LocatedError> {
    let fragments = std::iter::once(unresolved(program, name))
        .chain(impls_of(program, name))
        .chain(
            functions
                .iter()
                .map(|function| unresolved(program, function)),
        )
        .map(Fragment::of)
        .collect();
    appended.admit(
        fragments,
        Some(super::Admitting {
            source: rawr_runtime::program::source::Id::ROOT,
            declarations: vec![declaration(program, name)],
            host: &host::Registry::new(),
        }),
    )
}

/// A first-used type joins with its inherent and trait impls in one batch
/// (D1186 (d)): it is defined, its methods number past the program's, its
/// impls' functions lower to them, and the program's own methods and
/// their trait's impl for its type are as they were.
#[test]
fn a_type_joins_with_its_impls_and_its_methods_number_past_the_program_s() {
    let held = "pub trait Show { fn show(&self) -> i64; }\n\
                pub struct Held;\n\
                impl Show for Held { fn show(&self) -> i64 { 1 } }\n";
    let mut appended = program(&format!("{held}pub fn work() -> i64 {{ Held.show() }}"));
    let methods = appended.methods.clone();
    let types = appended.types.len();
    let pieces = program(&format!(
        "{held}pub struct Kept {{ value: i64 }}\n\
         impl Kept {{ pub fn get(&self) -> i64 {{ self.value }} }}\n\
         impl Show for Kept {{ fn show(&self) -> i64 {{ self.get() }} }}\n\
         pub fn make() -> Kept {{ Kept {{ value: 2 }} }}"
    ));
    let at = admit_type(&mut appended, &pieces, "Kept", &["make"])
        .unwrap_or_else(|error| panic!("the type joins with its impls: {}", error.into_error()));
    assert_eq!(at.len(), 4, "the struct, its two impls and `make`");
    assert_eq!(appended.types.len(), types + 1);
    assert_eq!(
        &appended.methods[..methods.len()],
        &methods[..],
        "the program's methods are as they were"
    );
    let added = &appended.methods[methods.len()..];
    assert_eq!(added.len(), 2, "`get` and `Show::show` of `Kept`");
    for (offset, method) in added.iter().enumerate() {
        assert_eq!(method.id().index(), methods.len() + offset);
        assert!(
            !methods.iter().any(|held| held.key() == method.key()),
            "a new method answers no earlier lookup: {:?}",
            method.key()
        );
    }
    for &index in &at {
        if let Kind::Impl(implementation) = &appended.items()[index].kind {
            for function in implementation.functions.iter() {
                assert!(
                    matches!(function.body.lowering, Lowering::NominalMethod(id)
                        if id.index() >= methods.len()),
                    "an impl's function lowers to its new method"
                );
            }
        }
    }
}

/// An impl for a type the program holds would change what its lookups
/// find, as a new inherent member of `Held` would, so its batch is
/// refused and publishes nothing (D1187.4).
#[test]
fn an_impl_for_a_type_the_program_holds_is_refused() {
    let held = "pub struct Held;\nimpl Held { pub fn one(&self) -> i64 { 1 } }\n";
    let mut appended = program(&format!("{held}pub fn work() -> i64 {{ Held.one() }}"));
    let items = appended.item_count();
    let types = appended.types.len();
    let methods = appended.methods.len();
    let pieces = program(&format!(
        "{held}pub struct Kept;\nimpl Held {{ pub fn two(&self) -> i64 {{ 2 }} }}\n"
    ));
    let fragments = std::iter::once(unresolved(&pieces, "Kept"))
        .chain(impls_of(&pieces, "Held").into_iter().filter(|shell| {
            matches!(&shell.kind, Kind::Impl(implementation)
                    if implementation.functions.iter().any(|function| function.name.text == "two"))
        }))
        .map(Fragment::of)
        .collect();
    let refused = appended.admit(
        fragments,
        Some(super::Admitting {
            source: rawr_runtime::program::source::Id::ROOT,
            declarations: vec![declaration(&pieces, "Kept")],
            host: &host::Registry::new(),
        }),
    );
    let Err(refused) = refused else {
        panic!("an impl for a held type is refused");
    };
    let said = refused.into_error().to_string();
    assert!(said.contains("an impl for a type"), "{said}");
    assert_eq!(appended.item_count(), items);
    assert_eq!(appended.types.len(), types);
    assert_eq!(appended.methods.len(), methods);
}

/// A blanket impl would answer every type's lookups, the program's
/// included, so its batch is refused (D1187.4).
#[test]
fn a_blanket_impl_is_refused() {
    let shown = "pub trait Show { fn show(&self) -> i64; }\n";
    let mut appended = program(&format!("{shown}pub fn work() -> i64 {{ 1 }}"));
    let items = appended.item_count();
    let pieces = program(&format!(
        "{shown}pub struct Kept;\nimpl<T> Show for T {{ fn show(&self) -> i64 {{ 3 }} }}\n"
    ));
    let fragments = std::iter::once(unresolved(&pieces, "Kept"))
        .chain(impls_of(&pieces, "T"))
        .map(Fragment::of)
        .collect::<Vec<_>>();
    assert_eq!(fragments.len(), 2, "the struct and the blanket impl");
    let refused = appended.admit(
        fragments,
        Some(super::Admitting {
            source: rawr_runtime::program::source::Id::ROOT,
            declarations: vec![declaration(&pieces, "Kept")],
            host: &host::Registry::new(),
        }),
    );
    let Err(refused) = refused else {
        panic!("a blanket impl is refused");
    };
    let said = refused.into_error().to_string();
    assert!(said.contains("an impl for a type"), "{said}");
    assert_eq!(appended.item_count(), items);
}

/// `Kept`, a type with an impl of `std::fmt::Write`, which brings std's
/// impl of the trait for `String`.
const WRITTEN: &str = "pub struct Kept;\n\
                       impl std::fmt::Write for Kept {\n    \
                       fn write_str(&mut self, _text: &str) -> std::fmt::Result { Ok(()) }\n}\n";

/// A std trait no earlier item names is one no lookup of the program
/// found, as rustc finds a trait's method only with the trait in scope or
/// through a bound or a path that names it. A batch that first names one
/// joins with std's impls of it, which change no earlier lookup (D1187.4).
#[test]
fn a_std_trait_only_the_batch_names_joins_with_its_std_impls() {
    let mut appended = program("pub fn work() -> i64 { 1 }");
    let builtin = appended.builtin_methods.len();
    let pieces = program(WRITTEN);
    admit_type(&mut appended, &pieces, "Kept", &[])
        .unwrap_or_else(|error| panic!("the trait joins: {}", error.into_error()));
    assert!(appended.std_traits.contains_key("std::fmt::Write"));
    assert!(
        appended.builtin_methods[builtin..]
            .iter()
            .any(|method| method.key().name().ends_with("write_str")),
        "std's impl for `String` joins"
    );
}

/// `appended` with `text`'s `use` and its function `more` admitted as
/// one source, a piece of this compile's when `pieced`.
fn admit_use(appended: &mut Program, text: &str, pieced: bool) {
    let used = program(text);
    let binding = used
        .items()
        .iter()
        .find(|shell| matches!(shell.kind, Kind::Use(_)))
        .unwrap()
        .clone();
    appended
        .admit(
            vec![
                Fragment::of(binding),
                Fragment::of(unresolved(&used, "more")),
            ],
            Some(super::Admitting {
                source: rawr_runtime::program::source::Id::ROOT,
                declarations: Vec::new(),
                host: &host::Registry::new(),
            }),
        )
        .unwrap_or_else(|error| panic!("the use joins: {}", error.into_error()));
    if pieced {
        appended
            .piece_sources
            .insert(rawr_runtime::program::source::Id::ROOT);
    }
}

/// Whether `Kept`'s batch, which brings std's impls of `std::fmt::Write`,
/// is refused for them in `appended`.
fn keeps_std_impls_out(appended: &mut Program) -> bool {
    let items = appended.item_count();
    let pieces = program(WRITTEN);
    match admit_type(appended, &pieces, "Kept", &[]) {
        Ok(_) => false,
        Err(refused) => {
            let said = refused.into_error().to_string();
            assert!(said.contains("std impls"), "{said}");
            assert_eq!(appended.item_count(), items);
            true
        }
    }
}

/// A `use` of the program's own names a std trait the program doesn't
/// declare, and a lookup through it may have found native code, so a
/// batch whose std impls of the trait would join is refused (D1187.4).
#[test]
fn a_std_trait_an_earlier_use_names_keeps_its_std_impls_out() {
    let mut appended = program("pub fn work() -> i64 { 1 }");
    admit_use(
        &mut appended,
        "use std::fmt::Write;\npub fn more() -> i64 { 2 }",
        false,
    );
    assert!(keeps_std_impls_out(&mut appended));
}

/// A `use` an earlier piece of this compile joined with, whose bodies name
/// none of the trait's methods, made no lookup that std's impls of the
/// trait change, so they join with a later batch (D1187.4), as a module of
/// iced_widget joins a function piece and then a type's.
#[test]
fn a_std_trait_an_earlier_piece_imports_and_looks_nothing_up_through_joins() {
    let mut appended = program("pub fn work() -> i64 { 1 }");
    admit_use(
        &mut appended,
        "use std::fmt::Write;\npub fn more() -> i64 { 2 }",
        true,
    );
    assert!(!keeps_std_impls_out(&mut appended));
}

/// An earlier piece whose body calls a method of the std trait it imports
/// may have found native code there, so std's impls of it stay out
/// (D1187.4): by the method's name, and by `write!`, which calls
/// `write_fmt`.
#[test]
fn a_std_trait_an_earlier_piece_looks_up_through_keeps_its_std_impls_out() {
    let called = "use std::fmt::Write;\n\
                  pub fn more() -> String { let mut text = String::new(); \
                  let _ = text.write_str(\"a\"); text }";
    let written = "use std::fmt::Write;\n\
                   pub fn more() -> String { let mut text = String::new(); \
                   let _ = write!(text, \"a\"); text }";
    for text in [called, written] {
        let mut appended = program("pub fn work() -> i64 { 1 }");
        admit_use(&mut appended, text, true);
        assert!(keeps_std_impls_out(&mut appended), "{text}");
    }
}
