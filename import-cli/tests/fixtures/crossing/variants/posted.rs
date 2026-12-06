// rawr
// A crate's generic bus at a number, which the runner holds; a save posts
// the program's own message (`posted_message.rs`).

use events::posted::Bus;

fn main() {
    let mut bus = Bus::new();
    println!("{:?}", bus.push(1_u8));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
