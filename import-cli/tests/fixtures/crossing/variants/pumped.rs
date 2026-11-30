// rawr
// A crate loop generic over the program's `Feed`, whose associated type the
// loop reads, run from source at the program's own `show`: a save that
// changes the type restarts the program (D1141.2).
use events::pumped::{pump, Feed};

struct Counter;

impl Feed for Counter {
    type Unit = i64;

    fn next(&mut self, step: i64) -> i64 {
        step
    }
}

fn show(unit: &i64) -> String {
    unit.to_string()
}

fn main() {
    pump(Counter, show);
}
