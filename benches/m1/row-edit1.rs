// rawr
use iced::widget::{button, column, row, text, Widget};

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
        column![
            text("tinted"),
            row![button(text("row")), text("beside")].spacing(10),
            button(text(self.count)).on_press(Message::Press),
        ]
    }
}
