// rawr
// A crate generic type's `Debug` at the program's message names the
// message's type by `type_name`, as iced_runtime's `Task<T>` does.
use events::aborted::units;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
}

fn main() {
    println!("{}", units(vec![Message::Added(1)]));
}
