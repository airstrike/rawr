use rawr::package::Compiler;
use rawr_runtime::{Engine, INT};

#[test]
fn test_comments() {
    let engine = Engine::new();

    assert_eq!(Compiler::new(&engine).eval::<INT>("let x = 42; x // I am a single line comment, yay!").unwrap(), 42);

    assert_eq!(
        Compiler::new(&engine)
            .eval::<INT>(
                "
                    let /* I am a
                        multi-line
                            comment, yay!
                        */ x = 42; x
                "
            )
            .unwrap(),
        42
    );

    Compiler::new(&engine).run("/* Hello world */").unwrap();

    let _ = Compiler::new(&engine).run(" /**\n\u{1680}  */");

    let _ = Compiler::new(&engine).compile("fn/*").unwrap_err();
}

#[cfg(feature = "metadata")]
#[test]
fn test_comments_doc() {
    let engine = Engine::new();

    Compiler::new(&engine)
        .compile(
            "
                ///////////////
                let x = 42;

                /***************/
                let x = 42;
            ",
        )
        .unwrap();
}
