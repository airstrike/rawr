// rawr
// A crate module run from source re-exports a type whose name another
// type its generic code reaches shares, as iced's root re-exports
// `iced_core::Code` beside `iced_core::keyboard::key::Code`.
use events::coded::coded;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
}

fn main() {
    let (messages, key) = coded(vec![Message::Added(1)]);
    println!("{messages:?} {key:?}");
}
