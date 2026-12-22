//! A waker in the shape of iced_core's `shell::Waker`: a struct whose
//! private field holds a shared callable, which its crate's body builds
//! from a closure and native code calls.

use std::sync::Arc;

/// Something that wakes the runtime, as iced_core's `Waker`.
#[derive(Clone)]
pub struct Waker {
    wake: Arc<dyn Fn() + Send + Sync + 'static>,
}

impl Waker {
    /// A waker that calls `wake`, as iced_core's `Waker::new`.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: Arc::new(wake),
        }
    }

    /// Call the waker's callable.
    pub fn wake(&self) {
        (self.wake)();
    }
}

/// Wake `waker` from native code, which the build holds.
pub fn woken(waker: &Waker) {
    waker.wake();
}

/// A waker native code builds itself, as iced's runtime builds its own
/// `Waker`s: the build compiles a literal of the struct, which rustc
/// records.
pub fn quiet() -> Waker {
    Waker::new(|| {})
}

/// `label` once a waker built of a closure here has woken through native
/// code: the generic body runs from source at a type the build never held,
/// so its `Waker` is built from source in native storage.
pub fn waked<T: std::fmt::Display>(label: T) -> String {
    let waker = Waker::new(|| println!("woken"));
    woken(&waker);
    format!("{label} waked")
}
