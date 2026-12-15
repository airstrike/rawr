// rawr
// Native code asks a program's value for what it hoists out of a node, as
// iced's `UserInterface` asks the root widget for its overlay: the value
// crosses as the trait's stand-in, whose `hoisted` runs the program's
// impl. That impl asks a native holder it keeps at a span it made
// itself, as iced's `Scrollable::overlay` asks its content at
// `&(viewport + offset)`, so the native call reads a value the runner's
// arena holds while native code is still inside its own call.

use events::walks::{self, Hoisted, Lifted, Node, Pole, Span};

struct Wrap(Pole);

impl Hoisted for Wrap {
    fn hoisted<'b>(&'b mut self, node: &'b mut Node, span: &Span) -> Vec<Lifted<'b>> {
        let deeper = span.deeper();
        self.0.hoisted(node, &deeper)
    }
}

fn main() {
    println!("{:?}", walks::hoisted_count(Wrap(Pole("pole".into()))));
}
