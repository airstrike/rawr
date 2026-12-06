// rawr
//! The trait every widget implements.

use super::{Cursor, Defaults, Event, Layout, Length, Limits, Shell, State, Tag, Tree};
use crate::renderer::{Rectangle, Size};

/// A widget, as iced_core's `Widget`.
pub trait Widget<Message, Theme, R> {
    fn size(&self) -> Size<Length>;

    fn tag(&self) -> Tag {
        Tag::Stateless
    }

    fn state(&self) -> State {
        State::None
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.children.clear();
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &Limits);

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        style: &Defaults,
        layout: Layout,
        cursor: Cursor,
        viewport: &Rectangle,
    );

    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        _tree: &mut Tree,
        _event: &Event,
        _layout: Layout,
        _cursor: Cursor,
        _renderer: &R,
        _shell: &mut Shell<Message>,
        _viewport: &Rectangle,
    ) {
    }
}
