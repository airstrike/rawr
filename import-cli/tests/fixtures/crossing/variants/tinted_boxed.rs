// rawr
// M1's base in the fixture's widgets: `column![..]` boxes each widget by
// `Widget::boxed`, whose provided body calls `Element::new(self)`, as
// iced's `Widget::_boxed` does.

use events::widgets::{button, column, container, text, Widget};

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
