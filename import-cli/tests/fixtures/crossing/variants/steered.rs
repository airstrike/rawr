// rawr
// A crate's generic code at the program's message sends its private enum
// through a native channel, as iced_winit's `run_instance` sends its
// `Control`s: the enum runs from source with that code, and the channel
// holds it as the class.
use events::steered::{steered, Steering};

enum Message {
    Ticked,
    Tocked,
}

#[derive(Default)]
struct App;

impl Steering for App {
    type Message = Message;

    fn messages(&self) -> Vec<Message> {
        vec![Message::Ticked, Message::Tocked]
    }
}

fn main() {
    println!("{}", steered::<App>());
}
