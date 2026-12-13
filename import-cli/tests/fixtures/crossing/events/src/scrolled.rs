//! A widget in the shape of iced's `Scrollable`: a generic struct with
//! private fields, one of them a boxed callback rawr's floor holds no
//! value of, whose `Widget` impl keeps its scroll in private types only
//! generic code holds: `State` holds a `Segment` and an `Interact`, which
//! holds a `Content`, a name a public enum's variant shares, as iced's
//! `Source::Content` beside its private `Content`.

use crate::widgets::Widget;

/// A scroller of `content`, as iced's `Scrollable<'a, Message, W>`.
pub struct Scroller<'a, Message, W> {
    content: W,
    offset: u16,
    on_scroll: Option<Box<dyn Fn(u16) -> Message + 'a>>,
}

/// A scroller of `content` at its start, as iced's `scrollable(content)`.
pub fn scroller<'a, Message, W>(content: W) -> Scroller<'a, Message, W> {
    Scroller {
        content,
        offset: 0,
        on_scroll: None,
    }
}

/// Why a scroller scrolled, as iced's `scrollable::Source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Action,
    Content,
}

/// Where the content is under the cursor.
struct Content {
    cursor: u16,
}

/// What an event does to the scroller.
struct Interact {
    content: Option<Content>,
}

/// The visible part of the content.
struct Segment {
    start: u16,
    length: u16,
}

/// The scroller's state.
struct State {
    segment: Segment,
    interact: Interact,
}

impl State {
    fn new(offset: u16) -> Self {
        Self {
            segment: Segment {
                start: offset,
                length: 10,
            },
            interact: Interact {
                content: Some(Content { cursor: offset + 1 }),
            },
        }
    }

    fn label(&self) -> String {
        let cursor = self
            .interact
            .content
            .as_ref()
            .map_or(0, |content| content.cursor);
        format!(
            "scroller {}+{} at {cursor}",
            self.segment.start, self.segment.length
        )
    }
}

impl<Message, W, Theme, Renderer> Widget<Message, Theme, Renderer> for Scroller<'_, Message, W>
where
    W: Widget<Message, Theme, Renderer>,
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(State::new(self.offset).label());
        self.content.labels(labels);
    }

    fn press(&self, label: &str) -> Option<Message> {
        match &self.on_scroll {
            Some(on_scroll) if label == "scroll" => Some(on_scroll(self.offset)),
            _ => self.content.press(label),
        }
    }
}
