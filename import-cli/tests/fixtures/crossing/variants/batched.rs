// rawr
// A crate's generic code at the program's message merges pinned boxed
// sources in a crate's generic collection made by `new()`, as iced's
// `Task::batch` pushes its tasks' streams into futures's `SelectAll`.
use events::batched::batched;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
    Noted(String),
}

fn main() {
    let (units, messages) = batched(vec![
        vec![Message::Added(1), Message::Added(2)],
        vec![Message::Noted("one".to_owned())],
        vec![],
    ]);
    println!("{units} {messages:?}");
}
