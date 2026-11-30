// rawr
// A crate's generic function whose type's bound and field name a pinned
// boxed object through an alias, as iced_futures's subscription `Runner`
// names `EventStream`, at a number the runner holds; a save runs it at the
// program's message (`fed_messages.rs`).
use events::fed::fed;

fn main() {
    println!("{}", fed(vec![1_u8], 4));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
