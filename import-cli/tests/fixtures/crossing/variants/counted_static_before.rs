// rawr
// A crate's ticks, named and never counted, so the crate's counter is still
// at its start when a save counts them (`counted_static.rs`).

use events::ticked;

fn main() {
    let plain: fn() -> u64 = ticked::tick_plain;
    let count: fn() -> u64 = ticked::count;
    let _ = (plain, count);
    println!("ready {}", 0);
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
