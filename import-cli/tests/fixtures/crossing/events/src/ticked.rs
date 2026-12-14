//! Ticks the crate counts in a module's private static, as iced_widget's
//! `combo_box` counts its states' versions in `VERSION`. The crate's
//! concrete code ticks and reads it, and so does generic code each program
//! instantiates at its own types.

use std::fmt::Display;
use std::sync::atomic::{AtomicU64, Ordering};

/// How many ticks the crate has counted, by its own code or a program's.
static COUNT: AtomicU64 = AtomicU64::new(0);

/// The next tick, from 1, by the crate's own concrete code.
#[must_use]
pub fn tick_plain() -> u64 {
    COUNT.fetch_add(1, Ordering::SeqCst) + 1
}

/// The ticks so far, by the crate's own concrete code.
#[must_use]
pub fn count() -> u64 {
    COUNT.load(Ordering::SeqCst)
}

/// `value` with the next tick, from generic code: a program's own type
/// runs it from source, as iced's `combo_box::State::new` runs at the
/// program's options.
pub fn tick<T: Display>(value: T) -> String {
    let tick = COUNT.fetch_add(1, Ordering::SeqCst) + 1;
    format!("{value}#{tick}")
}
