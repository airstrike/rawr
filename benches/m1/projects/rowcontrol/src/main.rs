// rawr
use iced::widget::{column, container, text, Widget};
use iced::Subscription;

pub fn main() -> iced::Result {
    iced::application(Example::default, Example::update, Example::view)
        .subscription(Example::subscription)
        .window_size((300, 300))
        .run()
}

#[derive(Default)]
struct Example {
    count: u32,
}

#[derive(Debug, Clone, Copy)]
#[allow(unused)]
enum Message {
    Press,
    Reloaded,
}

impl Example {
    fn update(&mut self, message: Message) {
        match message {
            Message::Press => self.count += 1,
            Message::Reloaded => {}
        }
    }

    // optionally, listen to rawr's new generations to update the iced app
    // instantly by emitting a noop Message
    fn subscription(&self) -> Subscription<Message> {
        Subscription::run(rawr_hot::generations).map(|_| Message::Reloaded)
    }

    fn view(&self) -> impl Widget<Message> {
        column![
            text("hello, world!"),
            container(text("wrapped"))
                .padding(40)
                .style(container::rounded_box),
            // row![button(text("row")), text("beside")].spacing(10),

            // container(row![
            //     container(text("inner"))
            //         .padding(10)
            //         .style(container::rounded_box),
            //     text("under"),
            // ].spacing(20))
            // .padding(20),

            // button(text(self.count)).on_press(Message::Press),
        ]
        .spacing(10)
    }
}
