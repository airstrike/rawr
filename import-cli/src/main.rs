#![forbid(unsafe_code)]

use std::process::ExitCode;

use rawr_cli::color;

fn main() -> ExitCode {
    // Cargo's runner build runs rustc through rawr-import, before anything
    // else this process would set up.
    if let Some(code) = rawr_import::runner::wrapper::run() {
        return code;
    }
    rawr_import::runner::wrapper::install();
    // The sources this binary carries, before anything reads the host, so
    // it never builds against a development checkout.
    rawr_import_model::host::Embedded::new(
        rawr_host_sources::DIGEST,
        rawr_host_sources::FILES,
        rawr_host_sources::DRIVER,
    )
    .install();
    // What the model and a program's check report, before either reports.
    rawr_import::progress::install();
    // A stopped command retires the runner and the builds it owns.
    if let Err(error) = retire_on_termination() {
        eprintln!(
            "{}: child processes may outlive an interrupted rawr: {error}",
            color::label(color::Level::Warning)
        );
    }
    // A panic's message lands below rawr's last line, not on its status
    // line. One on a broken invariant reads as rustc's internal compiler
    // error: its `error:` line before the panic, its notes after.
    let reported = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        rawr_import::progress::flush();
        let bug = panic.payload().downcast_ref::<rawr_import::Bug>();
        if let Some(bug) = bug {
            let report = rawr_import_cli::report::internal(bug.message(), panic.location());
            eprintln!("{}", rawr_cli::diagnostic::render(&report));
        }
        reported(panic);
        if bug.is_some() {
            eprint!(
                "{}",
                rawr_import_cli::report::bug_notes(&color::label(color::Level::Note))
            );
        }
    }));
    let code = rawr_import_cli::command::main(std::env::args_os().skip(1).collect());
    // A command that returns before its launch finished leaves the
    // launch's last frame.
    rawr_import::progress::stop();
    code
}

/// Make SIGINT, SIGTERM and SIGHUP retire every child process group this
/// process owns (a runner, a Cargo build) before it exits with the
/// conventional status. Called before any thread starts: threads inherit
/// the blocked mask, and so does each process this one spawns. A runner
/// clears it first thing in its `main`, so the program it runs hears
/// Ctrl-C as under `cargo run`.
fn retire_on_termination() -> std::io::Result<()> {
    use nix::sys::signal::{SigSet, Signal};

    let mut signals = SigSet::empty();
    for signal in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP] {
        signals.add(signal);
    }
    signals.thread_block().map_err(std::io::Error::from)?;
    // A runner that read the terminal had it in the foreground; taking it
    // back from the background would stop this process with SIGTTOU.
    let mut background = SigSet::empty();
    background.add(Signal::SIGTTOU);
    background.thread_block().map_err(std::io::Error::from)?;
    std::thread::Builder::new()
        .name("rawr-termination".into())
        .spawn(move || {
            let signal = loop {
                if let Ok(signal) = signals.wait() {
                    break signal;
                }
            };
            // The launch's last frame stays, marked interrupted, before
            // the builds it ran go and say anything.
            rawr_import::progress::stop();
            rawr_cli::cargo::retire();
            let _owned = rawr_import::process::retire_owned();
            rawr_import::process::settle();
            rawr_cli::events::session::retire();
            std::process::exit(128 + signal as i32);
        })
        .map(drop)
}
