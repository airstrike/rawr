// rawr
// A save stamps the program's own `Mood` (`numbered_before.rs` before it):
// the runner holds no instance of the crate's generic `Stamp::new` at it,
// so it runs from source, and the crate's private `Number::unique` holds
// a static counter, which the crate's concrete `Stamp::plain` counts with
// too. Both hand out one sequence.

use events::numbered::Stamp;
use events::tinted::Tint;

enum Mood {
    Calm,
}

impl From<Mood> for Tint {
    fn from(mood: Mood) -> Self {
        match mood {
            Mood::Calm => Tint {
                red: 40,
                green: 80,
                blue: 160,
            },
        }
    }
}

fn main() {
    let first = Stamp::plain();
    let second = Stamp::new(Mood::Calm);
    let third = Stamp::plain();
    let fourth = Stamp::new(Mood::Calm);
    println!("{:?}", second.tint());
    println!(
        "{} {} {} {}",
        first.number(),
        second.number(),
        third.number(),
        fourth.number()
    );
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
