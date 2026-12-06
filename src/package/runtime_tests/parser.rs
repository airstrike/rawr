//! The parser's tests that compile their program.

use rawr_runtime::{Engine, ImmutableString};

#[test]
fn ordinary_scripts_and_new_function_remain_unchanged() {
    let engine = Engine::new();
    let ast = crate::package::Compiler::new(&engine)
        .compile("fn new() -> i64 { 40 + 2 } new()")
        .unwrap();

    assert_eq!(engine.eval_ast::<i64>(&ast).unwrap(), 42);
    assert_eq!(
        crate::package::Compiler::new(&engine)
            .eval::<char>("'a'")
            .unwrap(),
        'a'
    );
}

#[test]
fn backtick_strings_are_rusts_unknown_token() {
    let source = "let y = 1;\nlet greeting = `hello ${y}`;\nstruct Marker {}\n";
    let error = crate::package::Compiler::new(&Engine::new())
        .compile(source)
        .unwrap_err();
    assert!(
        error.to_string().contains("unknown start of token: `"),
        "{error}"
    );
}

/// Item syntax inside a literal or a comment is no item: the compiled
/// program reads the literal back as written.
#[test]
fn item_syntax_inside_literals_and_comments_compiles_as_written() {
    let engine = Engine::new();
    let source = r##"
let quoted = "struct Fake {}";
let character = '}';
let raw = r#"enum Fake {}"#;
// pub fn fake() {}
/* impl Fake { fn fake(&self) {} } */
struct Real {}
quoted
"##;
    let ast = crate::package::Compiler::new(&engine)
        .compile(source)
        .unwrap();
    assert_eq!(
        engine.eval_ast::<ImmutableString>(&ast).unwrap(),
        "struct Fake {}"
    );
}
