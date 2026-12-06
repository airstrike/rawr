use rawr::package::Compiler;
use rawr_runtime::{Array, Engine, EvalAltResult, FLOAT};

pub mod one_fn_module_nested_attr {
    use rawr_runtime::plugin::*;

    #[export_module]
    pub mod advanced_math {
        use rawr_runtime::{EvalAltResult, FLOAT};

        #[rawr_fn(return_raw)]
        pub fn get_mystic_number() -> Result<FLOAT, Box<EvalAltResult>> {
            Ok(42.0)
        }
    }
}

#[test]
fn one_fn_module_nested_attr_test() -> Result<(), rawr::package::eval::Error> {
    let mut engine = Engine::new();
    let m = rawr_runtime::exported_module!(
        crate::test_nested::one_fn_module_nested_attr::advanced_math
    );
    engine.register_static_module("Math::Advanced", m.into());

    assert_eq!(
        Compiler::new(&engine)
            .eval::<FLOAT>(r#"let m = Math::Advanced::get_mystic_number(); m"#)?,
        42.0
    );
    Ok(())
}

pub mod one_fn_sub_module_nested_attr {
    use rawr_runtime::plugin::*;

    #[export_module]
    pub mod advanced_math {
        #[rawr_mod(name = "constants")]
        pub mod my_module {
            use rawr_runtime::{EvalAltResult, FLOAT};
            #[rawr_fn(return_raw)]
            pub fn get_mystic_number() -> Result<FLOAT, Box<EvalAltResult>> {
                Ok(42.0)
            }
        }
    }
}

#[test]
fn one_fn_sub_module_nested_attr_test() -> Result<(), rawr::package::eval::Error> {
    let mut engine = Engine::new();
    let m = rawr_runtime::exported_module!(
        crate::test_nested::one_fn_sub_module_nested_attr::advanced_math
    );
    engine.register_static_module("Math::Advanced", m.into());

    assert_eq!(
        Compiler::new(&engine).eval::<FLOAT>(
            "
                let m = Math::Advanced::constants::get_mystic_number();
                m
            "
        )?,
        42.0
    );
    Ok(())
}

mod export_nested_by_prefix {
    use rawr_runtime::plugin::*;

    #[export_module(export_prefix = "foo_")]
    pub mod my_adds {
        pub mod foo_first_adders {
            use rawr_runtime::{FLOAT, INT};

            pub fn add_float(f1: FLOAT, f2: FLOAT) -> FLOAT {
                f1 + f2
            }

            pub fn add_int(i1: INT, i2: INT) -> INT {
                i1 + i2
            }
        }

        pub mod foo_second_adders {
            use rawr_runtime::{FLOAT, INT};

            pub fn add_float(f1: FLOAT, f2: FLOAT) -> FLOAT {
                f1 + f2
            }

            pub fn add_int(i1: INT, i2: INT) -> INT {
                i1 + i2
            }
        }

        #[allow(dead_code)] // used inside a `exported_module!`
        #[rawr_mod(name = "foo_third_adders")]
        pub mod baz_third_adders {
            use rawr_runtime::{FLOAT, INT};

            pub fn add_float(f1: FLOAT, f2: FLOAT) -> FLOAT {
                f1 + f2
            }

            pub fn add_int(i1: INT, i2: INT) -> INT {
                i1 + i2
            }
        }

        #[allow(dead_code)] // used inside a `exported_module!`
        pub mod bar_fourth_adders {
            use rawr_runtime::{FLOAT, INT};

            pub fn add_float(f1: FLOAT, f2: FLOAT) -> FLOAT {
                f1 + f2
            }

            pub fn add_int(i1: INT, i2: INT) -> INT {
                i1 + i2
            }
        }
    }
}

#[test]
fn export_nested_by_prefix_test() -> Result<(), rawr::package::eval::Error> {
    let mut engine = Engine::new();
    let m = rawr_runtime::exported_module!(crate::test_nested::export_nested_by_prefix::my_adds);
    engine.register_static_module("Math::Advanced", m.into());

    let output_array = Compiler::new(&engine).eval::<Array>(
        "
            let ex = 41.0;
            let fx = Math::Advanced::foo_first_adders::add_float(ex, 1.0);

            let ei = 41;
            let fi = Math::Advanced::foo_first_adders::add_int(ei, 1);

            let gx = 41.0;
            let hx = Math::Advanced::foo_second_adders::add_float(gx, 1.0);

            let gi = 41;
            let hi = Math::Advanced::foo_second_adders::add_int(gi, 1);

            [fx, hx, fi, hi]
        ",
    )?;
    assert_eq!(&output_array[0].as_float().unwrap(), &42.0);
    assert_eq!(&output_array[1].as_float().unwrap(), &42.0);
    assert_eq!(&output_array[2].as_int().unwrap(), &42);
    assert_eq!(&output_array[3].as_int().unwrap(), &42);

    assert!(matches!(Compiler::new(&engine).eval::<FLOAT>(
        "
            let ex = 41.0;
            let fx = Math::Advanced::foo_third_adders::add_float(ex, 1.0);
            fx
        ").unwrap_err().evaluation(),
        Some(EvalAltResult::ErrorFunctionNotFound(s, ..))
            if s == "Math::Advanced::foo_third_adders::add_float (f64, f64)"));

    assert!(matches!(Compiler::new(&engine).eval::<FLOAT>(
        "
            let ex = 41;
            let fx = Math::Advanced::foo_third_adders::add_int(ex, 1);
            fx
        ").unwrap_err().evaluation(),
        Some(EvalAltResult::ErrorFunctionNotFound(s, ..))
            if s == "Math::Advanced::foo_third_adders::add_int (i64, i64)"));

    assert!(matches!(Compiler::new(&engine).eval::<FLOAT>(
        "
            let ex = 41;
            let fx = Math::Advanced::bar_fourth_adders::add_int(ex, 1);
            fx
        ").unwrap_err().evaluation(),
        Some(EvalAltResult::ErrorFunctionNotFound(s, ..))
            if s == "Math::Advanced::bar_fourth_adders::add_int (i64, i64)"));

    assert!(matches!(Compiler::new(&engine).eval::<FLOAT>(
        "
            let ex = 41.0;
            let fx = Math::Advanced::bar_fourth_adders::add_float(ex, 1.0);
            fx
        ").unwrap_err().evaluation(),
        Some(EvalAltResult::ErrorFunctionNotFound(s, ..))
            if s == "Math::Advanced::bar_fourth_adders::add_float (f64, f64)"));

    Ok(())
}
