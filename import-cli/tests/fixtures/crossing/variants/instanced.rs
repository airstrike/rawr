// rawr
// A crate's generic `run` at the program's type boxes and pins a private
// async fn's future and polls it by hand from a native event loop's
// callbacks, as iced_winit's `run` polls `run_instance` from its `Runner`.
use events::instanced::{run, Program};

#[derive(Default)]
struct App {
    seen: i64,
}

impl Program for App {
    fn update(&mut self, event: i64) -> String {
        self.seen += event;
        format!("event {event} seen {}", self.seen)
    }
}

fn main() {
    println!("{}", run::<App>(3, 9));
    println!("{}", run::<App>(3, 2));
}
