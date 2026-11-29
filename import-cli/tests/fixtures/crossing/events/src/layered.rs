//! Layers drawn over others, as iced_core's `overlay`: its child
//! `element` writes `&mut dyn widget::Operation` after `use crate::widget;`.

mod element;

pub use element::Element;

use crate::gauge;

/// A layer at a message type, as iced's `Overlay<Message, ..>`.
pub trait Layer<M> {
    /// Notes the layer in `operation`.
    fn operate(&mut self, _operation: &mut dyn gauge::Operation) {}
}
