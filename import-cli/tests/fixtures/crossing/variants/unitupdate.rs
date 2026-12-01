// rawr
// A program with nothing to update passes `()` where a crate takes
// `impl UpdateFn<State, Message>`, as iced's `run((), view)` takes it:
// rustc picks the trait's impl for `()` by the argument's type, beside the
// one for every `Fn`, both where the program calls the native builder and
// where a generic entry point run from source calls it.

use events::{Column, Never};

#[derive(Default)]
struct Shown {
    value: i64,
}

impl Shown {
    fn view(&self) -> Column<'static, Never> {
        events::column(if self.value == 0 { "still" } else { "moved" })
    }
}

fn main() {
    events::launched::booted(Shown::default, (), Shown::view);
    events::launched::launch((), Shown::view);
}
