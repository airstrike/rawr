// rawr
// M1's base in the fixture's widgets, under a loop that keeps each view's
// element until the next view replaces it, as iced's retained widget tree
// keeps what the last view built. A save that adds a container makes the
// container run from source, and the loop holds it. A later save that
// stops naming the container leaves the held one alive (D1165).

use events::widgets::{button, column, container, text, Element, Widget};

#[derive(Default)]
struct Tinted {
    count: u32,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Increment,
}

impl Tinted {
    fn update(&mut self, message: Message) {
        match message {
            Message::Increment => self.count += 1,
        }
    }

    fn view(&self) -> Element<'static, Message> {
        column![
            text(format!("tinted {}", self.count)),
            button("Increment").on_press(Message::Increment),
        ]
        .boxed()
    }
}

fn main() {
    events::widgets::run_held(Tinted::update, Tinted::view);
}
