// rawr
// A crate's generic function whose body declares a type and its impl of a
// crate trait and runs it through a generic `run`, as iced's `application`
// builds its block's `Instance`, at a number the runner holds; a save boots
// it at the program's message (`booted_framed.rs`).
use events::booted::booted;

fn main() {
    println!("{}", booted("calm", vec![1_u8, 2]));
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
