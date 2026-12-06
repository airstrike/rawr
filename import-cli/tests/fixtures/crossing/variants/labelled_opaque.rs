// rawr
// A crate trait's method with a `&mut` argument on a program's opaque
// `impl Widget` output: `widget.labels(&mut labels)` fills the program's
// `Vec` where it is, as rustc's call of the trait's method does.

use events::widgets::{button, column, text, Widget};

#[derive(Default)]
struct Counter {
    value: i64,
}

#[derive(Debug, Clone)]
enum Message {
    Increment,
}

impl Counter {
    fn update(&mut self, message: Message) {
        match message {
            Message::Increment => self.value += 1,
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![
            button("Increment").on_press(Message::Increment),
            text(self.value)
        ]
    }
}

fn main() {
    let counter = Counter { value: 7 };
    let widget = counter.view();
    let mut labels = Vec::new();
    widget.labels(&mut labels);
    println!("main {}", labels.join(" "));
    events::widgets::run(Counter::update, Counter::view);
}
