// rawr
// A save ticks the program's own `Mood` (`counted_static_before.rs` before it): the
// runner holds no instance of the crate's generic `tick` at it, so it runs
// from source, and it counts in the crate module's private static `COUNT`,
// which the crate's concrete `tick_plain` and `count` use too. Both count
// one sequence.

use events::ticked;

enum Mood {
    Calm,
}

impl std::fmt::Display for Mood {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Mood::Calm => f.write_str("calm"),
        }
    }
}

fn main() {
    let first = ticked::tick_plain();
    let second = ticked::tick(Mood::Calm);
    let third = ticked::tick_plain();
    let fourth = ticked::tick(Mood::Calm);
    println!("{first} {second} {third} {fourth} {}", ticked::count());
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
