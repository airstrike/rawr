/// A tick no picker holds, which `picked` re-exports by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tick(pub u16);

/// The first tick.
#[must_use]
pub fn first() -> Tick {
    Tick(1)
}
