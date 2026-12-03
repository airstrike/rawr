// rawr
// M1's base through an inline module that re-exports the fixture's
// widgets, as `iced::widget` re-exports `iced_widget`'s:
// `column![..]` boxes each widget by `Widget::boxed`, whose
// provided body calls `Element::new(self)`, as iced's `Widget::_boxed`
// does. The program runs as M1's `iced::run` does, by the crate's own
// path to its entry point.

use events::via::{button, column, container, text, Widget};

#[derive(Default)]
struct Tinted {
    count: u32,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Press,
}

impl Tinted {
    fn update(&mut self, message: Message) {
        match message {
            Message::Press => self.count += 1,
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![text("tinted"), button("Press").on_press(Message::Press),]
    }
}

fn main() {
    events::widgets::run(Tinted::update, Tinted::view);
}
