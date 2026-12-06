//! island's tests that compile their program: a script value native code
//! holds, a failing `main`'s panic, and a compiled generation's move to
//! the thread that owns the program.

use rawr_runtime::{host, Dynamic, Engine, Shared};

/// Native code that clones or prints a script value it holds as
/// `rawr_runtime::Value` gets the script type's own `Clone` and its derived
/// `Debug` text (review 8).
#[test]
fn a_value_clones_and_prints_as_its_script_type_does() {
    let engine = Shared::new(Engine::new());
    let authority = crate::program::compile::authority(&engine,
            r#"
            struct Counter { n: i64 }
            impl Clone for Counter {
                fn clone(&self) -> Self { Counter { n: self.n + 1 } }
            }
            #[derive(Debug, Clone)]
            struct Job { id: i64, name: String, tags: Vec<String>, next: Option<Step> }
            #[derive(Debug, Clone)]
            enum Step { Wait(i64), Done { at: i64 } }
            pub fn counter() -> Counter { Counter { n: 1 } }
            pub fn job() -> Job {
                Job { id: 7, name: "seven".to_string(), tags: vec!["a".to_string()], next: Some(Step::Done { at: 3 }) }
            }
            pub fn count(counter: Counter) -> i64 { counter.n }
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let runtime = Shared::new(host::runtime::Registry::new());
    let call = |name: &str, arguments: &mut [Dynamic]| {
        let item = authority
            .items()
            .find(|item| item.key().name() == name)
            .unwrap()
            .clone();
        authority
            .invoke_bound(&item, arguments, runtime.clone())
            .unwrap_or_else(|error| panic!("{error}"))
    };
    let counter = call("counter", &mut []);
    let job = call("job", &mut []);
    rawr_runtime::island::publish(Shared::new(crate::reload::BoundCatalog::new(
        authority.clone(),
        runtime.clone(),
    )));
    let copy = rawr_runtime::Value::from(counter).clone();
    assert_eq!(call("count", &mut [copy.into_inner()]).as_int().unwrap(), 2);
    assert_eq!(
        format!("{:?}", rawr_runtime::Value::from(job)),
        r#"Job { id: 7, name: "seven", tags: ["a"], next: Some(Done { at: 3 }) }"#
    );
}

/// A runner's `main` that panics prints the panic as a program built by
/// Cargo does, with no rawr wording about the item it called (#969).
#[test]
fn a_failing_main_prints_rusts_panic() {
    let engine = Shared::new(Engine::new());
    let authority = crate::program::compile::authority(
        &engine,
        "fn main() {\n    let o: Option<i32> = None;\n    o.unwrap();\n}\n",
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let main = authority
        .items()
        .find(|item| item.key().name() == "main")
        .expect("a `main`")
        .clone();
    let error = authority.invoke(&main, &mut []).expect_err("`main` panics");
    assert_eq!(
        rawr_runtime::island::main_failure(&error),
        format!(
            "\nthread 'main' ({}) panicked:\ncalled `Option::unwrap()` on a `None` value\n{}\n",
            rawr_runtime::diagnostic::thread_id::current(),
            rawr_runtime::diagnostic::BACKTRACE_NOTE
        )
    );
}

/// A generation compiled on the protocol thread is admitted on the thread
/// that owns the program (D553.9, check 2): what a compiled program holds
/// moves between threads.
#[test]
fn a_compiled_program_moves_to_the_owner_thread() {
    fn moves<T: Send>() {}
    moves::<Shared<Engine>>();
    moves::<rawr_runtime::AST>();
    moves::<crate::reload::Candidate>();
    moves::<std::sync::Arc<crate::reload::Generation>>();
    moves::<host::facade::Definition>();
}
