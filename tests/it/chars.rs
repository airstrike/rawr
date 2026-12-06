use rawr::package::Compiler;
use rawr_runtime::Engine;

#[test]
fn test_chars() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<char>("'y'").unwrap(), 'y');
    assert_eq!(Compiler::new(&engine).eval::<char>(r"'\''").unwrap(), '\'');
    assert_eq!(Compiler::new(&engine).eval::<char>(r#"'"'"#).unwrap(), '"');
    assert_eq!(Compiler::new(&engine).eval::<char>(r"'\u{2764}'").unwrap(), '❤');
    assert_eq!(Compiler::new(&engine).eval::<char>(r"'\u{e901}'").unwrap(), '\u{e901}');
    assert_eq!(Compiler::new(&engine).eval::<String>(r#""a\u{1F600}b""#).unwrap(), "a\u{1F600}b");
    let _ = Compiler::new(&engine).eval::<char>(r"'\u{}'").unwrap_err();
    let _ = Compiler::new(&engine).eval::<char>(r"'\u{1234567}'").unwrap_err();

    assert_eq!(Compiler::new(&engine).eval::<char>(r#"let x = "hello"; x.chars().nth(2).unwrap()"#).unwrap(), 'l');
    assert_eq!(
        Compiler::new(&engine)
            .eval::<String>(r#"let mut y: Vec<char> = "hello".chars().collect(); y[2] = '$'; y.iter().collect::<String>()"#)
            .unwrap(),
        "he$lo"
    );

    let _ = Compiler::new(&engine).eval::<char>(r"'\uhello'").unwrap_err();
    let _ = Compiler::new(&engine).eval::<char>("''").unwrap_err();
}
