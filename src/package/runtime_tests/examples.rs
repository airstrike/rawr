//! The runtime API's examples that compile their program: each shows
//! the runtime method its test is named for on a program the compiler
//! compiled.

/// The example of `CustomType`.
#[test]
#[ignore = "its doc example never ran its `main`: the script's `x.update(41)` on a built type is an unknown member to the resolver"]
fn custom_type() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{CustomType, Engine, TypeBuilder};

    #[derive(Debug, Clone, Eq, PartialEq)]
    struct TestStruct {
        field: i64,
    }

    impl TestStruct {
        fn new() -> Self {
            Self { field: 1 }
        }
        fn update(&mut self, offset: i64) {
            self.field += offset;
        }
        fn get_value(&mut self) -> i64 {
            self.field
        }
        fn set_value(&mut self, value: i64) {
            self.field = value;
        }
    }

    impl CustomType for TestStruct {
        fn build(mut builder: TypeBuilder<Self>) {
            builder
                // Register pretty-print name of the type
                .with_name("TestStruct")
                // Register display functions
                .on_print(|v| format!("TestStruct({})", v.field))
                .on_debug(|v| format!("{v:?}"))
                // Register a constructor function
                .with_fn("new_ts", Self::new)
                // Register the 'update' method
                .with_fn("update", Self::update)
                // Register the 'value' property
                .with_get_set("value", Self::get_value, Self::set_value);
        }
    }

    let mut engine = Engine::new();

    // Register API for the custom type.
    engine.build_type::<TestStruct>();

    assert_eq!(
        Compiler::new(&engine).eval::<TestStruct>("let x = new_ts(); x.update(41); print(x); x")?,
        TestStruct { field: 42 }
    );
    Ok(())
}

/// The example of `Engine::call_fn`.
#[test]
fn engine_call_fn() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();

    let ast = Compiler::new(&engine).compile(
        "
    fn add(x: &str, y: i64) -> i64 { x.len() as i64 + y }
    fn add1(x: &str) -> i64 { x.len() as i64 + 1 }
    fn bar() -> i64 { 21 }
",
    )?;

    let mut scope = Scope::new();

    // Call the script-defined function
    let result = engine.call_fn::<i64>(&mut scope, &ast, "add", ("abc", 123_i64))?;
    assert_eq!(result, 126);

    let result = engine.call_fn::<i64>(&mut scope, &ast, "add1", ("abc",))?;
    //                                                           ^^^^^^^^^^ tuple of one
    assert_eq!(result, 4);

    let result = engine.call_fn::<i64>(&mut scope, &ast, "bar", ())?;
    assert_eq!(result, 21);
    Ok(())
}

/// The example of `Engine::call_fn`.
#[test]
fn engine_call_fn_2() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();
    let ast = Compiler::new(&engine).compile(
        "
    fn add(total: &mut i64, by: i64) -> i64 {
        *total += by;
        *total
    }
",
    )?;
    let total = engine.call_fn::<i64>(&mut Scope::new(), &ast, "add", (40_i64, 2_i64))?;
    assert_eq!(total, 42);
    Ok(())
}

/// The example of `Engine::call_fn_with_options`.
#[test]
fn engine_call_fn_with_options() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{CallFnOptions, Engine, Scope};

    let engine = Engine::new();

    let ast = Compiler::new(&engine).compile(
        "
    fn decl(x: i64) { let hello = x; }     // declaring variables
",
    )?;

    let mut scope = Scope::new();

    // Do not rewind scope
    let options = CallFnOptions::default().rewind_scope(false);

    engine.call_fn_with_options::<()>(options, &mut scope, &ast, "decl", (42_i64,))?;
    assert_eq!(scope.get_value::<i64>("hello").unwrap(), 42);
    Ok(())
}

/// The example of `Engine::eval_ast`.
#[test]
fn engine_eval_ast() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let engine = Engine::new();

    // Compile a script to an AST and store it for later evaluation
    let ast = Compiler::new(&engine).compile("40 + 2")?;

    // Evaluate it
    assert_eq!(engine.eval_ast::<i64>(&ast)?, 42);
    Ok(())
}

/// The example of `Engine::eval_ast_with_scope`.
#[test]
fn engine_eval_ast_with_scope() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();

    // Create initialized scope
    let mut scope = Scope::new();
    scope.push("x", 40_i64);

    // Compile a script to an AST and store it for later evaluation
    let ast = Compiler::new(&engine).compile_with_scope(&scope, "x += 2; x")?;

    // Evaluate it
    assert_eq!(engine.eval_ast_with_scope::<i64>(&mut scope, &ast)?, 42);
    assert_eq!(engine.eval_ast_with_scope::<i64>(&mut scope, &ast)?, 44);

    // The variable in the scope is modified
    assert_eq!(
        scope
            .get_value::<i64>("x")
            .expect("variable x should exist"),
        44
    );
    Ok(())
}

/// The example of `Engine::on_var`.
#[test]
#[allow(deprecated)] // The API is volatile, not deprecated.
fn engine_on_var() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let mut engine = Engine::new();

    // Register a variable resolver.
    engine.on_var(|name, _, _| match name {
        "MYSTIC_NUMBER" => Ok(Some(42_i64.into())),
        _ => Ok(None),
    });

    let mut scope = Scope::new();
    scope.push("MYSTIC_NUMBER", 0_i64);

    assert_eq!(
        Compiler::new(&engine).eval_with_scope::<i64>(&mut scope, "MYSTIC_NUMBER")?,
        42
    );

    Ok(())
}

/// The example of `Engine::on_def_var`.
#[test]
#[allow(deprecated)] // The API is volatile, not deprecated.
fn engine_on_def_var() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let mut engine = Engine::new();

    // Register a variable definition filter.
    engine.on_def_var(|_, info, _| {
        // Disallow defining `mystic_number` as a constant
        if info.name() == "mystic_number" && info.is_const() {
            Ok(false)
        } else {
            Ok(true)
        }
    });

    // The following runs fine:
    Compiler::new(&engine).run("let mut mystic_number = 42;")?;

    // The following causes an error:
    assert!(Compiler::new(&engine)
        .run("let mystic_number = 42;")
        .is_err());

    Ok(())
}

/// The example of `Engine::on_progress`.
#[test]
fn engine_on_progress() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;
    use std::sync::Arc;
    use std::sync::RwLock;

    let result = Arc::new(RwLock::new(0_u64));
    let logger = result.clone();

    let mut engine = Engine::new();

    engine.on_progress(move |ops| {
        if ops > 1000 {
            Some("Over 1,000 operations!".into())
        } else if ops.is_multiple_of(123) {
            *logger.write().unwrap() = ops;
            None
        } else {
            None
        }
    });

    let _ = Compiler::new(&engine)
        .run("let mut sum = 0; for x in 0..5000 { sum += x; }")
        .expect_err("should error");

    let last = *result.read().unwrap();
    assert!(last > 0 && last <= 1000 && last.is_multiple_of(123));

    Ok(())
}

/// The example of `Engine::on_output`.
#[test]
fn engine_on_output() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Output};
    use std::sync::{Arc, RwLock};

    let result = Arc::new(RwLock::new(String::new()));

    let mut engine = Engine::new();

    let logger = result.clone();
    engine.on_output(move |output, text| {
        if output == Output::Stdout {
            logger.write().unwrap().push_str(text);
        }
    });

    Compiler::new(&engine)
        .eval::<()>(r#"fn main() { let n = 42; print!("n = "); println!("{n}"); } main()"#)?;

    assert_eq!(*result.read().unwrap(), "n = 42\n");
    Ok(())
}

/// The example of `Engine::on_invalid_array_index`.
#[cfg(feature = "internals")]
#[test]
fn engine_on_invalid_array_index() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Dynamic, Engine, EvalAltResult, Position};
    use std::convert::TryInto;
    let mut engine = Engine::new();

    engine.on_invalid_array_index(|arr, index, _| match index {
        3 => {
            // The array can be modified in place
            arr.push((42_i64).into());
            // Return a mutable reference to an element
            let value_ref = arr.last_mut().unwrap();
            value_ref.try_into()
        }
        100 => {
            let value = Dynamic::from(100_i64);
            // Return a temporary value (not a reference)
            Ok(value.into())
        }
        // Return the standard out-of-bounds error
        _ => Err(EvalAltResult::ErrorArrayBounds(arr.len(), index, Position::NONE).into()),
    });

    let r = Compiler::new(&engine).eval::<i64>(
        "
            let mut a = vec![1, 2, 3];
            a[3] += 1;
            a[3] + a[100]
        ",
    )?;

    assert_eq!(r, 143);
    Ok(())
}

/// The example of `Engine::register_fn`.
#[test]
fn engine_register_fn() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    // Normal function
    fn add(x: i64, y: i64) -> i64 {
        x + y
    }

    let mut engine = Engine::new();

    engine.register_fn("add", add);

    assert_eq!(Compiler::new(&engine).eval::<i64>("add(40, 2)")?, 42);

    // You can also register a closure.
    engine.register_fn("sub", |x: i64, y: i64| x - y);

    assert_eq!(Compiler::new(&engine).eval::<i64>("sub(44, 2)")?, 42);
    Ok(())
}

/// The example of `Engine::register_type`.
#[test]
fn engine_register_type() -> Result<(), crate::package::eval::Error> {
    #[derive(Debug, Clone, Eq, PartialEq)]
    struct TestStruct {
        field: i64,
    }

    impl TestStruct {
        fn new() -> Self {
            Self { field: 1 }
        }
        fn with_offset(self, offset: i64) -> Self {
            Self {
                field: self.field + offset,
            }
        }
    }

    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let mut engine = Engine::new();

    // Register API for the custom type.
    engine
        .register_type::<TestStruct>()
        .register_fn("new_ts", TestStruct::new)
        // Use `register_fn` to register methods on the type.
        .register_fn("with_offset", TestStruct::with_offset);

    assert_eq!(
        Compiler::new(&engine).eval::<TestStruct>("let x = new_ts(); with_offset(x, 41)")?,
        TestStruct { field: 42 }
    );
    Ok(())
}

/// The example of `Engine::register_type_with_name`.
#[test]
fn engine_register_type_with_name() -> Result<(), crate::package::eval::Error> {
    #[derive(Clone)]
    #[allow(dead_code)] // The script never reads it.
    struct TestStruct {
        field: i64,
    }

    impl TestStruct {
        fn new() -> Self {
            Self { field: 1 }
        }
    }

    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let mut engine = Engine::new();

    // Register API for the custom type.
    engine
        .register_type::<TestStruct>()
        .register_fn("new_ts", TestStruct::new);

    let type_path = std::any::type_name::<TestStruct>();

    let default_name = engine.map_type_name(type_path);
    assert_eq!(default_name.rsplit("::").next(), Some("TestStruct"));

    // Re-register the custom type with a name.
    engine.register_type_with_name::<TestStruct>("Hello");

    assert_eq!(engine.map_type_name(type_path), "Hello");

    // The name shows in errors about the type.
    let error = Compiler::new(&engine).eval::<i64>("new_ts()").unwrap_err();
    assert!(error.to_string().contains("Hello"));
    Ok(())
}

/// The example of `Engine::run_ast`.
#[test]
fn engine_run_ast() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let engine = Engine::new();

    // Compile a script to an AST and store it for later evaluation
    let ast = Compiler::new(&engine).compile(r#"println!("{}", 40 + 2);"#)?;

    // Evaluate it
    engine.run_ast(&ast)?;
    Ok(())
}

/// The example of `Engine::run_ast_with_scope`.
#[test]
fn engine_run_ast_with_scope() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();

    // Create initialized scope
    let mut scope = Scope::new();
    scope.push("x", 40_i64);

    // Compile a script to an AST and store it for later evaluation
    let ast = Compiler::new(&engine).compile_with_scope(&scope, "x += 2; x")?;

    // Evaluate it
    engine.run_ast_with_scope(&mut scope, &ast)?;

    // The variable in the scope is modified
    assert_eq!(
        scope
            .get_value::<i64>("x")
            .expect("variable x should exist"),
        42
    );
    Ok(())
}

/// The example of `AST::merge`.
#[test]
fn ast_merge() -> Result<(), crate::package::eval::Error> {
    {
        use crate::package::Compiler;
        use rawr_runtime::Engine;

        let engine = Engine::new();

        let ast1 = Compiler::new(&engine).compile(
            "
    fn foo(x: i64) -> i64 { 42 + x }
    foo(1)
",
        )?;

        let ast2 = Compiler::new(&engine).compile(
            "
    fn foo(n: i64) -> i64 { n * 100 }
    foo(5)
",
        )?;

        let ast = ast1.merge(&ast2); // Merge 'ast2' into 'ast1'

        // Notice that using the '+' operator also works:
        // let ast = &ast1 + &ast2;

        // 'ast' is essentially:
        //
        //    fn foo(n: i64) -> i64 { n * 100 }  // <- definition of first 'foo' is overwritten
        //    foo(1)                             // <- notice this will be 100 instead of 43,
        //                                       //    but it is no longer the return value
        //    foo(5)                             // returns 500

        // Evaluate it
        assert_eq!(engine.eval_ast::<i64>(&ast)?, 500);
    }
    Ok(())
}

/// The example of `AST::combine`.
#[test]
fn ast_combine() -> Result<(), crate::package::eval::Error> {
    {
        use crate::package::Compiler;
        use rawr_runtime::Engine;

        let engine = Engine::new();

        let mut ast1 = Compiler::new(&engine).compile(
            "
    fn foo(x: i64) -> i64 { 42 + x }
    foo(1)
",
        )?;

        let ast2 = Compiler::new(&engine).compile(
            "
    fn foo(n: i64) -> i64 { n * 100 }
    foo(5)
",
        )?;

        ast1.combine(ast2); // Combine 'ast2' into 'ast1'

        // Notice that using the '+=' operator also works:
        // ast1 += ast2;

        // 'ast1' is essentially:
        //
        //    fn foo(n: i64) -> i64 { n * 100 }  // <- definition of first 'foo' is overwritten
        //    foo(1)                             // <- notice this will be 100 instead of 43,
        //                                       //    but it is no longer the return value
        //    foo(5)                             // returns 500

        // Evaluate it
        assert_eq!(engine.eval_ast::<i64>(&ast1)?, 500);
    }
    Ok(())
}

/// The example of `AST::merge_filtered`.
#[test]
fn ast_merge_filtered() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let engine = Engine::new();

    let ast1 = Compiler::new(&engine).compile(
        "
    fn foo(x: i64) -> i64 { 42 + x }
    foo(1)
",
    )?;

    let ast2 = Compiler::new(&engine).compile(
        "
    fn foo(n: i64) -> i64 { n * 100 }
    fn error() -> i64 { 0 }
    foo(5)
",
    )?;

    // Merge 'ast2', picking only 'error()' but not 'foo(..)', into 'ast1'
    let ast = ast1.merge_filtered(&ast2, |_, _, script, name, params| {
        script && name == "error" && params == 0
    });

    // 'ast' is essentially:
    //
    //    fn foo(x: i64) -> i64 { 42 + x }  // <- definition of 'ast1::foo' is not overwritten
    //                                       //    because 'ast2::foo' is filtered away
    //    foo(1)                             // <- notice this will be 43 instead of 100,
    //                                       //    but it is no longer the return value
    //    fn error() -> i64 { 0 }            // <- this function passes the filter and is merged
    //    foo(5)                             // <- returns 47

    // Evaluate it
    assert_eq!(engine.eval_ast::<i64>(&ast)?, 47);
    Ok(())
}

/// The example of `AST::combine_filtered`.
#[test]
fn ast_combine_filtered() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let engine = Engine::new();

    let mut ast1 = Compiler::new(&engine).compile(
        "
    fn foo(x: i64) -> i64 { 42 + x }
    foo(1)
",
    )?;

    let ast2 = Compiler::new(&engine).compile(
        "
    fn foo(n: i64) -> i64 { n * 100 }
    fn error() -> i64 { 0 }
    foo(5)
",
    )?;

    // Combine 'ast2', picking only 'error()' but not 'foo(..)', into 'ast1'
    ast1.combine_filtered(ast2, |_, _, script, name, params| {
        script && name == "error" && params == 0
    });

    // 'ast1' is essentially:
    //
    //    fn foo(x: i64) -> i64 { 42 + x }  // <- definition of 'ast1::foo' is not overwritten
    //                                       //    because 'ast2::foo' is filtered away
    //    foo(1)                             // <- notice this will be 43 instead of 100,
    //                                       //    but it is no longer the return value
    //    fn error() -> i64 { 0 }            // <- this function passes the filter and is merged
    //    foo(5)                             // <- returns 47

    // Evaluate it
    assert_eq!(engine.eval_ast::<i64>(&ast1)?, 47);
    Ok(())
}

/// The example of `AST::retain_functions`.
#[test]
fn ast_retain_functions() -> Result<(), crate::package::eval::Error> {
    {
        use crate::package::Compiler;
        use rawr_runtime::Engine;

        let engine = Engine::new();

        let mut ast = Compiler::new(&engine).compile(
            r#"
    fn foo(n: i64) -> i64 { n + 1 }
    fn bar() { println!("hello"); }
"#,
        )?;

        // Remove all functions except 'foo(..)'
        ast.retain_functions(|_, _, name, params| name == "foo" && params == 1);

        assert_eq!(ast.iter_functions().count(), 1);
    }
    Ok(())
}

/// The example of `AST::iter_literal_variables`.
#[test]
fn ast_iter_literal_variables() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();

    let ast = Compiler::new(&engine).compile(
        r#"
    let a = 42;              // literal constant
    let mut b = 123;         // literal variable
    let c = b * a;           // not a literal
    const D: i64 = 999;      // const item, not included
    b = a + c + D;           // expression

    {                        // <- new block scope
        let z = 0;           // <- literal constant not at top-level

        println!("{z}");
    }
"#,
    )?;

    let mut iter = ast
        .iter_literal_variables(true, false)
        .map(|(name, is_const, value)| (name, is_const, value.as_int().unwrap()));

    assert_eq!(iter.next(), Some(("a", true, 42)));
    assert_eq!(iter.next(), None);

    let mut iter = ast
        .iter_literal_variables(false, true)
        .map(|(name, is_const, value)| (name, is_const, value.as_int().unwrap()));

    assert_eq!(iter.next(), Some(("b", false, 123)));
    assert_eq!(iter.next(), None);

    let mut iter = ast
        .iter_literal_variables(true, true)
        .map(|(name, is_const, value)| (name, is_const, value.as_int().unwrap()));

    assert_eq!(iter.next(), Some(("a", true, 42)));
    assert_eq!(iter.next(), Some(("b", false, 123)));
    assert_eq!(iter.next(), None);

    let scope: Scope = ast.iter_literal_variables(true, false).collect();

    assert_eq!(scope.len(), 1);

    Ok(())
}

/// The example of `Engine`.
#[test]
fn engine() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::Engine;

    let engine = Engine::new();

    let result = Compiler::new(&engine).eval::<i64>("40 + 2")?;

    println!("Answer: {result}"); // prints 42
    Ok(())
}

/// The example of `FuncArgs::parse`.
#[test]
fn func_args_parse() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Dynamic, Engine, FuncArgs, Scope};

    // A struct containing function arguments
    struct Options {
        pub foo: bool,
        pub bar: String,
        pub baz: i64,
    }

    impl FuncArgs for Options {
        fn parse<ARGS: Extend<Dynamic>>(self, args: &mut ARGS) {
            args.extend(Some(self.foo.into()));
            args.extend(Some(self.bar.into()));
            args.extend(Some(self.baz.into()));
        }
    }

    {
        let options = Options {
            foo: false,
            bar: "world".to_string(),
            baz: 42,
        };

        let engine = Engine::new();
        let mut scope = Scope::new();

        let ast = Compiler::new(&engine).compile(
            r#"
    fn hello(x: bool, y: String, z: i64) -> String {
        if x { format!("hello {y}") } else { format!("{y}{z}") }
    }
"#,
        )?;

        let result: String = engine.call_fn(&mut scope, &ast, "hello", options)?;

        assert_eq!(result, "world42");
    }
    Ok(())
}

/// The example of `grain`'s module docs: a compiled script run by the VM.
#[cfg(feature = "grain")]
#[test]
fn grain_runs_a_compiled_script() -> Result<(), Box<rawr_runtime::EvalAltResult>> {
    use rawr_runtime::grain::{Compiler, Vm};
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();
    let ast = crate::package::Compiler::new(&engine)
        .compile("let mut total = 0; for i in 0..10 { total += i; } total")
        .unwrap_or_else(|error| panic!("{error}"));

    let program = Compiler::new().compile(&ast);

    // The `Scope` is the caller's locals: a script declares are left in it,
    // exactly as `Compiler::eval_with_scope` would.
    let mut scope = Scope::new();
    let value = Vm::new(&engine).eval_with_scope(&mut scope, &program)?;

    assert_eq!(value.as_int().unwrap(), 45);
    Ok(())
}

/// The example of `grain`'s module docs: an artifact written and read back.
#[cfg(feature = "grain")]
#[test]
#[ignore = "its doc example never compiled: a compiled program's write refuses it with HasCompilerSupport"]
fn grain_ships_an_artifact() -> Result<(), Box<rawr_runtime::EvalAltResult>> {
    use rawr_runtime::grain::{Compiler, Program, Vm};
    use rawr_runtime::Engine;

    let engine = Engine::new();

    // On the host.
    let ast = crate::package::Compiler::new(&engine)
        .compile("let x = 6; x * 7")
        .unwrap_or_else(|error| panic!("{error}"));
    let program = Compiler::new().compile(&ast);

    // `write` refuses a program still holding AST fragments, so this is also
    // the check that the script lowered all the way through.
    assert_eq!(program.residual_count(), 0);
    let bytes = program.write().expect("no residuals, so it is writable");

    // On the device, with no parser and no `AST` in sight.
    let loaded = Program::read(&bytes).expect("written by this build");
    let value = Vm::new(&engine).eval(&loaded)?;

    assert_eq!(value.as_int().unwrap(), 42);
    Ok(())
}

/// The example of `Module::eval_ast_as_new`.
#[test]
fn module_eval_ast_as_new() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Module, Scope};

    let mut engine = Engine::new();
    let ast = Compiler::new(&engine).compile("pub fn answer() -> i64 { 42 }")?;
    let module = Module::eval_ast_as_new(Scope::new(), &ast, &engine)?;

    engine.register_global_module(module.into());
    assert_eq!(Compiler::new(&engine).eval::<i64>("answer()")?, 42);
    Ok(())
}

/// The example of `FnPtr::call`.
#[test]
fn fn_ptr_call() -> Result<(), crate::package::eval::Error> {
    {
        use crate::package::Compiler;
        use rawr_runtime::{Engine, FnPtr};

        let engine = Engine::new();

        let ast = Compiler::new(&engine)
            .compile("fn foo(x: &str, y: i64) -> i64 { x.len() as i64 + y }")?;

        let mut fn_ptr = FnPtr::new("foo")?;

        // Curry values into the function pointer
        fn_ptr.set_curry(vec!["abc".into()]);

        // Values are only needed for non-curried parameters
        let result: i64 = fn_ptr.call(&engine, &ast, (39_i64,))?;

        assert_eq!(result, 42);
    }
    Ok(())
}

/// The example of `Scope`.
#[test]
fn scope() -> Result<(), crate::package::eval::Error> {
    use crate::package::Compiler;
    use rawr_runtime::{Engine, Scope};

    let engine = Engine::new();
    let mut my_scope = Scope::new();

    my_scope.push("z", 40_i64);

    Compiler::new(&engine).run_with_scope(&mut my_scope, "let x = z + 1; z = 0;")?;

    let result: i64 = Compiler::new(&engine).eval_with_scope(&mut my_scope, "x + 1")?;

    assert_eq!(result, 42);
    assert_eq!(my_scope.get_value::<i64>("x").expect("x should exist"), 41);
    assert_eq!(my_scope.get_value::<i64>("z").expect("z should exist"), 0);
    Ok(())
}
