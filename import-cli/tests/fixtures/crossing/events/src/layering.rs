//! A widget that draws in a layer of its theme, in the shape of iced's
//! `AutoScrollIcon::draw`, which calls `renderer.with_layer(bounds,
//! |renderer| ..)`: `with_layer` is a provided method of the theme's trait
//! that takes a closure, and the theme's impl leaves it to the trait. No
//! native code calls it.

use crate::widgets::Widget;

/// What a theme draws layers with, as iced_core's `Renderer`.
pub trait Layers {
    /// The ink the theme draws at `depth`.
    fn ink(&self, depth: u16) -> String;

    /// `f` of the theme in a layer one deeper than `depth`, as iced's
    /// `Renderer::with_layer` runs its closure inside a new layer.
    fn with_layer(&mut self, depth: u16, f: impl FnOnce(&mut Self, u16)) {
        f(self, depth + 1);
    }
}

impl Layers for crate::Theme {
    fn ink(&self, depth: u16) -> String {
        format!("{}@{depth}", self.name())
    }
}

/// `content` drawn `depth` layers deep, which holds a callback rawr's
/// floor holds no value of, as iced's `Scrollable` holds its `on_scroll`:
/// the floor holds it at no instance, so its body runs from source.
pub struct Layered<'a, Message, W> {
    content: W,
    depth: u16,
    on_layer: Option<Box<dyn Fn(u16) -> Message + 'a>>,
}

/// `content` drawn `depth` layers deep.
pub fn layered<'a, Message, W>(depth: u16, content: W) -> Layered<'a, Message, W> {
    Layered {
        content,
        depth,
        on_layer: None,
    }
}

impl<Message, W, Theme, Renderer> Widget<Message, Theme, Renderer> for Layered<'_, Message, W>
where
    W: Widget<Message, Theme, Renderer>,
    Theme: Layers + Default,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut theme = Theme::default();
        let mut marks = Vec::new();
        theme.with_layer(self.depth, |theme, depth| marks.push(theme.ink(depth)));
        labels.push(format!("layered {}", marks.join(",")));
        self.content.labels(labels);
    }

    fn press(&self, label: &str) -> Option<Message> {
        match &self.on_layer {
            Some(on_layer) if label == "layer" => Some(on_layer(self.depth)),
            _ => self.content.press(label),
        }
    }
}
