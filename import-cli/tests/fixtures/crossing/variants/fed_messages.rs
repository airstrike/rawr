// rawr
// A save runs `fed` at the program's message, which the runner holds
// no instance at, so it runs from source: its `Runner` holds native code's
// pin, named through an alias, and hands it back to native code.
use events::fed::fed;

enum Message {
    Ticked,
    Tocked,
}

fn main() {
    println!("{}", fed(vec![1_u8], 4));
    println!("{}", fed(vec![Message::Ticked, Message::Tocked], 4));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
