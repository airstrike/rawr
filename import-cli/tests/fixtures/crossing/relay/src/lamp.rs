//! A lamp over a wick, as iced_renderer's fallback renderer is over its
//! backends: its impl of parts's `Shaded` is in this crate, beside the
//! type, where Rust's orphan rule puts it.

/// A wick, as iced_wgpu's renderer is one backend.
pub struct Wick;

impl crate::core::shade::Shaded for Wick {
    const SHADE: u8 = 2;
}

/// A lamp over a wick, as iced_renderer's fallback `Renderer<A, B>` is
/// over its backends, whose shade is its wick's.
pub struct Lamp<A>(std::marker::PhantomData<A>);

impl<A: crate::core::shade::Shaded> crate::core::shade::Shaded for Lamp<A> {
    const SHADE: u8 = A::SHADE;
}
