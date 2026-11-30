// rawr
// A crate root's generic fn run from source takes an argument-position `impl`
// of a child module's trait by its path, as `iced::run` takes
// `impl application::UpdateFn<State, Message> + 'static`.
use events::reduce;

#[derive(Default)]
struct Tally {
    total: i64,
    seen: Vec<String>,
}

enum Message {
    Add(i64),
    Note(String),
}

fn update(tally: &mut Tally, message: Message) {
    match message {
        Message::Add(by) => tally.total += by,
        Message::Note(note) => tally.seen.push(note),
    }
}

fn main() {
    let tally = reduce(
        update,
        vec![
            Message::Add(3),
            Message::Note("one".to_owned()),
            Message::Add(4),
        ],
    );
    println!("total {}, seen {:?}", tally.total, tally.seen);
}
