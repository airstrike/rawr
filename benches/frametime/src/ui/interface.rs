// rawr
//! A view's state tree, laid out and drawn each frame.

use super::{Cursor, Defaults, Element, Event, Layout, Limits, Shell, Tag, Theme, Tree};
use crate::renderer::{Point, Rectangle, Size};

/// The bounds of the `skip`th tree below `tree` (at `position`) whose tag
/// is `tag`, in tree order.
fn find(tree: &Tree, position: Point, tag: Tag, skip: &mut usize) -> Option<Rectangle> {
    if tree.tag == tag {
        if *skip == 0 {
            return Some(Rectangle::new(position, tree.size));
        }
        *skip -= 1;
    }
    for child in &tree.children {
        let found = find(child, position + child.translation, tag, skip);
        if found.is_some() {
            return found;
        }
    }
    None
}

/// How many widgets `tree` holds, itself included.
fn count(tree: &Tree) -> usize {
    let mut total = 1;
    for child in &tree.children {
        total += count(child);
    }
    total
}

/// A view's state tree, laid out and drawn each frame, as iced_runtime's
/// `UserInterface`.
pub struct Interface {
    root: Tree,
}

impl Interface {
    pub fn new() -> Interface {
        Interface {
            root: Tree::empty(),
        }
    }

    /// Reconciles the kept state with `root`, as `UserInterface::build`
    /// does before it lays it out.
    pub fn diff<Message, R>(&mut self, root: &mut Element<'_, Message, Theme, R>) {
        self.root.diff(root.as_widget_mut());
    }

    /// Lays `root` out `width` wide and as tall as it needs, as a
    /// scrollable lays out its content, so every widget gets its size.
    pub fn layout<Message, R>(
        &mut self,
        root: &mut Element<'_, Message, Theme, R>,
        renderer: &R,
        width: f32,
    ) {
        let limits = Limits::new(Size::ZERO, Size::new(width, f32::INFINITY));
        root.as_widget_mut()
            .layout(&mut self.root, renderer, &limits);
    }

    /// The root's layout.
    pub fn root_layout(&self) -> Layout {
        Layout::new(self.root.size)
    }

    /// Sends `events` to `root` and gives the messages its widgets publish.
    pub fn update<Message, R>(
        &mut self,
        root: &mut Element<'_, Message, Theme, R>,
        events: &[Event],
        cursor: Cursor,
        renderer: &R,
    ) -> Vec<Message> {
        let layout = Layout::new(self.root.size);
        let viewport = Rectangle::new(Point::ORIGIN, self.root.size);
        let mut messages = Vec::new();
        for event in events {
            let mut shell = Shell::new();
            root.as_widget_mut().update(
                &mut self.root,
                event,
                layout,
                cursor,
                renderer,
                &mut shell,
                &viewport,
            );
            messages.extend(shell.into_messages());
        }
        messages
    }

    /// Draws `root`: every widget, since the viewport covers the whole
    /// column, as a scrollable's content is laid out whole.
    pub fn draw<Message, R>(
        &self,
        root: &Element<'_, Message, Theme, R>,
        renderer: &mut R,
        theme: &Theme,
        cursor: Cursor,
    ) {
        let layout = Layout::new(self.root.size);
        let viewport = Rectangle::new(Point::ORIGIN, self.root.size);
        let style = Defaults {
            text_color: theme.text,
        };
        root.as_widget().draw(
            &self.root, renderer, theme, &style, layout, cursor, &viewport,
        );
    }

    /// The bounds of the `index`th button in tree order, to aim a click at.
    pub fn button_bounds(&self, index: usize) -> Option<Rectangle> {
        let mut skip = index;
        find(&self.root, Point::ORIGIN, Tag::Button, &mut skip)
    }

    /// How many widgets the last view laid out.
    pub fn widgets(&self) -> usize {
        count(&self.root)
    }
}
