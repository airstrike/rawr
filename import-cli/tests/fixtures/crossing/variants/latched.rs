// rawr
// A crate's generic code at the program's message sends a private enum
// that a native type holds through a native channel: rawr refuses it,
// naming the native type.
use events::latched::{latched, relatched};
use events::steered::Steering;

enum Message {
    Ticked,
}

#[derive(Default)]
struct App;

impl Steering for App {
    type Message = Message;

    fn messages(&self) -> Vec<Message> {
        vec![Message::Ticked]
    }
}

fn main() {
    let latch = latched(4);
    println!("{}", relatched::<App>(latch));
}
