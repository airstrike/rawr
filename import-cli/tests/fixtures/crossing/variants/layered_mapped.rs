// rawr
// A save maps the crate's generic layer at the program's message: the
// runner holds no instance of the map, so it runs from source, and its
// impl takes native code's operation as `&mut dyn gauge::Operation`, a
// trait its module names through `use crate::gauge;` and `gauge`'s `pub
// use operation::Operation;`, as iced_core's `overlay::Map` names
// `widget::Operation`.

use events::gauge;
use events::layered::{self, Layer};

enum Message {
    Pressed,
}

struct Note;

impl Layer<Message> for Note {
    fn operate(&mut self, operation: &mut dyn gauge::Operation) {
        let Message::Pressed = Message::Pressed;
        operation.note("note");
    }
}

fn main() {
    let element: layered::Element<Note, Message> = layered::Element::new(Note);
    let mut element = element.map("map");
    println!("{:?}", gauge::Level::Under);
    println!("{:?}", element.collected());
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
