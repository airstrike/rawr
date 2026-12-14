// rawr
// M1's shape at its view: `main` passes `Tinted::view`, whose output is
// `impl Widget<Message>`, to the crate's `controls::run`, which runs from
// source as `iced::run` does and hands the view to the native
// `controls::application(..)`, which holds it for the whole run.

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
    events::controls::run(Tinted::update, Tinted::view);
}
