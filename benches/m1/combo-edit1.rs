// rawr
use iced::widget::{button, column, combo_box, container, text, Widget};

pub fn main() -> iced::Result {
    iced::run(Tinted::update, Tinted::view)
}

#[derive(Default)]
struct Tinted {
    count: u32,
    fruits: combo_box::State<String>,
    fruit: Option<String>,
}

#[derive(Debug, Clone)]
enum Message {
    Press,
    Pick(String),
}

impl Tinted {
    fn update(&mut self, message: Message) {
        match message {
            Message::Press => self.count += 1,
            Message::Pick(fruit) => self.fruit = Some(fruit),
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![
            text("tinted"),
            button(text(self.count)).on_press(Message::Press),
            combo_box(&self.fruits, "fruit", self.fruit.as_ref(), Message::Pick),
        ]
    }
}
