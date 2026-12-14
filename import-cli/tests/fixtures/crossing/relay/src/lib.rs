//! A crate that only re-exports `parts`, as iced_winit re-exports
//! iced_core as `core`: only `events` depends on it.

pub use parts as core;

/// A wick, as iced_wgpu's renderer is one backend.
pub struct Wick;

impl core::shade::Shaded for Wick {
    const SHADE: u8 = 2;
}

/// A lamp over a wick, as iced_renderer's fallback `Renderer<A, B>` is
/// over its backends, whose shade is its wick's.
pub struct Lamp<A>(std::marker::PhantomData<A>);

impl<A: core::shade::Shaded> core::shade::Shaded for Lamp<A> {
    const SHADE: u8 = A::SHADE;
}
