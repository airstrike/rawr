// rawr
// M1's base in the fixture's widgets, holding the widgets' state tree
// natively, as iced's runtime holds `widget::Tree`: a save that first
// uses `framer(..)` runs its `Widget` impl from source, and that impl
// diffs its content through the resident tree's generic method, as
// iced's `Container::diff` calls `Tree::diff_children`. It holds a
// resident generic `Span<usize>` natively too, as iced's runtime holds
// `Size<f32>`, whose methods that chain calls stay native.

use events::widgets::tree::{Span, Tree};
use events::widgets::{button, column, framer, text, Widget};

#[derive(Default)]
struct Tinted {
    count: u32,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Press,
}

impl Tinted {
    fn update(&mut self, message: Message) {
        match message {
            Message::Press => self.count += 1,
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![text("tinted"), button("Press").on_press(Message::Press),]
    }
}

fn main() {
    let tree = Tree::default();
    let span = Span::new(0_usize).widen(0);
    println!("tree {} {}", tree.children, span.length);
    events::widgets::run(Tinted::update, Tinted::view);
}
