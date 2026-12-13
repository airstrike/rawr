//! A crate body's statics, run from source (D1198.5): one native code may
//! hold too is copied only when a copy can't be told from it, and any
//! other fails when its site first runs, naming itself and #2798. The
//! program's own statics are the interpreter's alone, so it keeps them.
//! A module named as a crate module's program module
//! (`rawr_runtime::naming::name`) is a crate's code run from source.

use crate::Compiler;
use rawr_runtime::Engine;

/// The program module that holds the crate `events`' module `counter`.
const MODULE: &str = "__rawr_crate__events__counter";

/// What `source` prints as it runs, calling its `main`, or the error it
/// stops with.
fn ran(source: &str) -> Result<String, String> {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    Compiler::new(&engine)
        .run(source)
        .map_err(|error| error.to_string())?;
    Ok(lines.lock().unwrap().clone())
}

/// `body` as a function `next` of the crate module, which `main` calls
/// twice.
fn crate_body(body: &str) -> String {
    format!(
        "mod {MODULE} {{\n    pub fn next() -> u32 {{\n{body}\n    }}\n}}\n\
         fn main() {{\n    println!(\"{{}} {{}}\", {MODULE}::next(), {MODULE}::next());\n}}\nmain();\n"
    )
}

/// A crate body's static of a lock fails at its site, naming itself and
/// #2798: native code holds the crate's one instance, and a copy would
/// count apart from it.
#[test]
fn a_crate_body_s_mutable_static_fails_at_its_site() {
    let error = ran(&crate_body(
        "        static COUNT: std::sync::Mutex<u32> = std::sync::Mutex::new(0);\n        \
         let mut count = COUNT.lock().unwrap();\n        *count += 1;\n        *count",
    ))
    .expect_err("a crate body's mutable static is refused");
    assert!(
        error.contains("`COUNT`") && error.contains("#2798"),
        "{error}"
    );
}

/// The same static in the program's own body is the interpreter's, and
/// counts as rustc's does.
#[test]
fn a_program_body_s_mutable_static_counts() {
    let output = ran(
        "fn next() -> u32 {\n    static COUNT: std::sync::Mutex<u32> = std::sync::Mutex::new(0);\n    \
         let mut count = COUNT.lock().unwrap();\n    *count += 1;\n    *count\n}\n\
         fn main() {\n    println!(\"{} {}\", next(), next());\n}\nmain();\n",
    )
    .unwrap();
    assert_eq!(output, "1 2\n");
}

/// A crate body's static that no interior mutability is reachable from is
/// copied, as a copy of it reads alike.
#[test]
fn a_crate_body_s_deeply_immutable_static_is_copied() {
    let output = ran(&crate_body(
        "        static STEPS: [(u32, &str); 2] = [(1, \"one\"), (2, \"two\")];\n        \
         STEPS[0].0 + STEPS[1].0",
    ))
    .unwrap();
    assert_eq!(output, "3 3\n");
}

/// A crate body's `thread_local!` of a cell fails at its site, as a
/// static does.
#[test]
fn a_crate_body_s_thread_local_cell_fails_at_its_site() {
    let error = ran(&crate_body(
        "        thread_local! {\n            static SEEN: std::cell::Cell<u32> = const { \
         std::cell::Cell::new(0) };\n        }\n        SEEN.with(|seen| {\n            \
         seen.set(seen.get() + 1);\n            seen.get()\n        })",
    ))
    .expect_err("a crate body's thread-local cell is refused");
    assert!(
        error.contains("`SEEN`") && error.contains("#2798"),
        "{error}"
    );
}

/// A crate body's `thread_local!` of a constant, deeply immutable value is
/// copied.
#[test]
fn a_crate_body_s_constant_thread_local_is_copied() {
    let output = ran(&crate_body(
        "        thread_local! {\n            static BASE: u32 = const { 7 };\n        }\n        \
         BASE.with(|base| *base)",
    ))
    .unwrap();
    assert_eq!(output, "7 7\n");
}
