//! An event loop that calls its handler once per event, as winit's
//! `EventLoop::run_app` calls an `ApplicationHandler`, and futures's
//! `task` module: std's `Context`, `Poll` and `Waker` by a re-export, and a
//! waker that wakes nothing.

/// std's task types by a re-export, as futures's `task` module has them.
pub mod task {
    pub use core::task::{Context, Poll, Waker};

    /// A waker that wakes nothing, as futures's `task::noop_waker_ref`.
    pub fn noop_waker_ref() -> &'static Waker {
        Waker::noop()
    }
}

/// Calls `handler` with each event from 1 to `events`, as winit's event
/// loop calls its handler's `window_event`.
pub fn run<F: FnMut(i64)>(events: i64, mut handler: F) {
    for event in 1..=events {
        handler(event);
    }
}
