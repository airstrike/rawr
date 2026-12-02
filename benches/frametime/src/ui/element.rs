// rawr
//! Any widget, boxed.

use super::{Cursor, Defaults, Event, Layout, Length, Limits, Shell, State, Tag, Tree, Widget};
use crate::renderer::{Rectangle, Size};

/// Any widget, boxed, as iced_core's `Element`.
pub struct Element<'a, Message, Theme, R> {
    widget: Box<dyn Widget<Message, Theme, R> + 'a>,
}

impl<'a, Message, Theme, R> Element<'a, Message, Theme, R> {
    pub fn new(widget: impl Widget<Message, Theme, R> + 'a) -> Self {
        Element {
            widget: Box::new(widget),
        }
    }

    pub fn as_widget(&self) -> &dyn Widget<Message, Theme, R> {
        &*self.widget
    }

    pub fn as_widget_mut(&mut self) -> &mut dyn Widget<Message, Theme, R> {
        &mut *self.widget
    }
}

impl<Message, Theme, R> Widget<Message, Theme, R> for Element<'_, Message, Theme, R> {
    fn size(&self) -> Size<Length> {
        self.widget.size()
    }

    fn tag(&self) -> Tag {
        self.widget.tag()
    }

    fn state(&self) -> State {
        self.widget.state()
    }

    fn diff(&mut self, tree: &mut Tree) {
        self.widget.diff(tree);
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &Limits) {
        self.widget.layout(tree, renderer, limits);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        style: &Defaults,
        layout: Layout,
        cursor: Cursor,
        viewport: &Rectangle,
    ) {
        self.widget
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout,
        cursor: Cursor,
        renderer: &R,
        shell: &mut Shell<Message>,
        viewport: &Rectangle,
    ) {
        self.widget
            .update(tree, event, layout, cursor, renderer, shell, viewport);
    }
}
