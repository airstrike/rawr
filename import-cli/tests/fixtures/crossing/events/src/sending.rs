//! A widget whose body sends a line through a dependency's macro, in the
//! shape of iced_widget's `Scrollable::layout`, whose `log::trace!` calls
//! log's free generic `__private_api::log` at `[(), GlobalLogger]`: the
//! macro calls parts' `__private_api::sent` at `GlobalSink`, and no
//! native code calls it.

use crate::widgets::Widget;

/// `content` beside the length of a line it sends, which holds a callback
/// rawr's floor holds no value of, as iced's `Scrollable` holds its
/// `on_scroll`: the floor holds it at no instance, so its body runs from
/// source.
pub struct Sending<'a, Message, W> {
    content: W,
    count: u16,
    on_send: Option<Box<dyn Fn(u16) -> Message + 'a>>,
}

/// `content` beside the length of the line that says `count`.
pub fn sending<'a, Message, W>(count: u16, content: W) -> Sending<'a, Message, W> {
    Sending {
        content,
        count,
        on_send: None,
    }
}

impl<Message, W, Theme, Renderer> Widget<Message, Theme, Renderer> for Sending<'_, Message, W>
where
    W: Widget<Message, Theme, Renderer>,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let sent = parts::sent!("count {}", self.count);
        labels.push(format!("sent {sent}"));
        self.content.labels(labels);
    }

    fn press(&self, label: &str) -> Option<Message> {
        match &self.on_send {
            Some(on_send) if label == "send" => Some(on_send(self.count)),
            _ => self.content.press(label),
        }
    }
}
