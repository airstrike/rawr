//! How deep a note goes, in a private child its parent re-exports, as
//! iced_core's `window::redraw_request`.

/// A note's depth, as iced's `window::RedrawRequest`.
#[derive(Debug, Clone, Copy)]
pub enum Level {
    /// At the top.
    Top,
    /// Under another layer.
    Under,
}
