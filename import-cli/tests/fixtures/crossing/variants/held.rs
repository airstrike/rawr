// rawr
// A crate's generic code at the program's message lends a field of a local
// of its module's generic struct mutably, as iced's `Instance::update`
// lends `&mut self.state`.
use events::batched::held;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
}

fn main() {
    let messages = held(vec![Message::Added(1), Message::Added(2)]);
    println!("{messages:?}");
}
