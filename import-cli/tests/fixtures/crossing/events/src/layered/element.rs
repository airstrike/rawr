//! A generic layer, as iced_core's `overlay::Element`, and the layer its
//! `map` makes, whose impl names the operation through its module.

use std::marker::PhantomData;

pub use crate::layered::Layer;

use crate::gauge;
use crate::layered::Vector;

/// A layer at the message `M`, as iced's `overlay::Element`.
pub struct Element<L, M> {
    layer: L,
    message: PhantomData<M>,
}

impl<L: Layer<M>, M> Element<L, M> {
    /// An element of `layer`.
    pub fn new(layer: L) -> Self {
        Self {
            layer,
            message: PhantomData,
        }
    }

    /// What an operation over the element's layer notes.
    pub fn collected(&mut self) -> Vec<String> {
        gauge::operation::collected(&mut |operation| self.layer.operate(operation))
    }

    /// The element under `label`, as iced's `Element::map` wraps its
    /// overlay in a `Map`.
    pub fn map(self, label: &'static str) -> Element<Map<L>, M> {
        Element {
            layer: Map {
                content: self.layer,
                label,
            },
            message: PhantomData,
        }
    }
}

/// The layer `map` makes, as iced's `overlay::Map`.
pub struct Map<L> {
    content: L,
    label: &'static str,
}

impl<L: Layer<M>, M> Layer<M> for Map<L> {
    fn operate(&mut self, operation: &mut dyn gauge::Operation) {
        // A variant through the module's re-export of its private child's
        // enum, as iced_core's `Shell::new` writes
        // `window::RedrawRequest::Wait`.
        // A block's `use` of a module and its item, which an impl the
        // block declares names in its header, as iced_widget's `opaque`
        // writes `use crate::core::widget::tree::{self, Tree};` and its
        // `Opaque`'s `fn tag(&self) -> tree::Tag`.
        use crate::gauge::operation::{self, Collect};
        struct Tally;
        impl Tally {
            fn kept(&self, collect: Collect) -> operation::Collect {
                collect
            }
        }
        let _kept = Tally::kept;
        // A body's path through a block's `use` of a module, as `opaque`'s
        // `mouse::Interaction::None` after its `use crate::core::mouse;`.
        use crate::plane;
        let _moved = plane::Vector::new(1.0_f32, 0.0);
        let level = gauge::Level::Under;
        let _shift = Vector::new(0.0_f32, 0.0);
        operation.note(&format!("{level:?}"));
        gauge::deeper(&self.content, operation, self.label);
        gauge::operation::twice(&self.content, operation, "twice");
        self.content.operate(operation);
    }
}
