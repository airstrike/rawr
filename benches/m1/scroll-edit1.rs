// rawr
use iced::widget::{button, column, container, scrollable, text, Widget};

pub fn main() -> iced::Result {
    iced::run(Tinted::update, Tinted::view)
}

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
        scrollable(column![
            text("tinted"),
            button(text(self.count)).on_press(Message::Press),
        ])
    }
}
