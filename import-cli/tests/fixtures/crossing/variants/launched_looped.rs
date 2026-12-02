// rawr
// M1's shape: the program's methods cross through a crate generic entry
// point run from source into a native generic builder that loops, as
// iced's `run` hands `update` and `view` to its `application`, whose event
// loop calls them.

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
    events::launched::launch_looped(Counter::update, Counter::view);
}
