// rawr
// A crate's generic code at the program's message builds a variant of
// its module's private enum into a public handle, which native code later
// matches, as iced_runtime's `Task::abortable` builds
// `InternalHandle::Manual`.
use events::aborted::abortable;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
}

fn main() {
    let (messages, handle) = abortable(vec![Message::Added(1), Message::Added(2)]);
    println!("{messages:?} {}", handle.is_aborted());
    handle.abort();
    println!("{}", handle.is_aborted());
    let (messages, handle) = abortable(vec![Message::Added(3)]);
    let handle = handle.abort_on_drop();
    let flag = handle.flag();
    println!("{messages:?} {}", flag.raised());
    drop(handle);
    println!("{}", flag.raised());
}
