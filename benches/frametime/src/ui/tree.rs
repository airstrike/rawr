// rawr
//! What a widget keeps between frames, and its layout.

use super::{flex, Press, Widget};
use crate::renderer::{Paragraph, Size, Vector};

/// What a widget keeps between frames, as iced_core's `tree::Tag`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tag {
    Stateless,
    Flex,
    Paragraph,
    Button,
}

/// A widget's state, as iced_core's `tree::State`.
#[derive(Debug)]
pub enum State {
    None,
    Flex(flex::Cache),
    Paragraph(Paragraph),
    Button(Press),
}

impl State {
    /// The flex cache, as `tree.state.downcast_mut::<flex::Cache>()`.
    pub fn flex_mut(&mut self) -> &mut flex::Cache {
        match self {
            State::Flex(cache) => cache,
            _ => panic!("the tree holds no flex cache"),
        }
    }

    /// The paragraph, as `tree.state.downcast_mut::<Paragraph>()`.
    pub fn paragraph_mut(&mut self) -> &mut Paragraph {
        match self {
            State::Paragraph(paragraph) => paragraph,
            _ => panic!("the tree holds no paragraph"),
        }
    }
}

/// A widget's state and its layout, as iced_core's `widget::Tree`.
#[derive(Debug)]
pub struct Tree {
    pub tag: Tag,
    pub state: State,
    pub translation: Vector,
    pub size: Size<f32>,
    pub children: Vec<Tree>,
}

impl Tree {
    pub fn empty() -> Tree {
        Tree {
            tag: Tag::Stateless,
            state: State::None,
            translation: Vector::ZERO,
            size: Size::ZERO,
            children: Vec::new(),
        }
    }

    pub fn new<Message, Theme, R>(widget: &dyn Widget<Message, Theme, R>) -> Tree {
        Tree {
            tag: widget.tag(),
            state: widget.state(),
            translation: Vector::ZERO,
            size: Size::ZERO,
            children: Vec::new(),
        }
    }

    pub fn diff<Message, Theme, R>(&mut self, new: &mut dyn Widget<Message, Theme, R>) {
        if self.tag != new.tag() {
            *self = Tree::new(&*new);
        }
        new.diff(self);
    }

    pub fn diff_children<Message, Theme, R, W>(&mut self, new_children: &mut [W])
    where
        W: Widget<Message, Theme, R>,
    {
        if self.children.len() > new_children.len() {
            self.children.truncate(new_children.len());
        }
        if self.children.len() < new_children.len() {
            self.children.extend(
                new_children[self.children.len()..]
                    .iter()
                    .map(|new| Tree::new::<Message, Theme, R>(new)),
            );
        }
        for (child, new) in self.children.iter_mut().zip(new_children.iter_mut()) {
            child.diff::<Message, Theme, R>(new);
        }
    }

    pub(super) fn is_pressed(&self) -> bool {
        match &self.state {
            State::Button(state) => state.is_pressed,
            _ => panic!("the tree holds no button state"),
        }
    }

    pub(super) fn set_pressed(&mut self, is_pressed: bool) {
        match &mut self.state {
            State::Button(state) => state.is_pressed = is_pressed,
            _ => panic!("the tree holds no button state"),
        }
    }
}
