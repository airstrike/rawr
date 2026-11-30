// rawr
// A save boots the program at its own message, which the runner holds no
// instance at, so `booted` runs from source and calls `run` at its block's
// own `Instance`, as iced's `application` does.
use events::booted::booted;

enum Message {
    Booted,
}

fn main() {
    println!("{}", booted("calm", vec![1_u8, 2]));
    println!("{}", booted("deep", vec![Message::Booted]));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
