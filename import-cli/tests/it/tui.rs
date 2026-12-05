//! A ratatui program whose `main` is native and whose view model is marked
//! (D534): a body edit swaps at its next call, and at a terminal the owner
//! wakes the program to draw it, holds rawr's lines while the program has
//! the terminal raw, and leaves the terminal as it found it however the
//! program ends. Build the driver first, as for `plain`.

use std::fs;
use std::io::{Read as _, Write as _};
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::support::{copy, start_with, Fixture, Scratch};

static ISLANDS: Fixture = Fixture::new("islands-tui");

fn edit(path: &Path, from: &str, to: &str) {
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{text}");
    fs::write(path, text.replace(from, to)).unwrap();
}

/// Whether `text` holds the word `error`, as a diagnostic writes it: the
/// progress lines name crates such as `thiserror`, which is none.
fn names_error(text: &str) -> bool {
    let ident = |character: char| character.is_ascii_alphanumeric() || character == '_';
    text.match_indices("error")
        .any(|(at, _)| !text[..at].ends_with(ident))
}

const DRAW: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tui-draw");
const EXAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/tui/src");

/// The keys of each frame the comparison draws: one line a frame.
const KEYS: &[&str] = &[
    "",
    "down",
    "down down down",
    "a x y",
    "enter",
    "up space",
    "d",
];

/// `examples/tui`'s marked `app.rs` and `ui.rs` beside the headless
/// driver, which draws each frame on a `TestBackend`.
fn draw_fixture(name: &str) -> Scratch {
    let root = crate::support::fresh(name);
    copy(Path::new(DRAW), &root);
    for file in ["app.rs", "ui.rs"] {
        fs::copy(Path::new(EXAMPLE).join(file), root.join("src").join(file)).unwrap();
    }
    root
}

/// The frames in the driver's output: the lines before each `end`.
fn frames(output: &str) -> Vec<Vec<String>> {
    let mut frames = vec![Vec::new()];
    for line in output.lines() {
        if line == "end" {
            frames.push(Vec::new());
        } else if let Some(frame) = frames.last_mut() {
            frame.push(line.to_owned());
        }
    }
    frames.pop();
    frames
}

/// D558's first slice: `examples/tui`'s `ui::draw(frame: &mut Frame, app:
/// &mut App)`, idiomatic ratatui with a `Layout`, `Paragraph`s, `Block`s and
/// a stateful `List`, runs on the native `&mut Frame` lent to it. Every
/// frame's buffer, styles and cursor match `cargo run`'s, and a body edit of
/// `ui.rs` repaints the next frame with the app's state unbroken.
#[test]
fn a_lent_frame_draws_the_example_ui_as_cargo_run_does_and_a_body_edit_repaints() {
    let root = draw_fixture("tui-draw");
    let keys = KEYS
        .iter()
        .map(|keys| format!("{keys}\n"))
        .collect::<String>();
    let mut native = Command::new("cargo")
        .args(["run", "--quiet"])
        .current_dir(&root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    native
        .stdin
        .take()
        .unwrap()
        .write_all(keys.as_bytes())
        .unwrap();
    let native = native.wait_with_output().unwrap();
    assert!(native.status.success());
    let native = frames(&String::from_utf8(native.stdout).unwrap());
    assert_eq!(native.len(), KEYS.len());

    let mut run = start_with(&root, &[], &[], Stdio::piped());
    let mut stdin = run.child.stdin.take().unwrap();
    let mut frame = |run: &mut crate::support::Run, keys: &str| {
        stdin.write_all(format!("{keys}\n").as_bytes()).unwrap();
        let from = run.seen.len();
        run.until(|line| line == "end");
        run.seen[from..run.seen.len() - 1]
            .iter()
            .filter(|line| !line.starts_with("stderr: "))
            .cloned()
            .collect::<Vec<_>>()
    };
    for (index, keys) in KEYS.iter().enumerate() {
        let drawn = frame(&mut run, keys);
        assert_eq!(drawn, native[index], "frame {index} after `{keys}`");
    }
    let last = native.last().unwrap();

    // An edit as the program starts may start it again (D531.9); this one
    // comes once it runs.
    std::thread::sleep(Duration::from_secs(3));
    edit(&root.join("src/ui.rs"), "\" New to-do \"", "\" New task \"");
    let swapped = loop {
        let next = frame(&mut run, "");
        if next[0].contains("New task") {
            break next;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let seen = run.seen.join("\n");
    assert_eq!(
        swapped[0],
        last[0].replace(" New to-do ", " New task ─"),
        "{seen}"
    );
    // The list and its selection are as they were.
    assert_eq!(swapped[1..10], last[1..10], "{seen}");
    assert!(
        !run.seen.iter().any(|line| line.contains("restarting")),
        "{seen}"
    );
}

const STATE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tui-state");

/// A value native code lent a marked function goes on to a native call as
/// an argument, as it does as a receiver: `main` keeps a `ListState` and
/// passes `&mut state` with the frame to a marked `ui::draw`, which hands
/// it to `render_stateful_widget`. The frames and the state the draws
/// leave are what `cargo run` prints.
#[test]
fn a_lent_list_state_goes_to_render_stateful_widget_as_cargo_run_does() {
    let root = crate::support::fresh("tui-state");
    copy(Path::new(STATE), &root);
    let native = Command::new("cargo")
        .args(["run", "--quiet"])
        .current_dir(&root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    assert!(native.status.success(), "{}", text(&native.stderr));
    let expected = text(&native.stdout);
    assert!(expected.contains("|│> delta       │|"), "{expected}");
    assert!(expected.contains("selected Some(4) offset 2"), "{expected}");

    let run = crate::support::rawr_import()
        .arg("run")
        .arg(&root)
        .env("RAWR_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(
        text(&run.stdout),
        expected,
        "stderr:\n{}",
        text(&run.stderr)
    );
}

/// What a terminal shows, from the bytes written to it: the alternate
/// screen's cells, and the text written on the main screen.
#[derive(Default)]
struct Screen {
    alternate: bool,
    cells: Vec<Vec<char>>,
    row: usize,
    column: usize,
    main: String,
    /// The end of the last read: a character or an escape it cut.
    pending: Vec<u8>,
    /// Whether the terminal closed: everything that had it exited.
    closed: bool,
}

impl Screen {
    const ROWS: usize = 24;
    const COLUMNS: usize = 80;

    fn feed(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        let mut whole = match std::str::from_utf8(&self.pending) {
            Ok(_) => self.pending.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(_) => self.pending.len(),
        };
        // An escape sequence the read cut waits for the rest.
        if let Some(escape) = self.pending[..whole].iter().rposition(|&byte| byte == 0x1b) {
            let rest = &self.pending[escape + 1..whole];
            let complete = match rest.first() {
                Some(b'[') => rest[1..]
                    .iter()
                    .any(|byte| byte.is_ascii_alphabetic() || *byte == b'~'),
                Some(_) => true,
                None => false,
            };
            if !complete {
                whole = escape;
            }
        }
        let bytes: Vec<u8> = self.pending.drain(..whole).collect();
        let text = String::from_utf8_lossy(&bytes);
        let mut chars = text.chars().peekable();
        while let Some(char) = chars.next() {
            match char {
                '\x1b' => {
                    if chars.next_if_eq(&'[').is_none() {
                        chars.next();
                        continue;
                    }
                    let mut parameters = String::new();
                    let mut last = None;
                    for char in chars.by_ref() {
                        if char.is_ascii_alphabetic() || char == '~' {
                            last = Some(char);
                            break;
                        }
                        parameters.push(char);
                    }
                    self.control(&parameters, last);
                }
                '\r' => self.column = 0,
                '\n' if self.alternate => self.row += 1,
                '\n' => self.main.push('\n'),
                char if char.is_control() => {}
                char if self.alternate => {
                    if self.row < Self::ROWS && self.column < Self::COLUMNS {
                        self.cells[self.row][self.column] = char;
                    }
                    self.column += 1;
                }
                char => self.main.push(char),
            }
        }
    }

    fn control(&mut self, parameters: &str, last: Option<char>) {
        match (parameters, last) {
            ("?1049", Some('h')) => {
                self.alternate = true;
                self.cells = vec![vec![' '; Self::COLUMNS]; Self::ROWS];
            }
            ("?1049", Some('l')) => self.alternate = false,
            // A line rewritten in place, as rawr's progress line is.
            ("2", Some('K')) if !self.alternate => {
                let line = self.main.rfind('\n').map_or(0, |at| at + 1);
                self.main.truncate(line);
            }
            ("" | "0", Some('K')) if self.alternate => {
                if let Some(row) = self.cells.get_mut(self.row) {
                    for cell in row.iter_mut().skip(self.column) {
                        *cell = ' ';
                    }
                }
            }
            ("2", Some('J')) if self.alternate => {
                self.cells = vec![vec![' '; Self::COLUMNS]; Self::ROWS];
            }
            (position, Some('H')) => {
                let mut numbers = position.split(';').map(|part| part.parse().unwrap_or(1));
                self.row = numbers.next().unwrap_or(1).max(1) - 1;
                self.column = numbers.next().unwrap_or(1).max(1) - 1;
            }
            _ => {}
        }
    }

    fn rows(&self) -> Vec<String> {
        self.cells
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_owned())
            .collect()
    }
}

/// The events that end what the program drew: a save that failed, a
/// program that restarts, and one that ended.
const STOPS: [&str; 3] = ["failed", "restarting", "ended"];

/// How the events file writes `event`.
fn told(event: &str) -> String {
    format!("\"event\":\"{event}\"")
}

/// The lines of the events `text` that are stops.
fn stops(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| STOPS.iter().any(|stop| line.contains(&told(stop))))
        .map(str::to_owned)
        .collect()
}

/// A restart and an end stop a wait for the screen, as a failed save
/// does: the program that drew it is gone.
#[test]
fn a_restart_and_an_end_stop_a_wait_as_a_failure_does() {
    let text = [
        r#"{"event":"running"}"#,
        r#"{"event":"swapped"}"#,
        r#"{"event":"failed","rendered":"error"}"#,
        r#"{"event":"queued"}"#,
        r#"{"event":"restarting","reason":"the program panicked after a save"}"#,
        r#"{"event":"ended","status":101}"#,
    ]
    .join("\n");
    let stops = stops(&text);
    let events = stops
        .iter()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["event"].clone())
        .collect::<Vec<_>>();
    assert_eq!(events, ["failed", "restarting", "ended"]);
}

/// `rawr-import run` at a pseudo-terminal, as a shell runs it.
struct Terminal {
    child: Child,
    master: Arc<OwnedFd>,
    slave: PathBuf,
    screen: Arc<Mutex<Screen>>,
    /// The `RAWR_MCP_EVENTS` file the run writes.
    events: PathBuf,
    /// How many of the run's stops the test waited for
    /// ([`Terminal::told`]): any other fails a wait at once.
    heard: usize,
}

impl Terminal {
    fn start(root: &Path) -> Self {
        crate::support::driver();
        let size = nix::pty::Winsize {
            ws_row: Screen::ROWS as u16,
            ws_col: Screen::COLUMNS as u16,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = nix::pty::openpty(&size, None).unwrap();
        let slave = nix::unistd::ttyname(pty.slave.as_raw_fd()).unwrap();
        let events = root.with_extension("events");
        let _ = fs::remove_file(&events);
        let tty = || Stdio::from(pty.slave.try_clone().unwrap());
        let mut command = Command::new(env!("CARGO_BIN_EXE_rawr-import"));
        command
            .arg("run")
            .arg(root)
            .env("RAWR_HOME", crate::support::runtime_home())
            .env("TERM", "xterm-256color")
            .env("RAWR_MCP_EVENTS", &events)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .stdin(tty())
            .stdout(tty())
            .stderr(tty());
        // SAFETY: only async-signal-safe calls between fork and exec. The
        // child leads a new session whose controlling terminal is the pty.
        // TIOCSCTTY is a u32 on macOS and already the request type on Linux.
        #[allow(clippy::useless_conversion)]
        unsafe {
            command.pre_exec(|| {
                nix::unistd::setsid()?;
                if nix::libc::ioctl(0, nix::libc::TIOCSCTTY.into(), 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        drop(pty.slave);
        let master = Arc::new(pty.master);
        let screen = Arc::new(Mutex::new(Screen::default()));
        let (reader, shown) = (Arc::clone(&master), Arc::clone(&screen));
        std::thread::spawn(move || {
            let mut file = fs::File::from(reader.try_clone().unwrap());
            let mut buffer = [0_u8; 65536];
            while let Ok(count @ 1..) = file.read(&mut buffer) {
                shown.lock().unwrap().feed(&buffer[..count]);
            }
            shown.lock().unwrap().closed = true;
        });
        Self {
            child,
            master,
            slave,
            screen,
            events,
            heard: 0,
        }
    }

    /// The run's stops, each its event's line: a save that failed, a
    /// program that restarts, and one that ended. Each ends what the
    /// program drew, so a wait for anything else fails at one.
    fn stops(&self) -> Vec<String> {
        stops(&fs::read_to_string(&self.events).unwrap_or_default())
    }

    fn keys(&self, keys: &[u8]) {
        let mut file = fs::File::from(self.master.try_clone().unwrap());
        file.write_all(keys).unwrap();
    }

    /// `stty -g` of the terminal, as a shell would see it. macOS sets
    /// `PENDIN` in `lflag` on any switch back to line editing, until the
    /// next read, as the shell's would be; it is left out.
    fn stty(&self) -> String {
        const PENDIN: u64 = 0x2000_0000;
        let output = Command::new("stty")
            .arg("-g")
            .stdin(fs::File::open(&self.slave).unwrap())
            .output()
            .unwrap();
        let settings = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        settings
            .split(':')
            .map(|field| match field.strip_prefix("lflag=") {
                Some(flags) => {
                    let flags = u64::from_str_radix(flags, 16).unwrap() & !PENDIN;
                    format!("lflag={flags:x}")
                }
                None => field.to_owned(),
            })
            .collect::<Vec<_>>()
            .join(":")
    }

    /// Wait until `accept` holds for the screen. A terminal that closes
    /// first fails the test, and so does a stop the test didn't wait for
    /// ([`Terminal::stops`]), with its event.
    fn until(&self, what: &str, accept: impl Fn(&Screen) -> bool) {
        loop {
            if let Some(stop) = self.stops().get(self.heard) {
                panic!(
                    "the run stopped before {what}:\n{stop}\nthe main screen's text:\n{}",
                    self.main_text()
                );
            }
            {
                let screen = self.screen.lock().unwrap();
                if accept(&screen) {
                    return;
                }
                assert!(
                    !screen.closed,
                    "the terminal closed before {what}; the screen:\n{}\nthe main screen's text:\n{}",
                    screen.rows().join("\n"),
                    screen.main
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn shows(&self, text: &'static str) {
        self.until(text, move |screen| {
            screen.alternate && screen.rows().iter().any(|row| row.contains(text))
        })
    }

    /// Wait for the run to tell `event` in its events. A stop is the next
    /// one the test hasn't waited for, and any other stop there fails the
    /// test, as does a run that exits first.
    fn told(&mut self, event: &str) {
        let told = told(event);
        loop {
            let text = fs::read_to_string(&self.events).unwrap_or_default();
            if !STOPS.contains(&event) && text.contains(&told) {
                return;
            }
            if let Some(stop) = self.stops().get(self.heard) {
                assert!(
                    stop.contains(&told),
                    "the run stopped before `{event}`:\n{stop}"
                );
                self.heard += 1;
                return;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "the run exited before `{event}`; its events:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn main_text(&self) -> String {
        self.screen.lock().unwrap().main.clone()
    }

    /// Send `signal` to the terminal's foreground process group, as the
    /// terminal sends SIGINT on Ctrl-C to a program that reads it with
    /// line editing. `ps` reads the group, as the test doesn't share the
    /// pty's session.
    fn signal_foreground(&self, signal: nix::sys::signal::Signal) {
        let output = Command::new("ps")
            .args(["-o", "tpgid=", "-p"])
            .arg(self.child.id().to_string())
            .output()
            .unwrap();
        let group: i32 = String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_ne!(
            u32::try_from(group).ok(),
            Some(self.child.id()),
            "the program has the terminal"
        );
        nix::sys::signal::killpg(nix::unistd::Pid::from_raw(group), signal).unwrap();
    }

    fn ended(&mut self, times: usize) {
        self.told("ended");
        self.until("the program's end", |screen| {
            screen.main.matches("a save runs it again").count() >= times
        });
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// D534.6's terminal acceptance, in a pseudo-terminal: a body edit
/// repaints with no key pressed and keeps the selection; a failing save
/// writes nothing while the program has the screen; a new field swaps in
/// with the selection and keys kept (D1164); and after a panic and `q`,
/// `stty -g` is what it was before the run. `q` ends the run with the
/// program (#1800).
#[test]
fn a_terminal_program_repaints_on_a_save_and_leaves_the_terminal_as_it_found_it() {
    let root = ISLANDS.lease(&[]);
    let app = root.join("src/app.rs");
    let mut terminal = Terminal::start(&root);
    let before = terminal.stty();

    terminal.shows("tui-one");
    // From here it times the live program: a repaint within a minute of a
    // save, and nothing on the screen in the 15 s after a failing one.
    // Beside the suite's builds those windows measure the load, not rawr.
    crate::support::alone();
    assert_ne!(terminal.stty(), before, "ratatui holds the terminal raw");
    terminal.keys(b"\x1b[B");
    terminal.keys(b"x");
    terminal.shows("keys=1:x");

    // A body edit: no key is pressed, and the program draws it.
    edit(&app, "\"tui-one\"", "\"tui-two\"");
    terminal.shows("tui-two");
    let rows = terminal.screen.lock().unwrap().rows();
    assert!(rows.iter().any(|row| row.contains("> beta")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("keys=1:x")), "{rows:#?}");

    // A failing save: nothing reaches the screen while the program has it.
    edit(&app, "\"tui-two\"", "\"tui-two\" +");
    terminal.told("failed");
    {
        let screen = terminal.screen.lock().unwrap();
        assert!(screen.alternate);
        assert!(!names_error(&screen.main), "{}", screen.main);
        assert!(
            !screen.rows().iter().any(|row| names_error(row)),
            "{:#?}",
            screen.rows()
        );
    }

    // A new field swaps in with the program's state kept: native code
    // holds the app by its handle (D1164), whose value takes the field's
    // `Default`, so the screen keeps its selection and its keys.
    let text = fs::read_to_string(&app).unwrap();
    let text = text
        .replace("\"tui-two\" +", "\"tui-three\"")
        .replace(
            "    pub keys: i64,\n}",
            "    pub keys: i64,\n    pub extra: i64,\n}",
        )
        .replace(
            "            keys: 0,\n",
            "            keys: 0,\n            extra: 0,\n",
        );
    fs::write(&app, text).unwrap();
    terminal.shows("tui-three");
    let rows = terminal.screen.lock().unwrap().rows();
    assert!(rows.iter().any(|row| row.contains("> beta")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("keys=1:x")), "{rows:#?}");
    assert!(
        !terminal.main_text().contains("restarting the program"),
        "{}",
        terminal.main_text()
    );

    // A panic ends it, the terminal is as it was, and the run waits for a
    // save.
    terminal.keys(b"!");
    terminal.ended(1);
    assert!(terminal.main_text().contains("asked to panic"));
    assert_eq!(terminal.stty(), before);

    // A save runs it again. `q` returns from its `main`, which ends the run
    // with status 0 (#1800), and the terminal is as it was.
    edit(&app, "\"tui-three\"", "\"tui-four\"");
    terminal.told("restarting");
    terminal.shows("tui-four");
    terminal.keys(b"q");
    let status = terminal.child.wait().unwrap();
    assert!(status.success(), "{status}\n{}", terminal.main_text());
    assert_eq!(terminal.stty(), before);
}

/// SIGINT reaches the program, as Ctrl-C does under `cargo run`, though
/// `rawr-import` blocks it in every thread and its runners start with that
/// mask: each runner clears it before anything else (#1755). It ends the
/// program, and the run with the status a shell gives it, 130, with the
/// terminal as it was.
#[test]
fn sigint_at_the_terminal_ends_the_program_and_the_run_as_under_cargo_run() {
    let root = ISLANDS.lease(&[]);
    let mut terminal = Terminal::start(&root);
    let before = terminal.stty();
    terminal.shows("tui-one");
    terminal.signal_foreground(nix::sys::signal::Signal::SIGINT);
    let status = terminal.child.wait().unwrap();
    assert_eq!(status.code(), Some(130), "{}", terminal.main_text());
    assert_eq!(terminal.stty(), before);
}
