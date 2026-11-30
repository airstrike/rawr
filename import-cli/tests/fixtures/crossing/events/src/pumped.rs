//! A crate loop generic over a program trait's associated type, as iced's
//! `run` loop holds the program's `Program::Message`: the loop's lowering
//! reads the type, so a save that changes it can't run on in the live loop.
//! It shows each unit with the program's own function, as iced's `run`
//! takes the program's `view`, so the loop runs from source.

/// What the loop reads from, as iced's `Program`.
pub trait Feed {
    /// What each step gives, as iced's `Program::Message`.
    type Unit;

    /// The unit of step `step`.
    fn next(&mut self, step: i64) -> Self::Unit;
}

/// Read `feed` `EVENTS_COUNT` times (3 by default), each unit shown with
/// `show`, every 250 ms when there are more than 3, until the file
/// `EVENTS_STOP` names exists.
pub fn pump<F: Feed, S: Fn(&F::Unit) -> String>(mut feed: F, show: S) {
    let stop = std::env::var_os("EVENTS_STOP");
    let events = std::env::var("EVENTS_COUNT")
        .ok()
        .and_then(|count| count.parse::<i64>().ok())
        .unwrap_or(3);
    println!("pid {}", std::process::id());
    for event in 1..=events {
        if stop
            .as_ref()
            .is_some_and(|path| std::path::Path::new(path).exists())
        {
            break;
        }
        let unit: F::Unit = feed.next(event);
        println!("{event} unit {}", show(&unit));
        if events > 3 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}
