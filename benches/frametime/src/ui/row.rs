// rawr
//! Widgets side by side.

use super::{
    flex, Cursor, Defaults, Element, Event, Layout, Length, Limits, Shell, State, Tag, Tree, Widget,
};
use crate::renderer::{Alignment, Padding, Rectangle, Size};

/// Widgets side by side, as iced_widget's `Row`.
pub struct Row<W> {
    spacing: f32,
    padding: Padding,
    width: Length,
    height: Length,
    align: Alignment,
    children: Vec<W>,
}

impl<W> Row<W> {
    pub fn with_capacity(capacity: usize) -> Self {
        Row {
            spacing: 0.0,
            padding: Padding::ZERO,
            width: Length::Fit,
            height: Length::Fit,
            align: Alignment::Center,
            children: Vec::with_capacity(capacity),
        }
    }

    pub fn spacing(mut self, amount: f32) -> Self {
        self.spacing = amount;
        self
    }

    pub fn padding(mut self, amount: f32) -> Self {
        self.padding = Padding::new(amount);
        self
    }

    pub fn width(mut self, width: Length) -> Self {
        self.width = width;
        self
    }

    pub fn push(mut self, child: W) -> Self {
        self.children.push(child);
        self
    }
}

impl<W, Message, Theme, R> Widget<Message, Theme, R> for Row<W>
where
    W: Widget<Message, Theme, R>,
{
    fn tag(&self) -> Tag {
        Tag::Flex
    }

    fn state(&self) -> State {
        State::Flex(flex::Cache::default())
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut self.children);
        if self.width.is_fit() || self.height.is_fit() {
            for child in &self.children {
                let size = child.size();
                self.width = self.width.stack(size.width);
                self.height = self.height.cross(size.height);
            }
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &Limits) {
        tree.size = flex::resolve(
            flex::Axis::Horizontal,
            renderer,
            limits,
            self.width,
            self.height,
            self.padding,
            self.spacing,
            self.align,
            &mut tree.children,
            &mut self.children,
            tree.state.flex_mut(),
        );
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
        if let Some(_clipped) = layout.bounds().intersection(viewport) {
            for (child, state) in self.children.iter().zip(tree.children.iter()) {
                let child_layout = layout.child(state);
                if child_layout.bounds().intersects(viewport) {
                    child.draw(
                        state,
                        renderer,
                        theme,
                        style,
                        child_layout,
                        cursor,
                        viewport,
                    );
                }
            }
        }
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
        for (child, state) in self.children.iter_mut().zip(tree.children.iter_mut()) {
            let child_layout = layout.child(state);
            child.update(
                state,
                event,
                child_layout,
                cursor,
                renderer,
                shell,
                viewport,
            );
        }
    }
}

impl<'a, Message, Theme, R, W> From<Row<W>> for Element<'a, Message, Theme, R>
where
    W: Widget<Message, Theme, R> + 'a,
    Message: 'a,
    Theme: 'a,
    R: 'a,
{
    fn from(row: Row<W>) -> Self {
        Element::new(row)
    }
}
