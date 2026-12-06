// rawr
//! A button around a widget.

use super::{
    layout, style, Cursor, Defaults, Element, Event, Layout, Length, Limits, Shell, State, Tag,
    Theme, Tree, Widget,
};
use crate::renderer::{Color, Padding, Quad, Rectangle, Renderer, Size};

/// A button's state, as iced_widget's `button::State`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Press {
    pub(super) is_pressed: bool,
}

/// A button around `content`, as iced_widget's `Button`.
pub struct Button<'a, Message, W> {
    content: W,
    on_press: Option<Message>,
    width: Length,
    height: Length,
    padding: Padding,
    class: Box<dyn Fn(&Theme, style::Status) -> style::Button + 'a>,
    status: Option<style::Status>,
}

impl<'a, Message, W> Button<'a, Message, W> {
    /// A button around `content`.
    pub fn new(content: W) -> Self {
        Button {
            content,
            on_press: None,
            width: Length::Fit,
            height: Length::Fit,
            padding: Padding {
                top: 5.0,
                right: 10.0,
                bottom: 5.0,
                left: 10.0,
            },
            class: Box::new(style::primary),
            status: None,
        }
    }

    pub fn on_press(mut self, message: Message) -> Self {
        self.on_press = Some(message);
        self
    }

    pub fn width(mut self, width: Length) -> Self {
        self.width = width;
        self
    }
}

impl<'a, Message, W, R> Widget<Message, Theme, R> for Button<'a, Message, W>
where
    Message: Clone,
    W: Widget<Message, Theme, R>,
    R: Renderer,
{
    fn tag(&self) -> Tag {
        Tag::Button
    }

    fn state(&self) -> State {
        State::Button(Press::default())
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
        let size = self.content.size();
        self.width = self.width.stack(size.width);
        self.height = self.height.stack(size.height);
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &Limits) {
        let content = &mut self.content;
        layout::padded(
            tree,
            limits,
            self.width,
            self.height,
            self.padding,
            |tree, limits| {
                content.layout(tree, renderer, limits);
                tree.size
            },
        );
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
        let content_layout = layout.child(&tree.children[0]);
        self.content.update(
            &mut tree.children[0],
            event,
            content_layout,
            cursor,
            renderer,
            shell,
            viewport,
        );
        if shell.is_event_captured() {
            return;
        }
        match event {
            Event::ButtonPressed if self.on_press.is_some() => {
                if cursor.is_over(layout.bounds()) {
                    tree.set_pressed(true);
                    shell.capture_event();
                }
            }
            Event::ButtonReleased => {
                if let Some(on_press) = &self.on_press {
                    if tree.is_pressed() {
                        tree.set_pressed(false);
                        if cursor.is_over(layout.bounds()) {
                            shell.publish(on_press.clone());
                        }
                    }
                }
            }
            _ => {}
        }
        let current = if self.on_press.is_none() {
            style::Status::Disabled
        } else if cursor.is_over(layout.bounds()) {
            if tree.is_pressed() {
                style::Status::Pressed
            } else {
                style::Status::Hovered
            }
        } else {
            style::Status::Active
        };
        if let Event::RedrawRequested = event {
            self.status = Some(current);
        } else if self.status.is_some_and(|status| status != current) {
            shell.request_redraw();
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        _style: &Defaults,
        layout: Layout,
        cursor: Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let content_tree = &tree.children[0];
        let content_layout = layout.child(content_tree);
        let style = (self.class)(theme, self.status.unwrap_or(style::Status::Disabled));
        if style.background.is_some() || style.border.width > 0.0 {
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: style.border,
                },
                style.background.unwrap_or(Color::TRANSPARENT),
            );
        }
        self.content.draw(
            content_tree,
            renderer,
            theme,
            &Defaults {
                text_color: style.text_color,
            },
            content_layout,
            cursor,
            viewport,
        );
    }
}

impl<'a, Message, W, R> From<Button<'a, Message, W>> for Element<'a, Message, Theme, R>
where
    Message: Clone + 'a,
    W: Widget<Message, Theme, R> + 'a,
    R: Renderer + 'a,
{
    fn from(button: Button<'a, Message, W>) -> Self {
        Element::new(button)
    }
}
