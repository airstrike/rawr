// rawr
// A crate module run from source re-exports a type through a crate only
// its own crate depends on, as iced's root re-exports `crate::core::Code`
// through `use iced_winit::core`.
use events::relayed::relayed;

#[derive(Debug, Default)]
enum Message {
    #[default]
    Idle,
    Added(i64),
}

fn main() {
    let (messages, key) = relayed(vec![Message::Added(1)]);
    println!("{messages:?} {key:?}");
}
