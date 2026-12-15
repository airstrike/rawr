//! Several consts of one crate trait read in one body through its
//! parameter, as iced's `AutoScrollIcon::draw` reads `Renderer::ICON_FONT`
//! and four arrows, at a renderer over two backends whose impl gives each
//! as its first backend's, as iced's fallback renderer's does.

use crate::widgets::fallback;
use crate::widgets::open::{Narrow, Wide};

/// What a backend draws arrows with, as iced's `text::Renderer` with its
/// icon font and arrows.
pub trait Arrows {
    /// The size it draws them at, as `ICON_FONT`.
    const SIZE: u8;
    /// As `SCROLL_UP_ICON`.
    const UP: char;
    /// As `SCROLL_DOWN_ICON`.
    const DOWN: char;
    /// As `SCROLL_LEFT_ICON`.
    const LEFT: char;
    /// As `SCROLL_RIGHT_ICON`.
    const RIGHT: char;
}

impl Arrows for Wide {
    const SIZE: u8 = 12;
    const UP: char = '^';
    const DOWN: char = 'v';
    const LEFT: char = '<';
    const RIGHT: char = '>';
}

impl Arrows for Narrow {
    const SIZE: u8 = 8;
    const UP: char = 'n';
    const DOWN: char = 'u';
    const LEFT: char = '[';
    const RIGHT: char = ']';
}

/// A renderer over two backends draws arrows as its first does, as iced's
/// fallback renderer's `ICON_FONT` is `A::ICON_FONT`.
impl<A: Arrows, B: Arrows> Arrows for fallback::Renderer<A, B> {
    const SIZE: u8 = A::SIZE;
    const UP: char = A::UP;
    const DOWN: char = A::DOWN;
    const LEFT: char = A::LEFT;
    const RIGHT: char = A::RIGHT;
}

/// The arrows `R` draws, each read through its parameter in one body.
fn drawn<R: Arrows>() -> String {
    let size = R::SIZE;
    let up = R::UP;
    let down = R::DOWN;
    format!("{size} {up}{down}{}{}", R::LEFT, R::RIGHT)
}

/// `label` with the arrows the open renderer draws: generic, so a first
/// use runs it from source.
pub fn arrows(label: impl std::fmt::Display) -> String {
    format!("{label} {}", drawn::<crate::widgets::open::Renderer>())
}
