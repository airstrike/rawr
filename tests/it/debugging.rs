#![cfg(feature = "debugging")]
use rawr_runtime::{Engine, INT};

use rawr::package::Compiler;
use rawr_runtime::Map;

#[test]
fn test_debugger_state() {
    let mut engine = Engine::new();

    // The API is marked deprecated only as volatile.
    #[allow(deprecated)]
    engine.register_debugger(
        |_, mut debugger| {
            // Say, use an object map for the debugger state
            let mut state = Map::new();
            // Initialize properties
            state.insert("hello".into(), (42 as INT).into());
            state.insert("foo".into(), false.into());
            debugger.set_state(state);
            debugger
        },
        |mut context, _, _, _, _| {
            // Print debugger state - which is an object map
            println!("Current state = {}", context.global_runtime_state().debugger().state());

            // Modify state
            let mut state = context.global_runtime_state_mut().debugger_mut().state_mut().as_map_mut().unwrap();
            let hello = state.get("hello").unwrap().as_int().unwrap();
            state.insert("hello".into(), (hello + 1).into());
            state.insert("foo".into(), true.into());
            state.insert("something_new".into(), "hello, world!".into());

            // Continue with debugging
            Ok(rawr_runtime::debugger::DebuggerCommand::StepInto)
        },
    );

    Compiler::new(&engine).run("let x = 42;").unwrap();
}
