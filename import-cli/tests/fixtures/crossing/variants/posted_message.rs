// rawr
// A save posts the program's own message on the crate's generic bus: the
// runner holds no instance at it, so `push` runs from source, and its
// body calls the crate's private `Receipt::new` and `holders`, as
// iced_core's `Bus::push` calls `Receipt::new()`.

use events::posted::Bus;

#[derive(Debug)]
enum Message {
    Posted,
}

fn main() {
    let mut bus = Bus::new();
    println!("{:?}", bus.push(1_u8));
    let mut messages = Bus::new();
    println!("{:?}", messages.push(Message::Posted));
    println!("{:?}", messages.push(Message::Posted));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
