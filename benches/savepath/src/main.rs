// rawr
use iced::widget::{button, column, container, text, Widget};

pub fn main() -> iced::Result {
    iced::run(Saved::update, Saved::view)
}

#[derive(Default)]
struct Saved {
    count: u32,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Press,
}

impl Saved {
    fn update(&mut self, message: Message) {
        match message {
            Message::Press => self.count += 1,
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![
            button(text(self.count)).on_press(Message::Press),
            text("saved"),
            container(text("framed"))
                .padding(20)
                .style(container::rounded_box),
        ]
    }
}
