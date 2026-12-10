use std::path::PathBuf;

use super::{Bindings, Error, Outcome, Universe};
use rawr_package::import::resident::Owner;
use rawr_package::import::runner::{self, account};
use rawr_runtime::host::facade::Definition;
use rawr_runtime::host::runtime::{self, Registry};
use rawr_runtime::{future, Access, Dynamic, Engine};

/// Bindings with no crate in them: std alone, as a runner with no
/// dependencies has.
struct Plain;

impl Bindings for Plain {
    fn engine(&self, access: Access) -> std::io::Result<(Owner, Box<[Definition]>)> {
        let mut engine = Engine::new();
        engine.set_access(access);
        engine
            .register_host_facade(future::facade::definition().map_err(std::io::Error::other)?)
            .map_err(std::io::Error::other)?;
        let native = account::Native::transform(account::fixtures::carrier());
        Ok((Owner::new(engine, native), Box::default()))
    }

    fn runtime(
        &self,
        owner: &Owner,
        definitions: &[Definition],
    ) -> Result<Registry, runtime::Error> {
        let mut registry = Registry::new();
        registry.install(future::facade::runtime().map_err(runtime::Error::profile)?)?;
        let mut native = runner::Runtime::begin(owner)?;
        native.authenticate_structural(definitions, &[])?;
        native.finish(registry)
    }
}

const PROGRAM: &str = "// rawr
pub struct Counter {
    pub count: i64,
}

pub fn total(a: i64, b: i64) -> i64 {
    a + b
}

pub fn counter() -> Counter {
    Counter { count: 1 }
}

fn main() {}
";

fn total(program: &super::Program, a: i64, b: i64) -> i64 {
    program
        .call("total", &mut [Dynamic::from(a), Dynamic::from(b)])
        .unwrap()
        .cast::<i64>()
}

/// One program through every outcome, on the thread that owns it. The
/// steps share one test: what a reload offers is the process's.
#[test]
fn a_program_is_called_reloaded_and_keeps_its_last_good_text() {
    let universe = Universe::new(&Plain, Access::none()).unwrap();
    let entry = PathBuf::from("/universe-fixture/src/main.rs");
    let program = universe.program(entry, PROGRAM, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    assert_eq!(total(&program, 2, 3), 5);
    assert!(matches!(
        program.call("missing", &mut []),
        Err(Error::Function(name)) if &*name == "missing"
    ));
    assert_eq!(program.run(), 0);

    // A body edit compiles where the reload runs, and the owner takes it at
    // its next call.
    let doubled = PROGRAM.replace("a + b", "a * b");
    assert_eq!(program.replace(doubled.as_str()), Outcome::Queued);
    assert_eq!(program.replace(doubled.as_str()), Outcome::Unchanged);
    assert_eq!(total(&program, 2, 3), 6);
    assert_eq!(outcomes.try_recv(), Ok(Outcome::Queued));
    assert_eq!(outcomes.try_recv(), Ok(Outcome::Swapped));

    // Outside every call from native code into script code, as a page's
    // handler of an edit runs, a text that compiles is taken at once, and
    // the outcome is what taking it did. Inside one, the next outermost
    // entry takes it.
    let summed = PROGRAM.replace("a + b", "a + b + 1");
    assert_eq!(program.replace_now(summed.as_str()), Outcome::Swapped);
    assert_eq!(total(&program, 2, 3), 6);
    let Outcome::Failed { message } = program.replace_now(PROGRAM.replace("a + b", "a +")) else {
        panic!("a syntax error fails");
    };
    assert!(message.contains("error"), "{message}");
    assert_eq!(total(&program, 2, 3), 6);
    {
        let _entry = future::entry();
        assert_eq!(program.replace_now(doubled.as_str()), Outcome::Queued);
    }
    assert_eq!(total(&program, 2, 3), 6);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert!(
        said.ends_with(&[Outcome::Queued, Outcome::Swapped]),
        "{said:?}"
    );

    // A compile error keeps the last good text, and the same text again
    // doesn't compile again.
    let wrong = PROGRAM.replace("a + b", "\"no\"");
    let Outcome::Failed { message } = program.replace(wrong.as_str()) else {
        panic!("a type error fails");
    };
    assert!(message.contains("E0308"), "{message}");
    assert_eq!(program.replace(wrong.as_str()), Outcome::Unchanged);
    assert_eq!(total(&program, 2, 3), 6);

    // A script type whose fields changed can't swap in while a value of
    // it lives where rawr can't reach it to rewrite it (D553.6, #2026), here
    // the one the caller holds (#1746).
    let held = program.call("counter", &mut []).unwrap();
    let grown = doubled
        .replace("pub count: i64,", "pub count: i64,\n    pub step: i64,")
        .replace("Counter { count: 1 }", "Counter { count: 1, step: 2 }");
    assert_eq!(program.replace(grown), Outcome::Queued);
    assert_eq!(total(&program, 2, 3), 6);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert!(
        said.ends_with(&[
            Outcome::Queued,
            Outcome::Restarting {
                reason: "`Counter` changed its fields while values of it are still in use"
                    .to_owned()
            }
        ]),
        "{said:?}"
    );
    // Once nothing holds one, its fields change in place.
    drop(held);
    let grown = doubled
        .replace("pub count: i64,", "pub count: i64,\n    pub step: u8,")
        .replace("Counter { count: 1 }", "Counter { count: 1, step: 2 }");
    assert_eq!(program.replace(grown.as_str()), Outcome::Queued);
    assert_eq!(total(&program, 2, 3), 6);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert!(
        said.ends_with(&[Outcome::Queued, Outcome::Swapped]),
        "{said:?}"
    );

    // A program on disk rereads its package.
    let directory = std::env::temp_dir().join(format!("rawr-universe-{}", std::process::id()));
    std::fs::create_dir_all(directory.join("src")).unwrap();
    let path = directory.join("src/main.rs");
    std::fs::write(&path, PROGRAM).unwrap();
    std::fs::write(
        directory.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    let loaded = universe.load(&path).unwrap();
    assert_eq!(total(&loaded, 4, 5), 9);
    assert_eq!(loaded.reload(), Outcome::Unchanged);
    std::fs::write(&path, PROGRAM.replace("a + b", "a - b")).unwrap();
    assert_eq!(loaded.reload(), Outcome::Queued);
    assert_eq!(total(&loaded, 4, 5), -1);
    std::fs::remove_dir_all(&directory).unwrap();

    // A save's admission checks again what depends on its old types
    // (#1746).
    a_value_made_after_a_save_compiled_refuses_it_where_it_would_be_admitted(&universe);
    a_kept_callable_that_makes_the_old_type_refuses_a_save_where_it_would_be_admitted(&universe);
    a_save_taken_at_once_says_its_admission_refused_it(&universe);
    a_save_that_changes_a_type_nothing_holds_or_makes_swaps_in(&universe);

    // A static whose initializer changed, or that was removed, is a new
    // one: the old one's value holds its type no longer (#2519).
    a_static_a_save_declares_otherwise_holds_no_value_of_its_type(&universe);

    // A save rewrites the live values of the types whose fields it changed
    // where native code holds them (#2026).
    a_held_value_keeps_its_fields_across_saves_that_add_reorder_and_remove(&universe);
    a_new_field_without_a_default_refuses_a_save_a_held_value_would_take(&universe);
    a_held_value_in_a_removed_variant_refuses_the_save(&universe);

    // A suspended future resumes in a save that left its function as it
    // was, and one that changed it restarts the program (#2117).
    a_suspended_future_restarts_only_for_an_edit_to_its_function(&universe);
    a_suspended_future_resumes_where_it_waited_after_its_function_moves(&universe);
    a_restart_for_an_edited_async_block_names_the_block(&universe);

    // A step of a suspended future is a call from native code: a save
    // queued for the owner is admitted where the future resumes (#2127).
    a_suspended_future_resumes_in_a_save_queued_while_it_waited(&universe);
    a_future_that_suspended_since_a_save_compiled_refuses_it_at_its_resumption(&universe);

    // A `main` that loops in script code admits a save at a sleep.
    a_main_that_loops_takes_a_save_at_its_next_sleep();
}

const SLEEPER: &str = "// rawr
pub fn frame(tick: i64) -> i64 {
    tick
}

fn main() {
    let mut tick = 0;
    loop {
        tick += 1;
        println!(\"{}\", frame(tick));
        if tick == 3 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
";

/// A save offered while `main` loops in script code, as a page's edit or
/// `rawr run`'s watcher offers one, is taken at `main`'s next sleep, and
/// `main` goes on with its locals as they were.
fn a_main_that_loops_takes_a_save_at_its_next_sleep() {
    let mut universe = Universe::new(&Plain, Access::none()).unwrap();
    let printed = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let reloader = std::sync::Arc::new(std::sync::OnceLock::<super::Reloader>::new());
    let (sink, saves) = (
        std::sync::Arc::clone(&printed),
        std::sync::Arc::clone(&reloader),
    );
    assert!(universe.on_output(move |_, text| {
        let mut printed = sink.lock().unwrap();
        printed.push_str(text);
        // The save arrives once the first frame is out.
        if *printed == "1\n" {
            let saved = SLEEPER.replace("    tick\n}", "    tick * 10\n}");
            assert_eq!(saves.get().unwrap().replace(saved), Outcome::Queued);
        }
    }));
    let entry = PathBuf::from("/universe-sleeper/src/main.rs");
    let program = universe.program(entry, SLEEPER, Vec::new()).unwrap();
    assert!(reloader.set(program.reloader()).is_ok());
    assert_eq!(program.run(), 0);
    assert_eq!(*printed.lock().unwrap(), "1\n20\n30\n");
}

/// A snippet's statements outside any function, as ?play runs them, call
/// std's facade with the runtime bound, as its functions do (#1460).
#[test]
fn a_programs_top_level_calls_std_through_the_bound_runtime() {
    let mut universe = Universe::new(&Plain, Access::none()).unwrap();
    let printed = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let sink = std::sync::Arc::clone(&printed);
    assert!(universe.on_output(move |_, text| sink.lock().unwrap().push_str(text)));
    let source = "// rawr
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

let path = PathBuf::from(\"src\").join(\"main.rs\");
let after = SystemTime::now().duration_since(UNIX_EPOCH).is_ok();
println!(\"{} {after}\", path.display());

fn main() {
    let path = PathBuf::from(\"lib.rs\");
    println!(\"{:?} {}\", path.extension(), UNIX_EPOCH.elapsed().is_ok());
}
";
    let entry = PathBuf::from("/universe-fixture/src/main.rs");
    let program = universe.program(entry, source, Vec::new()).unwrap();
    assert_eq!(program.run(), 0);
    assert_eq!(
        *printed.lock().unwrap(),
        "src/main.rs true\nSome(\"rs\") true\n"
    );
}

/// A `main` that panics prints Rust's panic to the program's stderr, where
/// a page shows it (#1160). Its place in the program's files comes from the
/// generation's positions, which a build keeps under `debugging`, as every
/// runner's does: without it a panic names no place.
#[cfg(feature = "debugging")]
#[test]
fn a_panicking_main_prints_its_panic_to_the_programs_stderr() {
    let mut universe = Universe::new(&Plain, Access::none()).unwrap();
    let printed = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let sink = std::sync::Arc::clone(&printed);
    assert!(universe.on_output(move |stream, text| {
        if stream == rawr_runtime::Output::Stderr {
            sink.lock().unwrap().push_str(text);
        }
    }));
    let source = "// rawr
fn main() {
    panic!(\"no thread here\");
}
";
    let entry = PathBuf::from("/universe-fixture/src/main.rs");
    let program = universe.program(entry, source, Vec::new()).unwrap();
    assert_eq!(program.run(), 101);
    let printed = printed.lock().unwrap();
    assert!(
        printed.starts_with("\nthread 'main' (")
            && printed.contains(") panicked at ")
            && printed.contains(":\nno thread here\n"),
        "{printed}"
    );
}

const GAUGE: &str = "// rawr
pub struct Gauge {
    pub level: i64,
}

pub fn make() -> Gauge {
    Gauge { level: 1 }
}

pub fn total(a: i64, b: i64) -> i64 {
    a + b
}

fn main() {}
";

/// `GAUGE` with a new field, whose `make` takes the step, so a callable of
/// the old one doesn't rebind in it.
fn grown_gauge() -> String {
    GAUGE
        .replace("pub level: i64,", "pub level: i64,\n    pub step: i64,")
        .replace(
            "pub fn make() -> Gauge {\n    Gauge { level: 1 }",
            "pub fn make(step: i64) -> Gauge {\n    Gauge { level: 1, step }",
        )
}

/// The running generation's `make`, as native code holds a callable it
/// was given.
fn kept_maker() -> future::Callable {
    rawr_runtime::island::callable("make").unwrap()
}

/// A save compiles while nothing holds a value of the type it changes,
/// and then a call under way makes one: its admission, at the next call
/// from native code, checks again, refuses it and keeps the running
/// program (#1746).
fn a_value_made_after_a_save_compiled_refuses_it_where_it_would_be_admitted(universe: &Universe) {
    let entry = PathBuf::from("/universe-gauge/src/main.rs");
    let program = universe.program(entry, GAUGE, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    let maker = kept_maker();
    let held = {
        // A call from native code under way: the save compiles beside it,
        // and the call goes on in the running generation.
        let _entry = future::entry();
        assert_eq!(program.replace(grown_gauge()), Outcome::Queued);
        maker.call(&mut []).unwrap()
    };
    assert_eq!(total(&program, 2, 3), 5);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert_eq!(
        said,
        [
            Outcome::Queued,
            Outcome::Restarting {
                reason: "`Gauge` changed its fields while values of it are still in use".to_owned()
            }
        ]
    );
    drop(held);
}

/// A callable native code holds that won't rebind in a save runs the code
/// of the generation that made it, which makes the old type: the save's
/// admission refuses it though no value of the type lives (#1746).
fn a_kept_callable_that_makes_the_old_type_refuses_a_save_where_it_would_be_admitted(
    universe: &Universe,
) {
    let entry = PathBuf::from("/universe-gauge-kept/src/main.rs");
    let program = universe.program(entry, GAUGE, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    let maker = kept_maker();
    assert_eq!(program.replace(grown_gauge()), Outcome::Queued);
    assert_eq!(total(&program, 2, 3), 5);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert_eq!(
        said,
        [
            Outcome::Queued,
            Outcome::Restarting {
                reason:
                    "`Gauge` changed its fields while a closure passed to a dependency can still \
                         create the old version"
                        .to_owned()
            }
        ]
    );
    drop(maker);
}

/// A save taken at once gives what its admission said: here a callable
/// native code holds that still makes the old type restarts the program.
fn a_save_taken_at_once_says_its_admission_refused_it(universe: &Universe) {
    let entry = PathBuf::from("/universe-gauge-now/src/main.rs");
    let program = universe.program(entry, GAUGE, Vec::new()).unwrap();
    let maker = kept_maker();
    assert_eq!(
        program.replace_now(grown_gauge()),
        Outcome::Restarting {
            reason: "`Gauge` changed its fields while a closure passed to a dependency can still \
                     create the old version"
                .to_owned()
        }
    );
    assert_eq!(total(&program, 2, 3), 5);
    drop(maker);
}

/// Once native code drops the callable, the same save swaps in.
fn a_save_that_changes_a_type_nothing_holds_or_makes_swaps_in(universe: &Universe) {
    let entry = PathBuf::from("/universe-gauge-dropped/src/main.rs");
    let program = universe.program(entry, GAUGE, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    drop(kept_maker());
    assert_eq!(program.replace(grown_gauge()), Outcome::Queued);
    assert_eq!(total(&program, 2, 3), 5);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert_eq!(said, [Outcome::Queued, Outcome::Swapped]);
}

const INSET: &str = "// rawr
#[derive(Debug)]
struct Inset {
    width: f64,
}

static INSET: Inset = Inset { width: 1.0 };

pub fn total(a: i64, b: i64) -> i64 {
    let _ = INSET.width;
    a + b
}

fn main() {}
";

/// A static whose initializer and type's fields a save changes, then one
/// it removes with its type: each swaps in, as the old static's value is
/// no value the next generation holds (#2519, D862).
fn a_static_a_save_declares_otherwise_holds_no_value_of_its_type(universe: &Universe) {
    let entry = PathBuf::from("/universe-inset/src/main.rs");
    let program = universe.program(entry, INSET, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    assert_eq!(total(&program, 2, 3), 5);
    let grown = INSET
        .replace("    width: f64,\n", "    width: f64,\n    depth: f64,\n")
        .replace("Inset { width: 1.0 }", "Inset { width: 1.0, depth: 2.0 }");
    assert_eq!(program.replace(grown.as_str()), Outcome::Queued);
    assert_eq!(total(&program, 2, 3), 5);
    let removed = grown
        .replace(
            "#[derive(Debug)]\nstruct Inset {\n    width: f64,\n    depth: f64,\n}\n\n\
             static INSET: Inset = Inset { width: 1.0, depth: 2.0 };\n\n",
            "",
        )
        .replace("    let _ = INSET.width;\n", "");
    assert_eq!(program.replace(removed.as_str()), Outcome::Queued);
    assert_eq!(total(&program, 2, 3), 5);
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert_eq!(
        said,
        [
            Outcome::Queued,
            Outcome::Swapped,
            Outcome::Queued,
            Outcome::Swapped
        ]
    );
}

const WAITING: &str = "// rawr
pub async fn wait(gate: rawr::future::Future<i64>) -> i64 {
    let value = gate.await;
    value + 1
}

pub fn total(a: i64, b: i64) -> i64 {
    a + b
}

fn main() {}
";

/// A future suspended in `wait`, awaiting a native future that never
/// ends, keeps its frame across a save that leaves `wait` as it was. A
/// save that changes `wait` can't resume it, and restarts the program.
fn a_suspended_future_restarts_only_for_an_edit_to_its_function(universe: &Universe) {
    let entry = PathBuf::from("/universe-waiting/src/main.rs");
    let program = universe.program(entry, WAITING, Vec::new()).unwrap();
    let gate = future::Future::native(|| Box::pin(std::future::pending()));
    let mut waiting = program
        .call("wait", &mut [Dynamic::from(gate)])
        .unwrap()
        .cast::<future::Future>()
        .into_script();
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(waiting.poll_output(&mut cx).is_pending());

    let summed = WAITING.replace("a + b", "a + b + 1");
    assert_eq!(program.replace_now(summed.as_str()), Outcome::Swapped);
    assert_eq!(total(&program, 2, 3), 6);
    let edited = summed.replace("value + 1", "value + 2");
    assert_eq!(
        program.replace_now(edited.as_str()),
        Outcome::Restarting {
            reason: "`wait`, which a suspended future waits in, changed".to_owned()
        }
    );
    assert_eq!(total(&program, 2, 3), 6);

    // Once the future is gone, nothing waits in `wait`.
    drop(waiting);
    let edited = summed.replace("value + 1", "value + 3");
    assert_eq!(program.replace_now(edited.as_str()), Outcome::Swapped);
}

/// A future suspended in `wait` resumes at its `.await` after a save that
/// adds a line to a function above it, which moves `wait` down the file:
/// it goes on from the point it waited at, with the locals it held (#2126).
fn a_suspended_future_resumes_where_it_waited_after_its_function_moves(universe: &Universe) {
    let entry = PathBuf::from("/universe-moving/src/main.rs");
    let text = WAITING.replacen(
        "// rawr\n",
        "// rawr\npub fn before(a: i64) -> i64 {\n    a\n}\n",
        1,
    );
    let program = universe.program(entry, text.as_str(), Vec::new()).unwrap();
    let mut opened = false;
    let gate = future::Future::native(move || {
        Box::pin(std::future::poll_fn(move |cx| {
            if std::mem::replace(&mut opened, true) {
                let output: future::Finish = Box::new(|| Ok(Dynamic::from(41_i64)));
                std::task::Poll::Ready(output)
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }))
    });
    let mut waiting = program
        .call("wait", &mut [Dynamic::from(gate)])
        .unwrap()
        .cast::<future::Future>()
        .into_script();
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(waiting.poll_output(&mut cx).is_pending());

    let moved = text.replace("    a\n}", "    let b = a;\n    b\n}");
    assert_eq!(program.replace_now(moved.as_str()), Outcome::Swapped);
    let std::task::Poll::Ready(output) = waiting.poll_output(&mut cx) else {
        panic!("the gate opens at the second poll");
    };
    assert_eq!(output.unwrap().as_int(), Ok(42));
}

const SPAWNING: &str = "// rawr
pub fn spawn(gate: rawr::future::Future<i64>) -> impl std::future::Future<Output = i64> {
    async move {
        let value = gate.await;
        value + 1
    }
}

fn main() {}
";

/// A future suspended in an async block that a function which isn't
/// async returns: a save that changes the block restarts the program, and
/// the reason says the future waits in the block, not in the function.
fn a_restart_for_an_edited_async_block_names_the_block(universe: &Universe) {
    let entry = PathBuf::from("/universe-spawning/src/main.rs");
    let program = universe.program(entry, SPAWNING, Vec::new()).unwrap();
    let gate = future::Future::native(|| Box::pin(std::future::pending()));
    let mut waiting = program
        .call("spawn", &mut [Dynamic::from(gate)])
        .unwrap()
        .cast::<future::Future>()
        .into_script();
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(waiting.poll_output(&mut cx).is_pending());

    let edited = SPAWNING.replace("value + 1", "value + 2");
    assert_eq!(
        program.replace_now(edited.as_str()),
        Outcome::Restarting {
            reason: "an async block in `spawn`, which a suspended future waits in, changed"
                .to_owned()
        }
    );
}

const STEPPING: &str = "// rawr
pub async fn ticks(gate: rawr::future::Future<i64>) -> i64 {
    let value = gate.await;
    step(value)
}

pub fn step(value: i64) -> i64 {
    value + 1
}

fn main() {}
";

/// A native future that is pending at its first poll and gives `value` at
/// its second.
fn opening(value: i64) -> future::Future {
    let mut opened = false;
    future::Future::native(move || {
        Box::pin(std::future::poll_fn(move |cx| {
            if std::mem::replace(&mut opened, true) {
                let output: future::Finish = Box::new(move || Ok(Dynamic::from(value)));
                std::task::Poll::Ready(output)
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }))
    })
}

/// A future suspended in `ticks`, while nothing else calls into the
/// program: a save to `step`, queued for the owner, is admitted when the
/// future resumes, and the step it resumes in runs the new `step`.
fn a_suspended_future_resumes_in_a_save_queued_while_it_waited(universe: &Universe) {
    let entry = PathBuf::from("/universe-stepping/src/main.rs");
    let program = universe.program(entry, STEPPING, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    let mut waiting = program
        .call("ticks", &mut [Dynamic::from(opening(41))])
        .unwrap()
        .cast::<future::Future>()
        .into_script();
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(waiting.poll_output(&mut cx).is_pending());

    let edited = STEPPING.replace("value + 1", "value + 10");
    assert_eq!(program.replace(edited.as_str()), Outcome::Queued);
    let std::task::Poll::Ready(output) = waiting.poll_output(&mut cx) else {
        panic!("the gate opens at the second poll");
    };
    assert_eq!(output.unwrap().as_int(), Ok(51));
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert_eq!(said, [Outcome::Queued, Outcome::Swapped]);
}

/// A save compiled while no future waits in `ticks`, which changes it: a
/// future that suspends in `ticks` before the owner takes the save can't
/// resume in it, so the owner refuses it where the future resumes.
fn a_future_that_suspended_since_a_save_compiled_refuses_it_at_its_resumption(universe: &Universe) {
    let entry = PathBuf::from("/universe-stepping-late/src/main.rs");
    let program = universe.program(entry, STEPPING, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let mut waiting = {
        // Inside a call from native code, nothing admits the save.
        let _entry = future::entry();
        let edited = STEPPING.replace("let value = gate.await;", "let value = gate.await + 1;");
        assert_eq!(program.replace(edited.as_str()), Outcome::Queued);
        let mut waiting = program
            .call("ticks", &mut [Dynamic::from(opening(41))])
            .unwrap()
            .cast::<future::Future>()
            .into_script();
        assert!(waiting.poll_output(&mut cx).is_pending());
        waiting
    };
    let std::task::Poll::Ready(output) = waiting.poll_output(&mut cx) else {
        panic!("the gate opens at the second poll");
    };
    assert_eq!(output.unwrap().as_int(), Ok(42));
    let said = outcomes.try_iter().collect::<Vec<_>>();
    assert_eq!(
        said,
        [
            Outcome::Queued,
            Outcome::Restarting {
                reason: "`ticks`, which a suspended future waits in, changed".to_owned()
            }
        ]
    );
}

const TALLY: &str = "// rawr
pub struct Tally {
    pub count: i64,
    pub ticks: i64,
}

pub fn start() -> Tally {
    Tally { count: 0, ticks: 0 }
}

pub fn tick(tally: &mut Tally) -> i64 {
    tally.count += 1;
    tally.ticks += 1;
    tally.count
}

fn main() {}
";

/// `tick` of the value `state` holds, as native code lends a proxy's value
/// `&mut` to a script function.
fn tick(program: &super::Program, state: &mut rawr_runtime::crossing::Proxy) -> i64 {
    let mut arguments = [state.lend_mut()];
    let ticked = program.call("tick", &mut arguments).unwrap();
    let [value] = arguments;
    state.restore(value);
    ticked.as_int().unwrap()
}

/// The last outcome a program said, once a call admitted what it queued.
fn last(outcomes: &std::sync::mpsc::Receiver<Outcome>) -> Option<Outcome> {
    outcomes.try_iter().last()
}

/// A value native code holds in a proxy, as a native generic `run` holds
/// its state, takes each save's fields in place: a new field takes its
/// type's `Default`, an order change is free and a removed field drops,
/// and the count goes on from where it was (#2026).
fn a_held_value_keeps_its_fields_across_saves_that_add_reorder_and_remove(universe: &Universe) {
    let entry = PathBuf::from("/universe-tally/src/main.rs");
    let program = universe.program(entry, TALLY, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    let mut state = rawr_runtime::crossing::Proxy::new(program.call("start", &mut []).unwrap());
    for count in 1..=3 {
        assert_eq!(tick(&program, &mut state), count);
    }

    // A new field, read by the new code: its `Default` is 0.
    let gained = TALLY
        .replace("pub ticks: i64,", "pub ticks: i64,\n    pub best: i64,")
        .replace(
            "Tally { count: 0, ticks: 0 }",
            "Tally { count: 0, ticks: 0, best: 0 }",
        )
        .replace(
            "    tally.count\n",
            "    tally.best += 10;\n    tally.count * 1000 + tally.best\n",
        );
    assert_eq!(program.replace(gained.as_str()), Outcome::Queued);
    assert_eq!(tick(&program, &mut state), 4_010);
    assert_eq!(last(&outcomes), Some(Outcome::Swapped));

    // The fields in another order.
    let reordered = gained.replace(
        "    pub count: i64,\n    pub ticks: i64,\n    pub best: i64,",
        "    pub best: i64,\n    pub count: i64,\n    pub ticks: i64,",
    );
    assert_ne!(reordered, gained);
    assert_eq!(program.replace(reordered.as_str()), Outcome::Queued);
    assert_eq!(tick(&program, &mut state), 5_020);
    assert_eq!(last(&outcomes), Some(Outcome::Swapped));

    // `ticks` removed.
    let removed = reordered
        .replace("    pub ticks: i64,\n", "")
        .replace(", ticks: 0", "")
        .replace("    tally.ticks += 1;\n", "");
    assert_eq!(program.replace(removed.as_str()), Outcome::Queued);
    assert_eq!(tick(&program, &mut state), 6_030);
    assert_eq!(last(&outcomes), Some(Outcome::Swapped));
}

/// A new field whose type has no `Default` can't be filled in a value that
/// lives: the save is refused, naming it, and the running program keeps
/// its state (#2026).
fn a_new_field_without_a_default_refuses_a_save_a_held_value_would_take(universe: &Universe) {
    let entry = PathBuf::from("/universe-tally-undefaulted/src/main.rs");
    let source = TALLY.replace(
        "pub struct Tally",
        "pub struct Label(i64);\n\npub struct Tally",
    );
    let program = universe
        .program(entry, source.as_str(), Vec::new())
        .unwrap();
    let outcomes = program.outcomes();
    let mut state = rawr_runtime::crossing::Proxy::new(program.call("start", &mut []).unwrap());
    assert_eq!(tick(&program, &mut state), 1);
    let labeled = source
        .replace("pub ticks: i64,", "pub ticks: i64,\n    pub label: Label,")
        .replace(
            "Tally { count: 0, ticks: 0 }",
            "Tally { count: 0, ticks: 0, label: Label(0) }",
        );
    assert_eq!(program.replace(labeled), Outcome::Queued);
    assert_eq!(tick(&program, &mut state), 2);
    assert_eq!(
        last(&outcomes),
        Some(Outcome::Restarting {
            reason: "`Tally` gained `label`, whose type has no `Default`".to_owned()
        })
    );
}

/// A live value in a variant a save removes has nothing to become: the
/// save is refused, naming the variant (#2026). One in a variant the save
/// keeps takes the new variants in place.
fn a_held_value_in_a_removed_variant_refuses_the_save(universe: &Universe) {
    const MODE: &str = "// rawr
pub enum Mode {
    On,
    Off,
}

pub fn off() -> Mode {
    Mode::Off
}

pub fn named(mode: &Mode) -> i64 {
    match mode {
        Mode::On => 1,
        Mode::Off => 2,
    }
}

fn main() {}
";
    let entry = PathBuf::from("/universe-mode/src/main.rs");
    let program = universe.program(entry, MODE, Vec::new()).unwrap();
    let outcomes = program.outcomes();
    let state = rawr_runtime::crossing::Proxy::new(program.call("off", &mut []).unwrap());
    let named = |program: &super::Program| {
        program
            .call("named", &mut [state.lend()])
            .unwrap()
            .as_int()
            .unwrap()
    };
    assert_eq!(named(&program), 2);
    let removed = MODE
        .replace("    Off,\n", "")
        .replace("Mode::Off\n", "Mode::On\n")
        .replace("        Mode::Off => 2,\n", "");
    assert_eq!(program.replace(removed), Outcome::Queued);
    assert_eq!(named(&program), 2);
    assert_eq!(
        last(&outcomes),
        Some(Outcome::Restarting {
            reason: "a live `Mode` is `Off`, which the save removed".to_owned()
        })
    );
    // A new variant beside the one the value is in swaps in.
    let grown = MODE.replace("    Off,\n", "    Off,\n    Idle,\n").replace(
        "        Mode::Off => 2,\n",
        "        Mode::Off => 20,\n        Mode::Idle => 3,\n",
    );
    assert_eq!(program.replace(grown), Outcome::Queued);
    assert_eq!(named(&program), 20);
    assert_eq!(last(&outcomes), Some(Outcome::Swapped));
}

/// A host whose program runs on a thread of the test's: a wait blocks that
/// thread until a wake, as a page suspends `main`'s stack until its next
/// request.
#[cfg(feature = "browser-debugger")]
struct Suspending {
    woken: std::sync::Mutex<bool>,
    changed: std::sync::Condvar,
}

#[cfg(feature = "browser-debugger")]
impl crate::inspect::Host for std::sync::Arc<Suspending> {
    fn can_wait(&self) -> bool {
        true
    }

    fn wait(&self) -> Result<(), String> {
        let woken = self.woken.lock().unwrap();
        let mut woken = self.changed.wait_while(woken, |woken| !*woken).unwrap();
        *woken = false;
        Ok(())
    }

    fn wake(&self) {
        *self.woken.lock().unwrap() = true;
        self.changed.notify_all();
    }
}

#[cfg(feature = "browser-debugger")]
const DEBUGGED: &str = "// rawr
fn inner(depth: i64) -> i64 {
    let deep = depth * 2;
    deep
}

fn outer(turn: i64) -> i64 {
    let total = inner(turn) + 1;
    total
}

fn main() {
    let mut turn = 0;
    while turn < 3 {
        turn += 1;
        outer(turn);
    }
}
";

/// A program a universe runs under a hosted debugger, as a page's runs
/// (D1057.5): a breakpoint on a line, its text read from the files the
/// program compiled from, pauses `main`'s loop two calls deep, where code
/// is evaluated, a step goes on a line and a continue lets the loop pause
/// again on its next turn.
#[cfg(feature = "browser-debugger")]
#[test]
fn a_debugged_program_pauses_two_calls_deep_and_evaluates_where_it_is() {
    use serde_json::json;
    let host = std::sync::Arc::new(Suspending {
        woken: std::sync::Mutex::new(false),
        changed: std::sync::Condvar::new(),
    });
    let inspector = crate::inspect::Inspector::hosted(host, |_: &serde_json::Value| {});
    let ask = |request: serde_json::Value| {
        let (reply, answer) = std::sync::mpsc::channel();
        inspector.ask(&request, move |value| {
            let _ = reply.send(value);
        });
        answer.recv().unwrap()
    };
    let file = "/universe-debugged/src/main.rs";
    let (loaded, ready) = std::sync::mpsc::channel();
    let (go, started) = std::sync::mpsc::channel::<()>();
    let attached = inspector.clone();
    let running = std::thread::spawn(move || {
        let mut universe = Universe::new(&Plain, Access::none()).unwrap();
        assert!(universe.attach(attached));
        let program = universe
            .program(PathBuf::from(file), DEBUGGED, Vec::new())
            .unwrap();
        loaded.send(()).unwrap();
        started.recv().unwrap();
        program.run()
    });
    ready.recv().unwrap();
    let set = ask(json!({ "op": "break", "file": file, "line": 3 }));
    assert!(set.get("error").is_none(), "{set}");
    assert_eq!(set["set"]["text"], "let deep = depth * 2;", "{set}");
    go.send(()).unwrap();
    let paused = ask(json!({ "name": "nothing" }));
    assert_eq!(paused["paused"]["line"], 3, "{paused}");
    assert_eq!(paused["depth"], 3, "{paused}");
    let evaluated = ask(json!({ "op": "eval", "code": "depth + 1" }));
    assert_eq!(evaluated["value"], "2", "{evaluated}");
    let step = ask(json!({ "op": "step", "kind": "over" }));
    assert_eq!(step["paused"]["line"], 4, "{step}");
    let deep = ask(json!({ "name": "deep" }));
    assert_eq!(deep["bindings"][0]["value"], "2", "{deep}");
    assert_eq!(ask(json!({ "op": "continue" })), json!({ "paused": null }));
    // Only a pause answers a name the program never binds.
    let again = ask(json!({ "name": "nothing" }));
    assert_eq!(again["paused"]["line"], 3, "{again}");
    let again = ask(json!({ "name": "depth" }));
    assert_eq!(again["bindings"][0]["value"], "2", "{again}");
    ask(json!({ "op": "clear" }));
    assert_eq!(ask(json!({ "op": "continue" })), json!({ "paused": null }));
    assert_eq!(running.join().unwrap(), 0);
}

/// A program a hosted debugger holds at its start, as a page holds one
/// while it sets its breakpoints (#2304): it waits through its host for
/// the release, and a breakpoint set meanwhile on its first statement
/// pauses it there.
#[cfg(feature = "browser-debugger")]
#[test]
fn a_held_program_waits_through_its_host_for_the_release() {
    use serde_json::json;
    let host = std::sync::Arc::new(Suspending {
        woken: std::sync::Mutex::new(false),
        changed: std::sync::Condvar::new(),
    });
    let inspector = crate::inspect::Inspector::hosted(host, |_: &serde_json::Value| {});
    let ask = |request: serde_json::Value| {
        let (reply, answer) = std::sync::mpsc::channel();
        inspector.ask(&request, move |value| {
            let _ = reply.send(value);
        });
        answer.recv().unwrap()
    };
    let file = "/universe-held/src/main.rs";
    inspector.hold();
    let attached = inspector.clone();
    let (loaded, ready) = std::sync::mpsc::channel();
    let running = std::thread::spawn(move || {
        let mut universe = Universe::new(&Plain, Access::none()).unwrap();
        assert!(universe.attach(attached));
        let program = universe
            .program(PathBuf::from(file), DEBUGGED, Vec::new())
            .unwrap();
        loaded.send(()).unwrap();
        program.run()
    });
    ready.recv().unwrap();
    let set = ask(json!({ "op": "break", "file": file, "line": 13 }));
    assert_eq!(set["set"]["text"], "let mut turn = 0;", "{set}");
    assert_eq!(ask(json!({ "op": "release" })), json!({ "released": true }));
    let paused = ask(json!({ "name": "nothing" }));
    assert_eq!(paused["paused"]["line"], 13, "{paused}");
    assert_eq!(paused["paused"]["reason"], "breakpoint", "{paused}");
    ask(json!({ "op": "clear" }));
    assert_eq!(ask(json!({ "op": "continue" })), json!({ "paused": null }));
    assert_eq!(running.join().unwrap(), 0);
}

#[cfg(feature = "browser-debugger")]
const UPDATED: &str = "// rawr
struct Counter {
    value: i64,
}

impl Counter {
    fn update(&mut self, step: i64) {
        match step {
            1 => {
                self.value += step;
            }
            _ => {}
        }
    }
}

macro_rules! reader {
    () => {
        impl Counter {
            fn read(&self) -> i64 {
                self.value
            }
        }
    };
}

reader!();

fn main() {
    let mut counter = Counter { value: 0 };
    counter.update(1);
    println!(\"{}\", counter.read());
}
";

/// Code a page evaluates where a universe's program is paused in a method
/// (#2353): an assignment through `self`, with and without its `;`, runs
/// in the paused frame, and a refused one points at the code as written.
/// The file's macro call has its expansion laid out past the file's own
/// lines, as a crate macro's is in a page's program.
#[cfg(feature = "browser-debugger")]
#[test]
fn a_debugged_method_assigns_through_self_where_it_is_paused() {
    use serde_json::json;
    let host = std::sync::Arc::new(Suspending {
        woken: std::sync::Mutex::new(false),
        changed: std::sync::Condvar::new(),
    });
    let inspector = crate::inspect::Inspector::hosted(host, |_: &serde_json::Value| {});
    let ask = |request: serde_json::Value| {
        let (reply, answer) = std::sync::mpsc::channel();
        inspector.ask(&request, move |value| {
            let _ = reply.send(value);
        });
        answer.recv().unwrap()
    };
    let file = "/universe-updated/src/main.rs";
    inspector.hold();
    let attached = inspector.clone();
    let (loaded, ready) = std::sync::mpsc::channel();
    let running = std::thread::spawn(move || {
        let mut universe = Universe::new(&Plain, Access::none()).unwrap();
        assert!(universe.attach(attached));
        let program = universe
            .program(PathBuf::from(file), UPDATED, Vec::new())
            .unwrap();
        loaded.send(()).unwrap();
        program.run()
    });
    ready.recv().unwrap();
    let set = ask(json!({ "op": "break", "file": file, "line": 10 }));
    assert_eq!(set["set"]["text"], "self.value += step;", "{set}");
    ask(json!({ "op": "release" }));
    let paused = ask(json!({ "name": "nothing" }));
    assert_eq!(paused["paused"]["line"], 10, "{paused}");
    let bare = ask(json!({ "op": "eval", "code": "self.value = 100" }));
    assert_eq!(bare["value"], "()", "{bare}");
    let read = ask(json!({ "op": "eval", "code": "self.value" }));
    assert_eq!(read["value"], "100", "{read}");
    let ended = ask(json!({ "op": "eval", "code": "self.value = 7;" }));
    assert_eq!(ended["value"], "()", "{ended}");
    let refused = ask(json!({ "op": "eval", "code": "self.value = \"a\";" }));
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(error.starts_with("error[E0308]"), "{refused}");
    assert!(error.contains("<eval>:1:14"), "{refused}");
    ask(json!({ "op": "clear" }));
    assert_eq!(ask(json!({ "op": "continue" })), json!({ "paused": null }));
    assert_eq!(running.join().unwrap(), 0);
}
