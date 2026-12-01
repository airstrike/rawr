// rawr
// A program whose state is a number hands its functions to a generic
// entry point run from source, as `iced::run(update, view)` with an
// `i64` state: `update` takes `&mut i64`, so it is a function value that
// fills `impl UpdateFn<i64, Message>` by the trait's impl for every `Fn`,
// as rustc picks it by the argument's type, never by the one for `()`.

use events::Column;

#[derive(Debug, Clone, Copy)]
enum Message {
    Increment,
}

fn update(count: &mut i64, message: Message) {
    match message {
        Message::Increment => *count += 1,
    }
}

fn view(count: &i64) -> Column<'static, Message> {
    let label = match count {
        0 => "none",
        1 => "one",
        _ => "many",
    };
    events::column(label).on_press(Message::Increment)
}

fn main() {
    events::launched::launch(update, view);
}
