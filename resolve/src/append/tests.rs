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
