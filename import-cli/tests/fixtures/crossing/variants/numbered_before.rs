// rawr
// A crate's stamps, named and never made, so the crate's counter is still
// at its start when a save makes them (`numbered.rs`).

use events::numbered::Stamp;
use events::tinted::Tint;

fn main() {
    let plain: fn() -> Stamp = Stamp::plain;
    let number: fn(&Stamp) -> u64 = Stamp::number;
    let tint: fn(&Stamp) -> Tint = Stamp::tint;
    let _ = (plain, number, tint);
    println!("ready {:?}", Tint::from(0));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
