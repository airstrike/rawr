// rawr
// Native code lends a program's impl a `&mut Sink<'_>`, a type that
// carries a lifetime, as iced's `UserInterface::update` lends a widget's
// `update` a `&mut Shell<'_, Message>`. The program's impl notes in it,
// then passes it on to a native child's method, as a from-source
// `Scrollable::update` passes its shell on to its native `Column`'s
// `update`: the child is lent the sink at the caller's lifetime, never at
// `'static`. Before, it writes through the `&mut Count` the lent sink's
// `count_mut()` gives, as `Scrollable::update` writes through the lent
// shell's `input_method_mut()`.

use events::tinted::Diffed;
use events::visits::{self, Mark, Sink};

struct Note;

struct Forward(Mark);

impl Diffed<Note> for Forward {
    fn label(&mut self) -> String {
        "forward".into()
    }

    fn publish(&mut self, sink: &mut Sink<'_>) {
        sink.note("forward");
        sink.count_mut().0 += 2;
        self.0.noted(sink);
    }
}

fn main() {
    println!("{:?}", visits::counted(Forward(Mark("leaf".into()))));
}
