//! Rawr's snippets in a browser: the interpreter on wasm.
//!
//! [`run_text`] runs a snippet and returns its output as the `?play`
//! server's text result.
//!
//! The page calls these exports as site/src/scripts/web.ts's `WEB_PROTOCOL`
//! names them: a change a page on the other side of it can't call bumps it.
#![cfg(target_arch = "wasm32")]

mod text;

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
fn main() {
    console_error_panic_hook::set_once();
}

/// Run a snippet: its output as the server's JSON text result, or
/// `{"kind":"error","text":..}` when it does not compile.
#[wasm_bindgen]
pub fn run_text(code: &str) -> String {
    text::run(code)
}

/// Milliseconds on the host's clock since this thread first read it:
/// rawr's `Instant`, which reads `performance.now()` from the global
/// scope, a page's window or Node's, where no `window` is.
fn now() -> f64 {
    thread_local! {
        static ORIGIN: rawr_runtime::Instant = rawr_runtime::Instant::now();
    }
    ORIGIN.with(|origin| origin.elapsed().as_secs_f64() * 1000.0)
}
