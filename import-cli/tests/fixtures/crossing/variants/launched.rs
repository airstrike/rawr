// rawr
// The program's methods cross through a crate generic entry point run
// from source into a native generic builder, as iced's `run` hands
// `State::default`, `update` and `view` to its `application`: `update`
// crosses as the program's function, never as `()`.

use events::Column;

#[derive(Default)]
struct Counter {
    value: i64,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Increment,
}

impl Counter {
    fn update(&mut self, message: Message) {
        match message {
            Message::Increment => self.value += 1,
        }
    }

    fn view(&self) -> Column<'static, Message> {
        let label = match self.value {
            0 => "none",
            1 => "one",
            _ => "many",
        };
        events::column(label).on_press(Message::Increment)
    }
}

fn main() {
    events::launched::launch(Counter::update, Counter::view);
}
