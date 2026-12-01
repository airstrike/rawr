// rawr
// A crate's generic code at the program's message chains two pinned boxed
// sources through a blanket extension trait's method on the native trait
// object, as iced's `Task::chain` calls futures-util's `StreamExt::chain`
// on a `BoxStream`.
use events::batched::chained;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
    Noted(String),
}

fn main() {
    let messages = chained(
        vec![Message::Added(1), Message::Added(2)],
        vec![Message::Noted("one".to_owned())],
    );
    println!("{messages:?}");
}
