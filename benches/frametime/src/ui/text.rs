// rawr
//! A piece of text.

use std::borrow::Cow;

use super::{
    layout, style, Cursor, Defaults, Element, Layout, Length, Limits, State, Tag, Theme, Tree,
    Widget,
};
use crate::renderer::{Alignment, Paragraph, Rectangle, Renderer, Size};

/// A text's layout settings, as iced_core's `text::Format`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Format {
    pub width: Length,
    pub height: Length,
    pub size: Option<f32>,
    pub line_height: Option<f32>,
}

impl Default for Format {
    fn default() -> Self {
        Format {
            width: Length::Fit,
            height: Length::Fit,
            size: None,
            line_height: None,
        }
    }
}

/// A piece of text, as iced_core's `Text`, styled by a boxed function of
/// the theme, as iced's `StyleFn`.
pub struct Text<'a> {
    fragment: Cow<'a, str>,
    format: Format,
    class: Box<dyn Fn(&Theme) -> style::Text + 'a>,
}

impl<'a> Text<'a> {
    /// `fragment` as text.
    pub fn new(fragment: impl ToString) -> Self {
        Text {
            fragment: Cow::Owned(fragment.to_string()),
            format: Format::default(),
            class: Box::new(|_theme: &Theme| style::Text::default()),
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.format.size = Some(size);
        self
    }

    pub fn width(mut self, width: Length) -> Self {
        self.format.width = width;
        self
    }
}

impl<Message, R> Widget<Message, Theme, R> for Text<'_>
where
    R: Renderer,
{
    fn size(&self) -> Size<Length> {
        Size::new(self.format.width, self.format.height)
    }

    fn tag(&self) -> Tag {
        Tag::Paragraph
    }

    fn state(&self) -> State {
        State::Paragraph(Paragraph::default())
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &Limits) {
        let format = self.format;
        let content: &str = &self.fragment;
        let paragraph = tree.state.paragraph_mut();
        let size = layout::sized(limits, format.width, format.height, |limits| {
            let bounds = limits.bounds();
            let size = format.size.unwrap_or_else(|| renderer.text_size());
            let line_height = format.line_height.unwrap_or_else(|| renderer.line_height());
            let _ = paragraph.update(content, size, line_height, bounds);
            paragraph.min_bounds()
        });
        tree.size = size;
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        style: &Defaults,
        layout: Layout,
        _cursor: Cursor,
        viewport: &Rectangle,
    ) {
        let State::Paragraph(paragraph) = &tree.state else {
            panic!("the tree holds no paragraph");
        };
        let appearance = (self.class)(theme);
        let anchor =
            layout
                .bounds()
                .anchor(paragraph.min_bounds(), Alignment::Start, Alignment::Start);
        renderer.fill_paragraph(
            paragraph,
            anchor,
            appearance.color.unwrap_or(style.text_color),
            *viewport,
        );
    }
}

impl<'a, Message, R> From<Text<'a>> for Element<'a, Message, Theme, R>
where
    R: Renderer + 'a,
{
    fn from(text: Text<'a>) -> Self {
        Element::new(text)
    }
}
