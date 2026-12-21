//! A launch's progress on stderr: a block a terminal redraws in place.
//!
//! The block's header names what the launch prepares and its whole time.
//! Under it is one line per task, in the order each began, with the task's
//! own time: each step of the launch's own sequence, in plain words, such
//! as "loading your program" or "checking your code" (#1763), and
//! the work a thread does alongside it, such as compiling rawr's runtime
//! ([`lane`], [`task`]). A step the launch enters again, as one that
//! prepares again does, goes on on its own line. A task Cargo builds says
//! the units it has finished of the total, and the crate that has compiled
//! longest of those still compiling. The total of the dependencies' build
//! is the unit graph's count, else the previous cold launch's count for
//! that stage (kept in `<project>/target/rawr/cache/progress`), said as
//! "about". Counts come from Cargo's own output, read line by line: one
//! stdout JSON line per finished unit (`--message-format json`), and one
//! `Compiling` stderr line per package it starts. Each count belongs to its
//! task, so a step never shows the crates an earlier step counted. While
//! nothing moves, only the clocks do. Related steps of the launch's own
//! sequence share a group's row, such as "resolving your dependencies":
//! while the group runs, its sub-steps that run or took a moment are
//! indented under it, and once done it is one row with its total. Every
//! time reads `9.5s`, and a row's sits in a column of one width, so
//! the rows' times line up and keep their place. Once the window is up,
//! the block gives way to its finished form, headed `rawr ready in`, with
//! the rows that took a moment and the work done alongside marked so.
//!
//! A log has no block: it gets a plain line as each step begins, with the
//! time since the launch began, and a last line that says the same report.
//!
//! A Cargo child that waits for a lock another Cargo holds says so on its
//! stderr, and rawr says so of its own locks, such as the store's. The
//! task's row then says that it waits, for what, and for how long, as long
//! as nothing else is said. A wait is no work: a row's time, a group's and
//! the report's leave it out, and only the header's clock, the launch's
//! whole time, counts it. A log, which has no row, keeps the wait's own
//! line, Cargo's marked as Cargo's.
//!
//! A launch whose first step settles within [`QUIET`] prints nothing, so
//! warm launches stay silent; once shown, the block stays up to the moment
//! the window appears. A launch that fails, or a process told to stop, as
//! Ctrl+C tells it, leaves the block's last frame on the screen, what it
//! was doing marked so, with the cursor on the line below ([`stop`]). A
//! step begins where its work
//! does: a Cargo child of its kind, the runner's generation (building your
//! program) and the runner's build, a hit included (starting your
//! program).
//!
//! A check shows its phase on the same line instead: the phase's name, and
//! for extraction the units Cargo has finished of the planned total. It has
//! no clock, and is redrawn only when the phase or its count moves.
//!
//! One printer thread owns the line, the lines printed above it and the
//! lines held while a program has the terminal raw, with each round's
//! counts. Every other thread sends it events. A line, a launch's end, a
//! restore and a [`flush`] wait for its answer, so what they print is on
//! stderr when they return and keeps its order against the caller's own
//! writes. A count or a move of the line is sent without waiting. The
//! observer a command names, such as a supervising `rawr mcp`, hears the
//! same text whenever it changes, with the clock in whole minutes.

use std::io::{IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use rawr_import_model::progress::hook;

const STAGES: [&str; 4] = [
    "resolving dependencies",
    "building API",
    "building runner",
    "starting",
];
const QUIET: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(250);

/// One package Cargo builds, as its `Compiling` line and its artifacts name
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Package {
    name: String,
    version: String,
}

/// A wait for a lock another process holds: what the line says it waits
/// for, the directory the lock covers when it names one, and since when
/// the wait was heard.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wait {
    what: String,
    place: Option<PathBuf>,
    since: Instant,
}

/// One line a Cargo child wrote, or a wait of rawr's own, that moves the
/// status line.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Said {
    /// A unit finished: an artifact, fresh or built, or a build script's
    /// run. It names the package when its library or binary is done.
    Finished(Option<Package>),
    /// Cargo started compiling a package.
    Compiling(Package),
    /// The launch waits for `what` another process holds, such as
    /// "another cargo to release target-textfix", a lock on `place` when
    /// it names the directory apart.
    Waits {
        what: String,
        place: Option<PathBuf>,
    },
    /// Any other line on Cargo's stderr, or a wait of rawr's own that
    /// ended: the launch is past any wait.
    Moved,
    /// The child ended, so nothing it started is still compiling.
    Ended,
}

struct State {
    launch: Option<Instant>,
    /// What the launch prepares, as its header names it.
    project: String,
    /// The places a wait's row names in short: the project's own store,
    /// which it leaves unnamed, and the home directory, said as `~`.
    places: Places,
    stage: usize,
    /// When the launch's own task began.
    since: Option<Instant>,
    /// Each task the launch ran, in the order each began: its own
    /// sequence's steps and the work it does alongside them.
    tasks: Vec<Task>,
    /// The task of the launch's own sequence that runs now.
    main: Option<usize>,
    units: Option<usize>,
    tick: usize,
    /// How many terminal lines the block covers while it is drawn.
    drawn: usize,
    /// Whether the launch was shown at all: drawn or announced.
    shown: bool,
    /// What a plain line last said: the task, and whether Cargo waited.
    announced: Option<(&'static str, bool)>,
    notes: Vec<String>,
    file: Option<PathBuf>,
    /// The previous cold launch's finished units per stage.
    previous: Option<[usize; 4]>,
    current: [usize; 4],
    compiled: bool,
    /// Whether this process shows a check's phases.
    phases: bool,
    phase: Option<&'static str>,
    /// The step of its stage a launch named last, which names its task in
    /// place of the stage (#1763).
    step: Option<&'static str>,
    /// Units Cargo finished in a check's extracting phase.
    extracted: usize,
    /// What the observer heard last of this launch.
    observed: Option<String>,
}

/// What a task's Cargo child said so far.
#[derive(Clone, Debug, Default)]
struct Counts {
    /// Units Cargo finished.
    finished: usize,
    /// Packages Cargo started compiling.
    compiling: usize,
    /// The packages still compiling, oldest first.
    building: Vec<Package>,
    waiting: Option<Wait>,
}

impl Counts {
    /// Take what a Cargo child said `at`, and give back the wait it ended:
    /// anything but the same wait said again ends the one before.
    fn hear(&mut self, said: Said, at: Instant) -> Option<Wait> {
        match said {
            Said::Finished(package) => {
                self.finished += 1;
                if let Some(package) = package {
                    self.building.retain(|building| *building != package);
                }
            }
            Said::Compiling(package) => {
                self.compiling += 1;
                self.building.push(package);
            }
            Said::Waits { what, place } => {
                if self
                    .waiting
                    .as_ref()
                    .is_some_and(|wait| wait.what == what && wait.place == place)
                {
                    return None;
                }
                return self.waiting.replace(Wait {
                    what,
                    place,
                    since: at,
                });
            }
            Said::Moved => {}
            Said::Ended => self.building.clear(),
        }
        self.waiting.take()
    }
}

/// One piece of a launch's work, on a line of its own: a step of the
/// launch's own sequence, or work a thread does alongside it.
#[derive(Clone, Debug)]
struct Task {
    name: &'static str,
    /// The lane of the thread that does it: `None` for the launch's own
    /// sequence ([`alongside`]).
    lane: Option<&'static str>,
    /// Its time in earlier passes, as a launch that prepares again
    /// enters a step again.
    spent: Duration,
    /// When its current pass began, while it runs.
    running: Option<Instant>,
    /// The time its ended waits for other processes' locks took, in every
    /// pass: time it spent, but no work of its own.
    waited: Duration,
    counts: Counts,
    /// The most units it finished in any pass.
    crates: usize,
}

impl Task {
    const fn new(name: &'static str, lane: Option<&'static str>, at: Instant) -> Self {
        Self {
            name,
            lane,
            spent: Duration::ZERO,
            running: Some(at),
            waited: Duration::ZERO,
            counts: Counts {
                finished: 0,
                compiling: 0,
                building: Vec::new(),
                waiting: None,
            },
            crates: 0,
        }
    }

    /// Its own time to `now`: the time it ran, less its waits for other
    /// processes' locks, which are no work of its own.
    fn took(&self, now: Instant) -> Duration {
        let ran = self.spent
            + self
                .running
                .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        ran.saturating_sub(self.waited(now))
    }

    /// The time its waits for other processes' locks took to `now`, the
    /// one it waits in counted.
    fn waited(&self, now: Instant) -> Duration {
        self.waited
            + self.counts.waiting.as_ref().map_or(Duration::ZERO, |wait| {
                now.saturating_duration_since(wait.since)
            })
    }

    /// Take what its Cargo child, or a wait of rawr's own, said `at`.
    fn hear(&mut self, said: Said, at: Instant) {
        if let Some(wait) = self.counts.hear(said, at) {
            self.waited += at.saturating_duration_since(wait.since);
        }
    }

    /// End its current pass `at`, and any wait with it.
    fn end(&mut self, at: Instant) {
        if let Some(since) = self.running.take() {
            self.spent += at.saturating_duration_since(since);
        }
        self.crates = self.crates.max(self.counts.finished);
        self.counts.building.clear();
        if let Some(wait) = self.counts.waiting.take() {
            self.waited += at.saturating_duration_since(wait.since);
        }
    }

    /// The group its row nests under: only the launch's own steps group.
    fn member(&self) -> Option<Member> {
        self.lane.is_none().then(|| member(self.name)).flatten()
    }

    /// Begin another pass `at`, its counts anew.
    fn resume(&mut self, at: Instant) {
        if let Some(wait) = self.counts.waiting.take() {
            self.waited += at.saturating_duration_since(wait.since);
        }
        self.running = Some(at);
        self.counts = Counts::default();
    }
}

/// What a launch's own sequence is doing, in plain words: the step it
/// named last. Every piece of work names its step as it begins (a stage
/// is entered with one, [`stage`]), so no work is billed to another's
/// name; a check's short phase names read as words here.
fn step_name(step: &'static str) -> &'static str {
    match step {
        "reading API" => "reading dependency APIs",
        "classifying" => "classifying API items",
        "generating" => "generating bindings",
        "checking" => "checking the program",
        EXTRACTING => NIGHTLY_CHECK,
        other => other,
    }
}

/// The step of a launch's own sequence that the nightly's check of the
/// dependencies is, whose unit graph counts its total ([`plan`]).
pub(crate) const NIGHTLY_CHECK: &str = "type-checking dependencies";

/// The phase whose line counts Cargo's finished units.
const EXTRACTING: &str = "extracting";

/// The printer thread's inbox ([`printer`]).
static PRINTER: OnceLock<mpsc::Sender<Event>> = OnceLock::new();
/// How many lines [`note`] and [`say`] have printed in this process.
static SAID: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Whether this thread is the printer, which hears no event it sends.
    static PRINTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Who hears each change to a launch's line beside the status line, such
/// as a supervising `rawr mcp` (set once by the command).
static OBSERVER: OnceLock<Observer> = OnceLock::new();

/// Hears a stage's name and what the launch's line says.
type Observer = fn(&str, &str);

/// What the printer thread hears: a change to the status line, a line to
/// print above it, a count toward a round, or a question with the sender
/// that takes its answer. An event that carries `done` is answered once
/// its output is written.
enum Event {
    Begin {
        at: Instant,
        step: &'static str,
        project: String,
        /// The project's rawr directory, which holds its progress record
        /// and its store.
        rawr: PathBuf,
        previous: Option<[usize; 4]>,
    },
    Finish {
        success: bool,
        done: mpsc::Sender<()>,
    },
    BeginPhases,
    /// `mark` is when the phase began, when it counts toward a round.
    Phase {
        phase: &'static str,
        mark: Option<Instant>,
    },
    Stage {
        stage: usize,
        step: &'static str,
        at: Instant,
        mark: Option<Instant>,
    },
    Again {
        step: &'static str,
        at: Instant,
        mark: Option<Instant>,
    },
    Plan(usize),
    /// A line of a Cargo child's, or a wait of rawr's own, heard `at` in
    /// `lane` ([`alongside`]).
    Said {
        lane: Option<&'static str>,
        said: Said,
        at: Instant,
    },
    /// `lane` began the task `name` alongside the launch, `at`.
    Alongside {
        name: &'static str,
        lane: &'static str,
        at: Instant,
    },
    /// `lane` ended its task, `at`.
    Done {
        lane: &'static str,
        at: Instant,
    },
    Line {
        line: String,
        done: mpsc::Sender<()>,
    },
    /// A line that says the launch waits for a lock, which a launch's
    /// block says on the waiting row instead ([`blocked`]).
    Blocked {
        line: String,
        done: mpsc::Sender<()>,
    },
    Note {
        key: String,
        line: String,
        done: mpsc::Sender<()>,
    },
    /// A runner that had the terminal ended and its modes are back.
    Restored(mpsc::Sender<()>),
    Flush(mpsc::Sender<()>),
    /// The process ends, its launch unfinished or not: as [`Event::Flush`],
    /// but a launch's block stays on the screen as its last frame.
    Stop(mpsc::Sender<()>),
    BeginRound,
    Count {
        stage: fn(&mut Round) -> &mut usize,
        amount: usize,
    },
    Rounds(mpsc::Sender<Vec<Round>>),
    Phases {
        round: usize,
        answer: mpsc::Sender<Phases>,
    },
}

/// What the printer thread alone holds: the status line, the lines held
/// while a program has the terminal raw, and each round with the phases
/// it began.
struct Printer {
    line: State,
    held: Vec<String>,
    rounds: Vec<Round>,
    marks: Vec<(usize, &'static str, Instant)>,
    /// When a launch's line is drawn again, so its spinner and clock move.
    next_draw: Instant,
    out: Box<dyn Write + Send>,
    /// Whether `out` is a terminal, where the line is drawn in place.
    terminal: bool,
    /// How `out` is drawn: the terminal's style, read as it draws, or a
    /// log's.
    styled: fn() -> Style,
}

/// Tell `observer` each launch's stage and what its line says, whenever
/// that changes. The first observer a process names is the one it keeps.
pub fn listen(observer: fn(&str, &str)) {
    let _ = OBSERVER.set(observer);
}

fn report(state: &mut State) {
    let Some(observer) = OBSERVER.get() else {
        return;
    };
    let text = state.status(Instant::now(), Clock::Minutes).plain(" · ");
    if state.observed.as_ref() != Some(&text) {
        observer(STAGES[state.stage.clamp(1, STAGES.len()) - 1], &text);
        state.observed = Some(text);
    }
}

/// Show what the model and a program's check report (`hook`) from now on.
/// A binary installs it first thing in its `main`, so no report made before
/// the printer starts is lost.
pub fn install() {
    hook::install(reported);
}

/// The printer thread's inbox, spawning the thread on first use. A thread
/// that cannot spawn drops the inbox's receiver, so every send fails and
/// each caller writes for itself.
fn printer() -> &'static mpsc::Sender<Event> {
    PRINTER.get_or_init(|| {
        install();
        let (sender, events) = mpsc::channel();
        let printer = Printer::new(Box::new(std::io::stderr()), std::io::stderr().is_terminal());
        let _ = std::thread::Builder::new()
            .name("rawr-printer".into())
            .spawn(move || printer.run(&events));
        sender
    })
}

/// Send `event` to the printer thread. The event comes back when no
/// printer hears it: on the printer thread itself, or once it is gone.
fn send(event: Event) -> Result<(), Event> {
    if PRINTING.get() {
        return Err(event);
    }
    printer().send(event).map_err(|error| error.0)
}

/// Send the event `asking` makes and wait for its answer, or `None` when
/// no printer heard it or the printer ended before answering.
fn ask<T>(asking: impl FnOnce(mpsc::Sender<T>) -> Event) -> Option<T> {
    let (answer, answered) = mpsc::channel();
    send(asking(answer)).ok()?;
    answered.recv().ok()
}

/// Write `line` to stderr from the calling thread, which no printer hears.
fn write_here(line: &str) {
    eprint!("{line}");
    if !line.ends_with('\n') {
        eprintln!();
    }
}

/// Start showing progress for one launch of the project at `project`, to
/// its [`finish`], with `step`, the work the launch begins with.
pub fn begin(project: &Path, step: &'static str) {
    let rawr = rawr_location::rawr_directory_here(project);
    let previous = std::fs::read_to_string(rawr.join(PROGRESS))
        .ok()
        .and_then(|text| parse(&text));
    LAUNCHING.store(true, Ordering::Relaxed);
    let _ = send(Event::Begin {
        at: Instant::now(),
        step,
        project: project
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        rawr,
        previous,
    });
}

/// Where a project's rawr directory keeps the previous cold launch's
/// counts.
const PROGRESS: &str = "cache/progress";

/// `path` with its links resolved, so two names of one directory compare
/// equal; as it is when it can't be resolved.
fn canonical(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

/// Whether a launch shows its progress now ([`begin`] to [`finish`]).
static LAUNCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a launch shows its progress now, so its block names the tasks
/// that a command without one says in a line of their own.
pub(crate) fn launching() -> bool {
    LAUNCHING.load(Ordering::Relaxed)
}

thread_local! {
    /// The lane of the work this thread does alongside a launch's own
    /// sequence ([`alongside`]), `None` on the sequence's own threads.
    static LANE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Run `work` on this thread as a lane of its own alongside the launch's
/// sequence: what it does never moves the sequence's stage or its count,
/// and each task it names with [`task`] is a line of its own.
pub fn lane<T>(lane: &'static str, work: impl FnOnce() -> T) -> T {
    let outer = LANE.replace(Some(lane));
    let done = uncounted(work);
    LANE.set(outer);
    done
}

/// Run `work` as the task `name`, on a line of its own beside the launch's
/// sequence, in this thread's lane, or a lane `name` names.
pub(crate) fn task<T>(name: &'static str, work: impl FnOnce() -> T) -> T {
    let own = LANE.get().is_none();
    let lane = LANE.get().unwrap_or(name);
    if own {
        LANE.set(Some(lane));
    }
    let _ = send(Event::Alongside {
        name,
        lane,
        at: Instant::now(),
    });
    let done = work();
    let _ = send(Event::Done {
        lane,
        at: Instant::now(),
    });
    if own {
        LANE.set(None);
    }
    done
}

/// Clear the status line: the window is up (`success`), or the launch failed.
/// A successful launch that compiled anything records its stages for the next.
/// It returns once the line is cleared.
pub fn finish(success: bool) {
    LAUNCHING.store(false, Ordering::Relaxed);
    let _ = ask(|done| Event::Finish { success, done });
}

/// Show a check's phases on the status line, to its [`finish`].
pub fn begin_phases() {
    let _ = send(Event::BeginPhases);
}

/// Enter `phase` of a check. During a launch, the phase is the step of
/// its stage the line names; outside a check or a launch, nothing is
/// shown.
pub fn phase(phase: &'static str) {
    if LANE.get().is_some() {
        return;
    }
    let _ = send(Event::Phase {
        phase,
        mark: mark_here(),
    });
}

/// When a phase entered now begins for its round: never on a thread
/// [`uncounted`].
fn mark_here() -> Option<Instant> {
    (!UNCOUNTED.get()).then(Instant::now)
}

/// Print `line` once per process, above the status line. It returns once
/// the line is written or held.
pub fn note(key: &str, line: &str) {
    let heard = ask(|done| Event::Note {
        key: key.into(),
        line: line.into(),
        done,
    });
    if heard.is_none() {
        SAID.fetch_add(1, Ordering::Relaxed);
        write_here(line);
    }
}

/// Print `line` above the status line, every time.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn say(line: &str) {
    SAID.fetch_add(1, Ordering::Relaxed);
    print(line.to_owned());
}

/// Print `line` above the status line, or hold it while a program has the
/// terminal raw. It returns once the line is written or held, so it keeps
/// its order against what the caller writes to stderr next.
pub fn print(line: String) {
    let heard = ask(|done| Event::Line {
        line: line.clone(),
        done,
    });
    if heard.is_none() {
        write_here(&line);
    }
}

/// Print the lines held while a runner had the terminal raw, now that its
/// modes are back, and clear a finished launch's line its screen kept.
/// It returns once they are written.
pub(crate) fn restored() {
    let _ = ask(Event::Restored);
}

/// Write everything sent to the printer before this call, clear the status
/// line and print the held lines unless a program still has the terminal
/// raw. It returns once they are written. A process calls it before a
/// panic's message, which a caught panic may outlive.
pub fn flush() {
    let _ = ask(Event::Flush);
}

/// [`flush`] as the process ends, told to stop or before its launch
/// finished: the launch's block stops moving and stays on the screen as
/// its last frame, what it was doing marked interrupted, with the cursor
/// on the line below, as Cargo leaves its last line.
pub fn stop() {
    LAUNCHING.store(false, Ordering::Relaxed);
    let _ = ask(Event::Stop);
}

/// How many times this process ran Cargo's resolution of the program's
/// dependencies, built them with the nightly, and ran the probe that
/// extracts their API ([`work`]).
static RESOLVED: AtomicUsize = AtomicUsize::new(0);
static BUILT: AtomicUsize = AtomicUsize::new(0);
static PROBED: AtomicUsize = AtomicUsize::new(0);
/// How many API tables this process read from the store.
static LOADED: AtomicUsize = AtomicUsize::new(0);

/// Count one run of Cargo's resolution.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn resolved() {
    RESOLVED.fetch_add(1, Ordering::Relaxed);
}

/// Count one nightly build of the dependencies.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn built() {
    BUILT.fetch_add(1, Ordering::Relaxed);
}

/// Count one run of the probe.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn probed() {
    PROBED.fetch_add(1, Ordering::Relaxed);
    count_round(|round| &mut round.probed, 1);
}

/// How many units this process's runner builds compiled: the artifacts
/// Cargo reported that it did not find fresh ([`runner_units`]).
static RUNNER_UNITS: AtomicUsize = AtomicUsize::new(0);
/// How many times this process ran Cargo to build a runner.
static RUNNER_BUILDS: AtomicUsize = AtomicUsize::new(0);
/// Whether a round grew what the next check includes from source since
/// the last runner build ([`grew_from_source`]).
static GREW_FROM_SOURCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Note that a round grew what the next check includes from source
/// (D1130.1): the prepared set covers what it runs, so a runner build
/// again after it is a miss of the prepared set.
fn grew_from_source() {
    GREW_FROM_SOURCE.store(true, Ordering::Relaxed);
}

/// Count one runner build and the units it compiled, from its JSON
/// `messages`. With `RAWR_VERBOSE`, say which units it compiled, in
/// Cargo's order, and the time from its start to its last artifact,
/// `took` (#1795).
pub(crate) fn runner_built(messages: &[u8], took: Duration) {
    let built = RUNNER_BUILDS.fetch_add(1, Ordering::Relaxed);
    let compiled = compiled_units(messages);
    RUNNER_UNITS.fetch_add(compiled.len(), Ordering::Relaxed);
    // A build again after a round that grew what the check includes from
    // source is one the prepared set should have covered (D1130.1).
    let grew = GREW_FROM_SOURCE.swap(false, Ordering::Relaxed);
    if !verbose() {
        return;
    }
    if grew && built > 0 && !compiled.is_empty() {
        say(
            "rawr-import: the runner builds again after a round that grew what its check \
             includes from source: a miss of the prepared set",
        );
    }
    say(&format!(
        "rawr-import: the runner build compiled {} units in {:.1} s: {}",
        compiled.len(),
        took.as_secs_f64(),
        compiled.join(", "),
    ));
}

/// With `RAWR_VERBOSE`, name the first entry where `stored` and `observed`
/// differ, each as JSON, or the one only one side holds (D1167.4).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn first_difference<T: PartialEq + serde::Serialize>(
    what: &str,
    stored: &[T],
    observed: &[T],
) {
    if !verbose() {
        return;
    }
    let json = |entry: Option<&T>| {
        entry.map_or_else(
            || "nothing".to_owned(),
            |entry| serde_json::to_string(entry).unwrap_or_else(|error| error.to_string()),
        )
    };
    let at = stored
        .iter()
        .zip(observed)
        .position(|(stored, observed)| stored != observed)
        .unwrap_or(stored.len().min(observed.len()));
    say(&format!(
        "rawr-import: the first {what} that differs, at {at} of {} stored and {} observed: \
         stored {}, observed {}",
        stored.len(),
        observed.len(),
        json(stored.get(at)),
        json(observed.get(at)),
    ));
}

/// Count the units one nightly check compiled, from its JSON `messages`,
/// toward the current round. With `RAWR_VERBOSE`, say which, in Cargo's
/// order, and the time from its start to its end, `took` (#1815).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn nightly_checked(messages: &[u8], took: Duration) {
    let compiled = compiled_units(messages);
    count_round(|round| &mut round.compiled, compiled.len());
    if verbose() {
        say(&format!(
            "rawr-import: the nightly check compiled {} units in {:.1} s: {}",
            compiled.len(),
            took.as_secs_f64(),
            compiled.join(", "),
        ));
    }
}

/// With `RAWR_VERBOSE`, say how long one step of a round took, `took`:
/// the steps of a native save's preparation besides its nightly check and
/// its probe, and the check of the program (#1794).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn timed(step: &str, took: Duration) {
    if verbose() && !UNCOUNTED.get() {
        say(&format!(
            "rawr-import: {step} in {:.1} s",
            took.as_secs_f64()
        ));
    }
}

/// With `RAWR_VERBOSE`, say how long each step of the program's check
/// took, in order: loading it, installing the crates' facades, resolving
/// it, lowering it for its uses, and requiring them of the facade.
fn checked_steps(steps: &[(&str, Duration)]) {
    if !verbose() || UNCOUNTED.get() {
        return;
    }
    let steps = steps
        .iter()
        .map(|(step, took)| format!("{step} {:.1} s", took.as_secs_f64()))
        .collect::<Vec<_>>();
    say(&format!(
        "rawr-import: the program's check took: {}",
        steps.join(", ")
    ));
}

/// With `RAWR_VERBOSE`, say how long one run of the probe took, `took`.
#[cfg(feature = "rustc-driver")]
pub(crate) fn probe_ran(took: Duration) {
    if verbose() {
        say(&format!(
            "rawr-import: the probe ran in {:.1} s",
            took.as_secs_f64()
        ));
    }
}

thread_local! {
    /// Whether this thread rendered a runner's sources since its last
    /// generation said so ([`rendered`]).
    static RENDERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Mark the runner's sources as rendered by this thread's generation, not
/// kept from an earlier rendering (#1821).
pub fn rendered() {
    RENDERED.set(true);
}

/// With `RAWR_VERBOSE`, say how the runner's tables split: the adapter
/// table's lines and the structural rows (`runner::workspace::TABLES_PATH`).
pub fn tables_split(adapters: usize, structural: usize) {
    if verbose() {
        say(&format!(
            "rawr-import: the runner's tables hold {:.1} MB of adapter lines and {:.1} MB of \
             structural rows",
            adapters as f64 / 1_048_576.0,
            structural as f64 / 1_048_576.0,
        ));
    }
}

/// With `RAWR_VERBOSE`, say how many trait impl members the program's
/// adapters hold at the instances of its types its own entries hold, which
/// no use of its names (D1159).
pub(crate) fn joined(members: usize) {
    if verbose() {
        say(&format!(
            "rawr-import: the program's adapters hold {members} trait impl members its held \
             instances join"
        ));
    }
}

/// With `RAWR_VERBOSE`, say how many recorded calls of trait impls'
/// bodies the program's adapters hold at the instances of their traits
/// the start holds (D1157.2, D1159.1).
pub(crate) fn held(calls: usize) {
    if verbose() {
        say(&format!(
            "rawr-import: the program's adapters hold {calls} recorded calls of trait impls' \
             bodies at their traits' held instances"
        ));
    }
}

/// With `RAWR_VERBOSE`, say how many calls at a trait's object the
/// program's adapters hold at a crate type a crate's body coerces to it
/// too (D1157.2, D1159.1).
pub(crate) fn objected(calls: usize) {
    if verbose() {
        say(&format!(
            "rawr-import: the program's adapters hold {calls} calls at a trait's object at the \
             types crates' bodies coerce to it"
        ));
    }
}

/// With `RAWR_VERBOSE`, say how many members of crates' generic trait
/// impls the contract holds, which a type's demand reads with it
/// (D1158.2, D1159).
pub(crate) fn generic_members(members: usize) {
    if verbose() {
        say(&format!(
            "rawr-import: the contract holds {members} members of generic trait impls"
        ));
    }
}

/// How many adapter bodies the runner's generation rendered of each kind,
/// with their bytes (#2698).
static ADAPTERS: std::sync::Mutex<std::collections::BTreeMap<&'static str, (usize, usize)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Count one adapter body of `kind`, `bytes` long, toward the next
/// [`runner_generated`].
pub fn adapter_rendered(kind: &'static str, bytes: usize) {
    if !verbose() {
        return;
    }
    let mut adapters = ADAPTERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (count, total) = adapters.entry(kind).or_default();
    *count += 1;
    *total += bytes;
}

/// The adapter bodies counted since the last call, by kind, as one line's
/// text: `fields 3,604 in 9.1 MB`.
fn adapters_said() -> String {
    let taken = std::mem::take(
        &mut *ADAPTERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    let mut sorted = taken.into_iter().collect::<Vec<_>>();
    sorted.sort_by_key(|(_, (_, bytes))| std::cmp::Reverse(*bytes));
    sorted
        .iter()
        .map(|(kind, (count, bytes))| {
            format!("{kind} {count} in {:.1} MB", *bytes as f64 / 1_048_576.0)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// With `RAWR_VERBOSE`, say how long generating a runner's sources took,
/// `took`, and how many of its `files` it rendered: all of them, or none
/// when it kept an earlier rendering of the same inputs (#1816, #1821).
pub(crate) fn runner_generated(took: Duration, files: usize) {
    let rendered = if RENDERED.replace(false) { files } else { 0 };
    if verbose() {
        say(&format!(
            "rawr-import: the runner's sources were generated in {:.1} s: rendered {rendered} of {files} files",
            took.as_secs_f64()
        ));
        let adapters = adapters_said();
        if !adapters.is_empty() {
            say(&format!(
                "rawr-import: the runner's adapter bodies by kind: {adapters}"
            ));
        }
    }
}

/// With `RAWR_VERBOSE`, say how the runner's Rust sources, `files` by
/// path and size, split by the unit that compiles them and by file:
/// what the first runner build compiles, crate by crate (#2698).
pub(crate) fn runner_sources<'p>(files: impl Iterator<Item = (&'p str, usize)>) {
    if !verbose() {
        return;
    }
    let (units, names) = source_split(files);
    let largest = |split: &std::collections::BTreeMap<&str, usize>| {
        let mut sorted = split.iter().collect::<Vec<_>>();
        sorted.sort_by(|left, right| right.1.cmp(left.1).then(left.0.cmp(right.0)));
        sorted
            .iter()
            .take(16)
            .map(|(name, bytes)| format!("{name} {:.1} MB", **bytes as f64 / 1_048_576.0))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let total = units.values().sum::<usize>();
    say(&format!(
        "rawr-import: the runner's Rust sources are {:.1} MB in {} units; by unit: {}; by file: {}",
        total as f64 / 1_048_576.0,
        units.len(),
        largest(&units),
        largest(&names),
    ));
}

/// The bytes of the `.rs` files of `files` by the unit that compiles
/// each, a crate under `rawr-crates/` or the runner's own, and by file
/// name.
fn source_split<'p>(
    files: impl Iterator<Item = (&'p str, usize)>,
) -> (
    std::collections::BTreeMap<&'p str, usize>,
    std::collections::BTreeMap<&'p str, usize>,
) {
    let mut units = std::collections::BTreeMap::new();
    let mut names = std::collections::BTreeMap::new();
    for (path, bytes) in files.filter(|(path, _)| path.ends_with(".rs")) {
        let unit = path
            .strip_prefix("rawr-crates/")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("runner");
        *units.entry(unit).or_insert(0) += bytes;
        let name = path.rsplit('/').next().unwrap_or(path);
        *names.entry(name).or_insert(0) += bytes;
    }
    (units, names)
}

/// With `RAWR_VERBOSE`, say how long staging a runner's sources for its
/// build took, `took`, and how many of its `files` it wrote, `written`:
/// the others were there as they are (#1816).
pub(crate) fn runner_staged(took: Duration, written: usize, files: usize) {
    if verbose() {
        say(&format!(
            "rawr-import: the runner's sources were staged in {:.1} s: wrote {written} of {files} files",
            took.as_secs_f64()
        ));
    }
}

/// With `RAWR_VERBOSE`, say how long the API graph a warm start deferred
/// took to build off the start's path, `took` (#1815).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn deferred_graph(took: Duration) {
    if verbose() {
        say(&format!(
            "rawr-import: the API graph a start deferred built in the background in {:.1} s",
            took.as_secs_f64()
        ));
    }
}

/// With `RAWR_VERBOSE`, say how long reading and settling a replayed API's
/// fragments took off the replay's path, `took` (#1815).
#[cfg(feature = "rustc-driver")]
pub(crate) fn kept_reads(took: Duration) {
    if verbose() {
        say(&format!(
            "rawr-import: the API's fragments were read and settled in the background in {:.1} s",
            took.as_secs_f64()
        ));
    }
}

/// With `RAWR_VERBOSE`, say how long a round waited, `took`, for the API
/// graph a background build held (#1815).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn waited_for_graph(took: Duration) {
    if verbose() && !UNCOUNTED.get() {
        say(&format!(
            "rawr-import: the round waited {:.1} s for the API graph a background build held",
            took.as_secs_f64()
        ));
    }
}

/// With `RAWR_VERBOSE`, say how long a round took, `took`, to build the API
/// graph again from its stored product (#1815).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn rebuilt_graph(took: Duration) {
    count_round(|round| &mut round.rebuilt, 1);
    if verbose() && !UNCOUNTED.get() {
        say(&format!(
            "rawr-import: the round built the API graph from the store in {:.1} s",
            took.as_secs_f64()
        ));
    }
}

/// Count one API graph a round framed from a kept graph of the same
/// content under another build, in place of building it from the store
/// (#1786).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn framed_graph() {
    count_round(|round| &mut round.framed, 1);
}

/// Count one stored classification a round decoded, as the one an owner
/// kept was of another API or another classification (#1786).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn replayed_classification() {
    count_round(|round| &mut round.replayed, 1);
}

/// Count one API graph a round built from the store because the kept graph
/// of the same content could not be framed by its build; with
/// `RAWR_VERBOSE`, say so.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn unframed_graph() {
    count_round(|round| &mut round.rebuilt, 1);
    if verbose() && !UNCOUNTED.get() {
        say("rawr-import: the round could not frame the kept API graph, so it built it from the store");
    }
}

/// The names of the units Cargo's JSON `messages` say it compiled: each
/// artifact it did not find fresh.
fn compiled_units(messages: &[u8]) -> Vec<String> {
    messages
        .split(|byte| *byte == b'\n')
        .filter(|line| {
            count(line, b"\"reason\":\"compiler-artifact\"") > 0
                && count(line, b"\"fresh\":false") > 0
        })
        .map(|line| {
            serde_json::from_slice::<serde_json::Value>(line)
                .ok()
                .and_then(|message| message["target"]["name"].as_str().map(str::to_owned))
                .unwrap_or_default()
        })
        .collect()
}

/// Whether `RAWR_VERBOSE` asks the process to say what it did.
pub fn verbose() -> bool {
    std::env::var_os("RAWR_VERBOSE").is_some_and(|value| !value.is_empty() && value != "0")
}

/// How many units this process's runner builds compiled: a warm start's
/// build finds every unit fresh and compiles none.
#[must_use]
pub fn runner_units() -> usize {
    RUNNER_UNITS.load(Ordering::Relaxed)
}

/// How many times this process ran Cargo to build a runner.
#[must_use]
pub fn runner_builds() -> usize {
    RUNNER_BUILDS.load(Ordering::Relaxed)
}

/// How many times this process walked a runner's read-set closure, each
/// walk visiting every entry of it: a check of the entries' current
/// inputs, or of their storage alone (#1760).
static READ_SET_WALKS: AtomicUsize = AtomicUsize::new(0);

/// Count one walk of a runner's read-set closure.
pub(crate) fn walked_read_set() {
    READ_SET_WALKS.fetch_add(1, Ordering::Relaxed);
}

/// How many times this process walked a runner's read-set closure: a
/// start that needs no native build walks it once (#1760).
#[must_use]
pub fn read_set_walks() -> usize {
    READ_SET_WALKS.load(Ordering::Relaxed)
}

/// What this process's typed store did so far, one counter per cost that
/// grows with the whole store (#1843, #1844).
static STORE: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

/// One cost of the typed store ([`StoreWork`]).
#[derive(Clone, Copy)]
pub(crate) enum Store {
    /// It decoded the installation ledger from its file.
    LedgerDecode,
    /// It read one candidate index row while sizing the index.
    IndexRow,
    /// It flushed a file or directory to the drive, and the drive's cache
    /// to lasting storage.
    FullSync,
    /// It pushed a file or directory's writes to the drive, to last with
    /// the next flush.
    Push,
    /// It published one node.
    Publication,
    /// It checked one read-set entry against its storage.
    EntryWalked,
}

/// Count `amount` of one store cost.
pub(crate) fn store(cost: Store, amount: usize) {
    STORE[cost as usize].fetch_add(amount, Ordering::Relaxed);
}

/// What this process's typed store did so far ([`store_work`]).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StoreWork([usize; 6]);

impl StoreWork {
    /// What the store did since `earlier`.
    #[must_use]
    pub fn since(self, earlier: Self) -> Self {
        Self(std::array::from_fn(|at| self.0[at] - earlier.0[at]))
    }
}

impl std::fmt::Display for StoreWork {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [decodes, rows, flushes, pushes, publications, entries] = self.0;
        write!(
            formatter,
            "ledger decodes {decodes}, index rows read {rows}, flushes {flushes}, \
             pushes {pushes}, node publications {publications}, \
             read-set entries walked {entries}"
        )
    }
}

/// What this process's typed store did so far.
#[must_use]
pub fn store_work() -> StoreWork {
    StoreWork(std::array::from_fn(|at| STORE[at].load(Ordering::Relaxed)))
}

/// Count one API table read from the store.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn loaded() {
    LOADED.fetch_add(1, Ordering::Relaxed);
}

/// What this process has done to read its dependencies' API so far.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Work {
    resolved: usize,
    built: usize,
    probed: usize,
    loaded: usize,
}

impl Work {
    /// How many times Cargo resolved the dependencies.
    #[must_use]
    pub const fn resolved(self) -> usize {
        self.resolved
    }

    /// How many times the nightly built them.
    #[must_use]
    pub const fn built(self) -> usize {
        self.built
    }

    /// How many times the probe extracted their API.
    #[must_use]
    pub const fn probed(self) -> usize {
        self.probed
    }

    /// How many API tables were read from the store.
    #[must_use]
    pub const fn loaded(self) -> usize {
        self.loaded
    }
}

impl std::fmt::Display for Work {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Cargo resolutions {}, nightly builds {}, probes {}",
            self.resolved, self.built, self.probed
        )
    }
}

/// What this process has done to read its dependencies' API so far.
#[must_use]
pub fn work() -> Work {
    Work {
        resolved: RESOLVED.load(Ordering::Relaxed),
        built: BUILT.load(Ordering::Relaxed),
        probed: PROBED.load(Ordering::Relaxed),
        loaded: LOADED.load(Ordering::Relaxed),
    }
}

/// What one round of a check did at each stage: how many resolution
/// harnesses it bound, how many units the nightly compiled, how many build
/// outputs it copied into a resolution bundle and how many bundles it
/// sealed, whether the probe ran, how many definitions the round read from
/// the API, how many compiler sidecars it canonicalized into an API, how
/// many definitions it classified, how many classified paths it generated
/// bindings for, how many of the program's sources it parsed, and how many
/// its check lowered rather than taking an earlier check's. A stage a cache
/// answered counts nothing. Last, what its replays of a stored Cargo view
/// did: how many parsed the view's metadata, how many read and hashed its
/// recorded inputs again, and how many took what this process kept (#1759).
/// And how many API graphs it built from the store, and how many it framed
/// from a kept graph of the same content under another build, and how many
/// stored classifications it decoded (#1786). And how many units of the
/// facades' headers (D604) and how many paths' sites its plans wrote,
/// rather than taking an earlier plan's (#2222).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Round {
    harnessed: usize,
    compiled: usize,
    copied: usize,
    sealed: usize,
    probed: usize,
    read: usize,
    canonicalized: usize,
    classified: usize,
    generated: usize,
    parsed: usize,
    lowered: usize,
    views: Views,
    rebuilt: usize,
    framed: usize,
    replayed: usize,
    headers: usize,
    sites: usize,
}

/// What one round's replays of a stored Cargo view did ([`View`]).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Views {
    parsed: usize,
    compared: usize,
    kept: usize,
}

impl std::fmt::Display for Round {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "harnesses {}, compiled {}, copied {}, sealed {}, probes {}, read {}, \
             canonicalized {}, classified {}, generated {}, parsed {}, lowered {}, \
             Cargo views parsed {}, compared {}, kept {}, \
             API graphs rebuilt {}, framed {}, classifications replayed {}, \
             headers {}, sites {}",
            self.harnessed,
            self.compiled,
            self.copied,
            self.sealed,
            self.probed,
            self.read,
            self.canonicalized,
            self.classified,
            self.generated,
            self.parsed,
            self.lowered,
            self.views.parsed,
            self.views.compared,
            self.views.kept,
            self.rebuilt,
            self.framed,
            self.replayed,
            self.headers,
            self.sites,
        )
    }
}

/// Begin one round of a check: the stages that follow count toward it.
pub fn begin_round() {
    let _ = send(Event::BeginRound);
}

/// How long each phase of the round at `index` took, in order: the last
/// one to now (#1815).
#[must_use]
pub fn phases(index: usize) -> Phases {
    ask(|answer| Event::Phases {
        round: index,
        answer,
    })
    .unwrap_or_default()
}

/// The phases of one round and how long each took ([`phases`]).
#[derive(Default)]
pub struct Phases(Vec<(&'static str, Duration)>);

impl std::fmt::Display for Phases {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (at, (phase, took)) in self.0.iter().enumerate() {
            if at > 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{phase} {:.1} s", took.as_secs_f64())?;
        }
        Ok(())
    }
}

/// The rounds this process began, each with what its stages did.
#[must_use]
pub fn rounds() -> Vec<Round> {
    ask(Event::Rounds).unwrap_or_default()
}

thread_local! {
    /// Whether this thread's work counts toward no round ([`uncounted`]).
    static UNCOUNTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `work` on this thread counting toward no round: what a process
/// does off a round's path, as it reads ahead for the next save, is no
/// stage of whichever round is current when it lands.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn uncounted<T>(work: impl FnOnce() -> T) -> T {
    UNCOUNTED.set(true);
    let done = work();
    UNCOUNTED.set(false);
    done
}

/// Take what the model or a program's check reports (`hook`).
fn reported(report: hook::Report<'_>) {
    match report {
        hook::Report::Classified(definitions) => classified(definitions),
        hook::Report::Generated(outcomes) => generated(outcomes),
        hook::Report::Headed(units) => headed(units),
        hook::Report::Sited(paths) => sited(paths),
        hook::Report::Joined(members) => joined(members),
        hook::Report::Held(calls) => held(calls),
        hook::Report::Objected(calls) => objected(calls),
        hook::Report::GenericMembers(members) => generic_members(members),
        hook::Report::Phase(step) => phase(step),
        hook::Report::GrewFromSource => grew_from_source(),
        hook::Report::CheckedSteps(steps) => checked_steps(steps),
    }
}

/// Add to the current round's count of one stage; outside a round, or
/// [`uncounted`], nothing is counted.
fn count_round(stage: fn(&mut Round) -> &mut usize, amount: usize) {
    if !UNCOUNTED.get() {
        let _ = send(Event::Count { stage, amount });
    }
}

/// Count `definitions` read from the API in this round: those a
/// canonicalization joined and settled, or those decoded from a stored
/// API. A graph built from the last settlement reads none (#1786).
pub(crate) fn read(definitions: usize) {
    count_round(|round| &mut round.read, definitions);
}

/// Count the compiler `sidecars` canonicalized into an API in this round:
/// those read anew, as a sidecar whose read the process kept is not (#1776).
pub(crate) fn canonicalized(sidecars: usize) {
    count_round(|round| &mut round.canonicalized, sidecars);
}

/// Count `definitions` classified in this round.
pub(crate) fn classified(definitions: usize) {
    count_round(|round| &mut round.classified, definitions);
}

/// Count the classified paths bindings were generated for in this round.
pub(crate) fn generated(outcomes: usize) {
    count_round(|round| &mut round.generated, outcomes);
}

/// Count the units of the facades' headers a plan wrote in this round.
pub(crate) fn headed(units: usize) {
    count_round(|round| &mut round.headers, units);
}

/// Count the paths whose sites a plan wrote in this round.
pub(crate) fn sited(paths: usize) {
    count_round(|round| &mut round.sites, paths);
}

/// Count one resolution harness bound in this round.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn harnessed() {
    count_round(|round| &mut round.harnessed, 1);
}

/// Count one build output copied into a resolution bundle in this round.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn copied() {
    count_round(|round| &mut round.copied, 1);
}

/// Count one resolution bundle sealed in this round.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn sealed() {
    count_round(|round| &mut round.sealed, 1);
}

/// Count `sources` of the program parsed in this round.
pub fn parsed(sources: usize) {
    count_round(|round| &mut round.parsed, sources);
}

/// Count `sources` of the program its check lowered in this round, rather
/// than taking what an earlier check of them found.
pub fn lowered(sources: usize) {
    count_round(|round| &mut round.lowered, sources);
}

/// What one replay of a stored Cargo view did ([`Round`]).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum View {
    /// It parsed the view's metadata and unit graph.
    Parsed,
    /// It took the parse this process kept, and read and hashed the
    /// recorded inputs again.
    Compared,
    /// It took the parse and the comparison this process kept.
    Kept,
}

/// Count one replay of a stored Cargo view in this round.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn view(view: View) {
    let stage: fn(&mut Round) -> &mut usize = match view {
        View::Parsed => |round| &mut round.views.parsed,
        View::Compared => |round| &mut round.views.compared,
        View::Kept => |round| &mut round.views.kept,
    };
    count_round(stage, 1);
}

/// How many lines this process has printed above the status line: a
/// command that did nothing printed none.
pub fn said() -> usize {
    SAID.load(Ordering::Relaxed)
}

/// Enter `stage` (1-based) with `step`, the work that begins it: stages
/// only move forward, and an earlier stage's work names its step in the
/// stage the launch is in.
pub(crate) fn stage(stage: usize, step: &'static str) {
    if LANE.get().is_some() {
        return;
    }
    let _ = send(Event::Stage {
        stage,
        step,
        at: Instant::now(),
        mark: mark_here(),
    });
}

/// The launch prepares the program again, from its first stage, with
/// `step`: a save landed as it started (D531.9). Its later stages come
/// again.
pub fn again(step: &'static str) {
    let _ = send(Event::Again {
        step,
        at: Instant::now(),
        mark: mark_here(),
    });
}

/// Record the planned unit count from a `--unit-graph` listing.
pub(crate) fn plan(unit_graph: &[u8]) {
    let units = count(unit_graph, b"\"pkg_id\"");
    if units > 0 {
        let _ = send(Event::Plan(units));
    }
}

/// Where a Cargo child keeps what its locks cover: its build directory
/// and its artifact directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Directories {
    build: PathBuf,
    artifacts: PathBuf,
}

impl Directories {
    pub(crate) const fn new(build: PathBuf, artifacts: PathBuf) -> Self {
        Self { build, artifacts }
    }

    /// What a wait for the lock on `what`, as Cargo names it, waits for:
    /// the directory's own name, or Cargo's name for anything else.
    fn place(&self, what: &str) -> String {
        let directory = match what {
            "build directory" => &self.build,
            "artifact directory" => &self.artifacts,
            "package cache" => return "Cargo's package cache".to_owned(),
            _ => return what.to_owned(),
        };
        directory.file_name().map_or_else(
            || directory.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
}

/// The places a launch's rows name in short ([`Places::said`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Places {
    /// The project's own store.
    store: Option<PathBuf>,
    /// The user's home directory.
    home: Option<PathBuf>,
}

impl Places {
    /// What `wait` waits for, as a row says it: a lock on the project's
    /// own store needs no path, and another under the home directory
    /// starts at `~`.
    fn said(&self, wait: &Wait) -> String {
        let Some(place) = &wait.place else {
            return wait.what.clone();
        };
        if self.store.as_ref() == Some(place) {
            return wait.what.clone();
        }
        let under = self
            .home
            .as_ref()
            .and_then(|home| place.strip_prefix(home).ok());
        match under {
            Some(rest) => format!("{} at ~/{}", wait.what, rest.display()),
            None => format!("{} at {}", wait.what, place.display()),
        }
    }
}

/// Reads one stream of a building Cargo child, line by line, and tells the
/// status line what each says. When the stderr watch goes, the child has
/// ended.
pub(crate) struct Watch {
    stream: Stream,
    /// The lane of the thread that started the child.
    lane: Option<&'static str>,
    /// The start of a line whose end has not come yet.
    partial: Vec<u8>,
}

/// Which of a Cargo child's streams a [`Watch`] reads.
enum Stream {
    /// Cargo's JSON messages.
    Stdout,
    /// Cargo's status lines and rustc's rendered diagnostics, from a child
    /// that keeps its locks in these directories.
    Stderr(Directories),
}

impl Watch {
    pub(crate) fn stdout() -> Self {
        Self {
            stream: Stream::Stdout,
            lane: LANE.get(),
            partial: Vec::new(),
        }
    }

    pub(crate) fn stderr(directories: Directories) -> Self {
        Self {
            stream: Stream::Stderr(directories),
            lane: LANE.get(),
            partial: Vec::new(),
        }
    }

    /// Hear the next `chunk` of the stream: each line it ends.
    pub(crate) fn feed(&mut self, chunk: &[u8]) {
        self.partial.extend_from_slice(chunk);
        let Some(end) = self.partial.iter().rposition(|byte| *byte == b'\n') else {
            return;
        };
        let lines = self.partial.drain(..=end).collect::<Vec<_>>();
        for line in lines.split(|byte| *byte == b'\n') {
            self.hear(line);
        }
    }

    fn hear(&self, line: &[u8]) {
        let said = match &self.stream {
            Stream::Stdout => stdout_said(line),
            Stream::Stderr(directories) => {
                let text = String::from_utf8_lossy(line);
                let said = stderr_said(&text, directories);
                // rawr keeps Cargo's stderr, so a log keeps its wait as a
                // line of its own; a launch's block says it on the row.
                if matches!(said, Some(Said::Waits { .. })) {
                    blocked(&cargos_own(&text));
                }
                said
            }
        };
        if let Some(said) = said {
            let _ = send(Event::Said {
                lane: self.lane,
                said,
                at: Instant::now(),
            });
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let rest = std::mem::take(&mut self.partial);
        if !rest.is_empty() {
            self.hear(&rest);
        }
        if matches!(self.stream, Stream::Stderr(_)) {
            let _ = send(Event::Said {
                lane: self.lane,
                said: Said::Ended,
                at: Instant::now(),
            });
        }
    }
}

/// What one of Cargo's JSON messages on stdout says of its progress.
fn stdout_said(line: &[u8]) -> Option<Said> {
    if contains(line, br#""reason":"build-script-executed""#) {
        return Some(Said::Finished(None));
    }
    if !contains(line, br#""reason":"compiler-artifact""#) {
        return None;
    }
    let message = serde_json::from_slice::<serde_json::Value>(line).ok();
    let package = message.as_ref().and_then(|message| {
        let kinds = message["target"]["kind"].as_array()?;
        // A build script's compile leaves its package compiling.
        if kinds.iter().any(|kind| kind == "custom-build") {
            return None;
        }
        package(message["package_id"].as_str()?)
    });
    Some(Said::Finished(package))
}

/// The package a Cargo package id names: `kind+url#name@version`, or
/// `kind+url#version` when the name is the url's last segment, or the older
/// `name version (source)`.
fn package(id: &str) -> Option<Package> {
    let (name, version) = match id.split_once('#') {
        Some((source, fragment)) => match fragment.split_once('@') {
            Some((name, version)) => (name, version),
            None => {
                let path = source.split('?').next()?.trim_end_matches('/');
                (path.rsplit('/').next()?, fragment)
            }
        },
        None => {
            let mut fields = id.split_whitespace();
            (fields.next()?, fields.next()?)
        }
    };
    Some(Package {
        name: name.to_owned(),
        version: version.to_owned(),
    })
}

/// What one line of a Cargo child's stderr says of its progress: a wait
/// for a lock, in `directories`, a package it starts, or that it moved.
fn stderr_said(line: &str, directories: &Directories) -> Option<Said> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if let Some(what) = line.strip_prefix(CARGO_WAIT) {
        let what = what.trim_start().strip_prefix("on ").unwrap_or(what).trim();
        return Some(Said::Waits {
            what: format!("another cargo to release {}", directories.place(what)),
            place: None,
        });
    }
    if let Some(rest) = line.strip_prefix("Compiling ") {
        let mut fields = rest.split_whitespace();
        if let (Some(name), Some(version)) = (fields.next(), fields.next()) {
            return Some(Said::Compiling(Package {
                name: name.to_owned(),
                version: version.trim_start_matches('v').to_owned(),
            }));
        }
    }
    Some(Said::Moved)
}

/// Say on the status line that the launch waits for `what`, a lock of
/// rawr's own another process holds, such as "rawr's runtime, used by
/// process 4242", to its [`waited`]. A lock on the directory `place`, such
/// as a store, names it apart, so the row can say it in short.
pub(crate) fn waiting(what: String, place: Option<&Path>) {
    let _ = send(Event::Said {
        lane: LANE.get(),
        said: Said::Waits {
            what,
            place: place.map(|place| canonical(place.to_path_buf())),
        },
        at: Instant::now(),
    });
}

/// Print `line`, that the launch waits for a lock another process holds,
/// where no row of a launch's block says it: in a log, or outside a
/// launch. It returns once the line is written, held or left to the row.
pub(crate) fn blocked(line: &str) {
    SAID.fetch_add(1, Ordering::Relaxed);
    let heard = ask(|done| Event::Blocked {
        line: line.to_owned(),
        done,
    });
    if heard.is_none() {
        write_here(line);
    }
}

/// The wait [`waiting`] said is over.
pub(crate) fn waited() {
    let _ = send(Event::Said {
        lane: LANE.get(),
        said: Said::Moved,
        at: Instant::now(),
    });
}

/// Cargo's `line` that it waits for a lock, marked as Cargo's own.
fn cargos_own(line: &str) -> String {
    format!("{} (Cargo's own lock)", line.trim_end())
}

/// What Cargo says when it finds a lock it needs held.
const CARGO_WAIT: &str = "Blocking waiting for file lock";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

impl State {
    const fn new() -> Self {
        Self {
            launch: None,
            project: String::new(),
            places: Places {
                store: None,
                home: None,
            },
            stage: 0,
            since: None,
            tasks: Vec::new(),
            main: None,
            units: None,
            tick: 0,
            drawn: 0,
            shown: false,
            announced: None,
            notes: Vec::new(),
            file: None,
            previous: None,
            current: [0; 4],
            compiled: false,
            phases: false,
            phase: None,
            step: None,
            extracted: 0,
            observed: None,
        }
    }

    /// What the line says the launch is doing: its own task's name, once
    /// it began.
    fn label(&self) -> Option<&'static str> {
        self.own().map(|task| task.name)
    }

    fn start(
        &mut self,
        now: Instant,
        step: &'static str,
        file: Option<PathBuf>,
        previous: Option<[usize; 4]>,
    ) {
        self.launch = Some(now);
        self.stage = 1;
        self.step = Some(step);
        self.file = file;
        self.previous = previous;
        self.switch(step, now);
    }

    /// The launch's own task, as it runs.
    fn own(&self) -> Option<&Task> {
        self.main.and_then(|index| self.tasks.get(index))
    }

    /// Close the current stage's record. A stage a launch enters again
    /// keeps the most it did in any one pass.
    fn close(&mut self) {
        let index = self.stage.clamp(1, STAGES.len()) - 1;
        let Some(task) = self.main.and_then(|index| self.tasks.get(index)) else {
            return;
        };
        let counts = &task.counts;
        self.current[index] = self.current[index].max(counts.finished.max(counts.compiling));
        self.compiled |= counts.compiling > 0;
    }

    /// Move the launch's own sequence to the task `step` names, `now`: the
    /// task it ran is closed, and one it ran before runs again.
    fn switch(&mut self, step: &'static str, now: Instant) {
        let name = step_name(step);
        if self
            .own()
            .is_some_and(|task| task.name == name && task.running.is_some())
        {
            return;
        }
        if let Some(task) = self.main.and_then(|index| self.tasks.get_mut(index)) {
            task.end(now);
        }
        self.since = Some(now);
        let again = self
            .tasks
            .iter()
            .position(|task| task.lane.is_none() && task.name == name);
        self.main = Some(match again {
            Some(index) => {
                self.tasks[index].resume(now);
                index
            }
            None => {
                self.tasks.push(Task::new(name, None, now));
                self.tasks.len() - 1
            }
        });
    }

    /// Enter `stage` with `step`, `now`: stages only move forward, so
    /// an earlier stage's work, as a round's next resolution after its
    /// check, names its step in the stage the launch is in.
    fn advance(&mut self, stage: usize, step: &'static str, now: Instant) {
        if self.launch.is_none() {
            return;
        }
        if stage >= self.stage && stage <= STAGES.len() {
            self.enter(stage, step, now);
        } else {
            self.name_step(step, now);
        }
    }

    /// Go back to the first stage with `step`, as a launch that prepares
    /// again does.
    fn again(&mut self, step: &'static str, now: Instant) {
        if self.launch.is_some() {
            self.enter(1, step, now);
        }
    }

    fn enter(&mut self, stage: usize, step: &'static str, now: Instant) {
        self.close();
        self.stage = stage;
        self.step = Some(step);
        self.switch(step, now);
    }

    /// Name `step` the launch's current step, `now`.
    fn name_step(&mut self, step: &'static str, now: Instant) {
        if self.launch.is_some() && self.step != Some(step) {
            self.close();
            self.step = Some(step);
            self.switch(step, now);
        }
    }

    /// Begin the task `name` that `lane` does alongside the launch, `at`.
    fn begin_alongside(&mut self, name: &'static str, lane: &'static str, at: Instant) {
        if self.launch.is_none() {
            return;
        }
        let again = self
            .tasks
            .iter()
            .position(|task| task.lane == Some(lane) && task.name == name);
        match again {
            Some(index) => self.tasks[index].resume(at),
            None => self.tasks.push(Task::new(name, Some(lane), at)),
        }
    }

    /// End what `lane` does alongside the launch, `at`.
    fn end_alongside(&mut self, lane: &'static str, at: Instant) {
        for task in &mut self.tasks {
            if task.lane == Some(lane) && task.running.is_some() {
                task.end(at);
            }
        }
    }

    /// Take what a Cargo child of `lane`'s said `at`: the launch's own
    /// task hears its own sequence's, and a task alongside its lane's.
    fn hear_in(&mut self, lane: Option<&'static str>, said: Said, at: Instant) {
        let task = match lane {
            None => self.main.and_then(|index| self.tasks.get_mut(index)),
            Some(lane) => self
                .tasks
                .iter_mut()
                .rev()
                .find(|task| task.lane == Some(lane) && task.running.is_some()),
        };
        if let Some(task) = task {
            task.hear(said, at);
        }
    }

    /// Take what a Cargo child of the launch's own sequence said `at`.
    #[cfg(test)]
    fn hear(&mut self, said: Said, at: Instant) {
        self.hear_in(None, said, at);
    }

    /// What the launch's own line says at `now`, its clock read as
    /// `clock` reads it: its task, the task's crates or wait, and the time
    /// since the launch began.
    fn status(&self, now: Instant, clock: Clock) -> Status {
        let mut parts = self
            .label()
            .map(|label| (label.to_owned(), Tone::Label))
            .into_iter()
            .collect::<Vec<_>>();
        let counts = self.own().map(|task| &task.counts);
        let since = match counts.and_then(|counts| counts.waiting.as_ref()) {
            Some(wait) => {
                parts.push((
                    format!("waiting for {}", self.places.said(wait)),
                    Tone::Label,
                ));
                Some(wait.since)
            }
            None => {
                if let Some(counts) = counts {
                    parts.extend(self.progress(counts, true));
                }
                self.launch
            }
        };
        let elapsed = since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        if let Some(time) = clock.read(elapsed) {
            parts.push((time, Tone::Quiet));
        }
        Status(parts)
    }

    /// What `counts` say of a building task: its crates, finished of the
    /// total when `own` is the launch's own task, and the crate that has
    /// compiled longest of those still compiling.
    fn progress(&self, counts: &Counts, own: bool) -> Vec<(String, Tone)> {
        let mut parts = Vec::new();
        if counts.finished > 0 || !counts.building.is_empty() {
            let crates = if own {
                self.crates(counts.finished)
            } else {
                format!("{} crates", counts.finished)
            };
            parts.push((crates, Tone::Count));
        }
        if let Some(package) = counts.building.first() {
            parts.push((package.name.clone(), Tone::Label));
        }
        parts
    }

    /// The `finished` units of the stage's total: the unit graph's count,
    /// else about the previous launch's.
    fn crates(&self, finished: usize) -> String {
        let index = self.stage.clamp(1, STAGES.len()) - 1;
        let planned = (self.step == Some(NIGHTLY_CHECK))
            .then_some(self.units)
            .flatten();
        let previous = self.previous.map(|crates| crates[index]);
        match (planned, previous) {
            // Cargo may report more finished units than the plan listed.
            (Some(total), _) if total > 0 => format!("{} of {total} crates", finished.min(total)),
            (_, Some(total)) if total >= finished && total > 0 => {
                format!("{finished} of about {total} crates")
            }
            _ => format!("{finished} crates"),
        }
    }

    /// The block a terminal shows at `now`: a header with the launch's
    /// time, then one row per task or group, in the order each began. A
    /// group that runs shows its sub-steps that run or took a moment under
    /// it; once done, it is one row with its total.
    fn block(&self, now: Instant) -> Block {
        let header = Status(vec![
            (format!("preparing {}", self.project), Tone::Label),
            (
                Elapsed(self.launch.map_or(Duration::ZERO, |launch| {
                    now.saturating_duration_since(launch)
                }))
                .to_string(),
                Tone::Quiet,
            ),
        ]);
        let mut rows = Vec::new();
        for top in self.tops() {
            match top {
                Top::Task(index) => rows.push(self.row(index, self.tasks[index].name, 0, now)),
                Top::Group { name, members } => {
                    let running = self.runs(&members);
                    let mut parts = vec![
                        (name.to_owned(), Tone::Label),
                        (column(self.took(&members, now)), Tone::Quiet),
                    ];
                    let crates = self.crates_of(&members);
                    if !running && crates > 0 {
                        parts.push((format!("{crates} crates"), Tone::Quiet));
                    }
                    rows.push(Row {
                        depth: 0,
                        mark: Mark::of(running),
                        parts: Status(parts),
                    });
                    if !running {
                        continue;
                    }
                    for index in members {
                        let task = &self.tasks[index];
                        let Some(sub) = task.member().and_then(|member| member.sub) else {
                            continue;
                        };
                        if task.running.is_some() || task.took(now) >= MOMENT {
                            rows.push(self.row(index, sub, 1, now));
                        }
                    }
                }
            }
        }
        // A group's sub-steps count toward the names' width whether shown
        // or not, so the times keep their column as a group collapses.
        let least = self
            .tasks
            .iter()
            .filter_map(|task| task.member()?.sub)
            .map(|sub| INDENT + sub.chars().count())
            .max()
            .unwrap_or(0);
        align(&mut rows, least);
        Block {
            header,
            rows,
            ended: None,
        }
    }

    /// The row of the task at `index`, named `name`, `depth` levels in:
    /// its time, then while it runs its crates or its wait, and once done
    /// the most crates it finished.
    fn row(&self, index: usize, name: &str, depth: usize, now: Instant) -> Row {
        let task = &self.tasks[index];
        let mut parts = vec![
            (name.to_owned(), Tone::Label),
            (column(task.took(now)), Tone::Quiet),
        ];
        if task.running.is_some() {
            match &task.counts.waiting {
                Some(wait) => parts.push((
                    format!(
                        "waiting {} for {}",
                        Elapsed(now.saturating_duration_since(wait.since)),
                        self.places.said(wait)
                    ),
                    Tone::Label,
                )),
                None => parts.extend(self.progress(&task.counts, self.main == Some(index))),
            }
        } else if task.crates > 0 {
            parts.push((format!("{} crates", task.crates), Tone::Quiet));
        }
        Row {
            depth,
            mark: Mark::of(task.running.is_some()),
            parts: Status(parts),
        }
    }

    /// The block's top level: each task, in the order each began, with
    /// the launch's own steps of one group gathered at its first.
    fn tops(&self) -> Vec<Top> {
        let mut tops = Vec::new();
        for (index, task) in self.tasks.iter().enumerate() {
            let Some(member) = task.member() else {
                tops.push(Top::Task(index));
                continue;
            };
            let gathered = tops.iter_mut().find_map(|top| match top {
                Top::Group { name, members } if *name == member.group => Some(members),
                _ => None,
            });
            match gathered {
                Some(members) => members.push(index),
                None => tops.push(Top::Group {
                    name: member.group,
                    members: vec![index],
                }),
            }
        }
        tops
    }

    /// Whether any of the tasks at `members` runs.
    fn runs(&self, members: &[usize]) -> bool {
        members
            .iter()
            .any(|index| self.tasks[*index].running.is_some())
    }

    /// The time the tasks at `members` took to `now`, together.
    fn took(&self, members: &[usize], now: Instant) -> Duration {
        members
            .iter()
            .map(|index| self.tasks[*index].took(now))
            .sum()
    }

    /// The crates the tasks at `members` finished, together.
    fn crates_of(&self, members: &[usize]) -> usize {
        members.iter().map(|index| self.tasks[*index].crates).sum()
    }

    /// Where the launch's time went, once its window is up: its own time,
    /// less what its own sequence waited for other processes' locks, then
    /// each task or group that took a moment, the launch's own first and
    /// the work done alongside it after.
    fn report(&self, now: Instant) -> Report {
        let waited = self
            .tasks
            .iter()
            .filter(|task| task.lane.is_none())
            .map(|task| task.waited(now))
            .sum::<Duration>();
        let total = self
            .launch
            .map_or(Duration::ZERO, |launch| {
                now.saturating_duration_since(launch)
            })
            .saturating_sub(waited);
        let mut entries = self
            .tops()
            .into_iter()
            .map(|top| match top {
                Top::Task(index) => {
                    let task = &self.tasks[index];
                    Entry {
                        name: task.name,
                        took: task.took(now),
                        crates: task.crates,
                        alongside: task.lane.is_some(),
                    }
                }
                Top::Group { name, members } => Entry {
                    name,
                    took: self.took(&members, now),
                    crates: self.crates_of(&members),
                    alongside: false,
                },
            })
            .filter(|entry| entry.took >= MOMENT)
            .collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.alongside);
        Report {
            total,
            waited,
            entries,
        }
    }
}

/// The least time a finished task takes to be named in a launch's report,
/// or under its running group.
const MOMENT: Duration = Duration::from_millis(500);

/// How far a sub-step's row is indented under its group's, per level.
const INDENT: usize = 2;

/// The columns a duration fills in a row, so rows' times right-align and
/// keep their place as they grow: `    9.5s` to `99m59.9s`.
const COLUMN: usize = 8;

/// A duration as every line says it: seconds and a tenth under a minute,
/// as `9.5s`, and minutes, then seconds in two digits and a tenth from a
/// minute on, as `12m04.3s`. Right-aligned in [`COLUMN`], its tenths
/// always sit in the same place.
struct Elapsed(Duration);

impl std::fmt::Display for Elapsed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tenths = (self.0.as_millis() + 50) / 100;
        let (minutes, seconds, tenth) = (tenths / 600, tenths % 600 / 10, tenths % 10);
        let text = if minutes == 0 {
            format!("{seconds}.{tenth}s")
        } else {
            format!("{minutes}m{seconds:02}.{tenth}s")
        };
        formatter.pad(&text)
    }
}

/// `took` as a row's time column says it, padded to [`COLUMN`].
fn column(took: Duration) -> String {
    format!("{:>COLUMN$}", Elapsed(took))
}

/// Pad each row's name so the times after it line up, its indent
/// counted, to at least `least` columns.
fn align(rows: &mut [Row], least: usize) {
    let width = rows
        .iter()
        .map(|row| row.depth * INDENT + row.name().chars().count())
        .fold(least, usize::max);
    for row in rows {
        let pad = width - row.depth * INDENT;
        if let Some((name, _)) = row.parts.0.first_mut() {
            *name = format!("{name:<pad$}");
        }
    }
}

/// One entry of the block's top level ([`State::tops`]).
enum Top {
    /// The task at this index.
    Task(usize),
    /// A group of the launch's own steps, and the tasks at `members`.
    Group {
        name: &'static str,
        members: Vec<usize>,
    },
}

/// The group a launch's own step nests under, and the step's name there:
/// `None` when the step is the group's own work, said by its row alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Member {
    group: &'static str,
    sub: Option<&'static str>,
}

/// The group of the program's check: its own step, and the steps the
/// check names `checking › …`.
const CHECKING: &str = "checking the program";
/// The group of the steps that resolve the dependencies.
const RESOLVING: &str = "resolving dependencies";
/// The group of the steps that read the dependencies' API.
const IMPORTING: &str = "importing dependencies";

/// The group the launch's own step `step` nests under, if any.
fn member(step: &'static str) -> Option<Member> {
    if step == CHECKING {
        return Some(Member {
            group: CHECKING,
            sub: None,
        });
    }
    if let Some(sub) = step.strip_prefix("checking › ") {
        return Some(Member {
            group: CHECKING,
            sub: Some(sub),
        });
    }
    let group = match step {
        "detecting the toolchain"
        | "reading Cargo configuration"
        | "opening the cache"
        | "reading the build environment"
        | "checking for changes"
        | "searching the cache"
        | "restoring the cached resolution"
        | "running cargo metadata"
        | "planning the build"
        | "cleaning stale packages"
        | "preparing the workspace"
        | "saving the resolution"
        | "reading the resolution" => RESOLVING,
        NIGHTLY_CHECK
        | "loading cached bindings"
        | "preparing the type-check"
        | "reading type-check output"
        | "extracting dependency APIs"
        | "expanding macros"
        | "reading dependency APIs"
        | "indexing crate items"
        | "classifying API items"
        | "reusing the classification"
        | "generating bindings" => IMPORTING,
        _ => return None,
    };
    Some(Member {
        group,
        sub: Some(step),
    })
}

/// What a terminal shows of a launch: its header and its rows, and how
/// the launch ended when it ended before its window was up.
struct Block {
    header: Status,
    rows: Vec<Row>,
    ended: Option<Ending>,
}

impl Block {
    /// The block as the launch's last frame, which `ending` stopped: each
    /// row that ran is marked stopped, and the deepest of them says how.
    fn end(mut self, ending: Ending) -> Self {
        let depths = self.rows.iter().map(|row| row.depth).collect::<Vec<_>>();
        for (index, row) in self.rows.iter_mut().enumerate() {
            if row.mark != Mark::Running {
                continue;
            }
            row.mark = Mark::Stopped;
            let nests = depths.get(index + 1).is_some_and(|next| *next > row.depth);
            if !nests {
                row.parts.0.push((ending.to_string(), Tone::Label));
            }
        }
        self.ended = Some(ending);
        self
    }
}

/// How a launch ended before its window was up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// The process was told to stop, as Ctrl+C tells it, or exits before
    /// the launch finished.
    Interrupted,
    /// The launch failed.
    Failed,
}

impl std::fmt::Display for Ending {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        })
    }
}

/// One row of a launch's block or report: `depth` levels under the top,
/// with its mark.
struct Row {
    depth: usize,
    mark: Mark,
    /// Its name first, then its time and what else it says.
    parts: Status,
}

impl Row {
    fn name(&self) -> &str {
        self.parts.0.first().map_or("", |(name, _)| name.as_str())
    }
}

/// What marks a row: the spinner while it runs, a check once done, and a
/// cross when the launch stopped while it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Running,
    Done,
    Stopped,
}

impl Mark {
    /// The mark of a row that runs or is done, as `running` says.
    const fn of(running: bool) -> Self {
        if running {
            Self::Running
        } else {
            Self::Done
        }
    }
}

/// Where a launch's time went ([`State::report`]).
struct Report {
    /// The launch's own time, its waits not counted.
    total: Duration,
    /// What the launch's own sequence waited for other processes' locks.
    waited: Duration,
    entries: Vec<Entry>,
}

/// One task or group a launch's report names.
struct Entry {
    name: &'static str,
    took: Duration,
    crates: usize,
    alongside: bool,
}

impl Report {
    /// The report as one line, for a log: its whole time, then each
    /// entry's, the work done alongside said after a `;`.
    fn line(&self) -> String {
        let said = |alongside: bool| {
            self.entries
                .iter()
                .filter(|entry| entry.alongside == alongside)
                .map(|entry| format!("{} {}", entry.name, Elapsed(entry.took)))
                .collect::<Vec<_>>()
        };
        let mut line = format!("rawr: ready in {}", Elapsed(self.total));
        if !self.waited.is_zero() {
            line.push_str(&format!(", waited {}", Elapsed(self.waited)));
        }
        let own = said(false);
        if !own.is_empty() {
            line.push_str(": ");
            line.push_str(&own.join(", "));
        }
        let alongside = said(true);
        if !alongside.is_empty() {
            line.push_str("; alongside, ");
            line.push_str(&alongside.join(", "));
        }
        line
    }

    /// The report's rows, as a finished block draws them: each entry's
    /// time and crates, the work done alongside marked so.
    fn rows(&self) -> Vec<Row> {
        let mut rows = self
            .entries
            .iter()
            .map(|entry| {
                let mut parts = vec![
                    (entry.name.to_owned(), Tone::Label),
                    (column(entry.took), Tone::Quiet),
                ];
                if entry.crates > 0 {
                    parts.push((format!("{} crates", entry.crates), Tone::Quiet));
                }
                Row {
                    depth: 0,
                    mark: Mark::Done,
                    parts: Status(parts),
                }
            })
            .collect::<Vec<_>>();
        align(&mut rows, 0);
        rows
    }
}

/// How a line reads its clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// To the tenth of a second ([`Elapsed`]), for the line a person
    /// watches or a log keeps.
    Seconds,
    /// In whole minutes and silent for the first, for an observer, which
    /// hears every change.
    Minutes,
}

impl Clock {
    fn read(self, elapsed: Duration) -> Option<String> {
        let secs = elapsed.as_secs();
        match self {
            Self::Seconds => Some(Elapsed(elapsed).to_string()),
            Self::Minutes if secs >= 60 => Some(format!("{}m", secs / 60)),
            Self::Minutes => None,
        }
    }
}

/// How one part of a launch's line is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Label,
    Count,
    Quiet,
}

/// What a launch's line says, part by part.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Status(Vec<(String, Tone)>);

impl Status {
    /// The parts joined by `separator`, unpainted.
    fn plain(&self, separator: &str) -> String {
        self.0
            .iter()
            .map(|(part, _)| part.as_str())
            .collect::<Vec<_>>()
            .join(separator)
    }
}

fn format(records: &[usize; 4]) -> String {
    records.iter().map(|crates| format!("{crates}\n")).collect()
}

/// The previous launch's finished units per stage: the first field of
/// each of four lines.
fn parse(text: &str) -> Option<[usize; 4]> {
    let mut records = [0; 4];
    let mut lines = text.lines();
    for record in &mut records {
        *record = lines.next()?.split_whitespace().next()?.parse().ok()?;
    }
    Some(records)
}

impl Printer {
    fn new(out: Box<dyn Write + Send>, terminal: bool) -> Self {
        Self {
            line: State::new(),
            held: Vec::new(),
            rounds: Vec::new(),
            marks: Vec::new(),
            next_draw: Instant::now(),
            out,
            terminal,
            styled: if terminal {
                Style::terminal
            } else {
                || Style::PLAIN
            },
        }
    }

    /// Hear each event in the order it was sent, for as long as a sender
    /// lives. During a launch the wait for the next event ends at
    /// `next_draw`, which draws the line again.
    fn run(mut self, events: &mpsc::Receiver<Event>) {
        PRINTING.set(true);
        loop {
            if self.line.launch.is_some() {
                let wait = self.next_draw.saturating_duration_since(Instant::now());
                match events.recv_timeout(wait) {
                    Ok(event) => self.hear(event),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                let Ok(event) = events.recv() else {
                    return;
                };
                self.hear(event);
            }
            if self.line.launch.is_some() && Instant::now() >= self.next_draw {
                self.next_draw = Instant::now() + TICK;
                self.draw();
                report(&mut self.line);
            }
        }
    }

    fn hear(&mut self, event: Event) {
        match event {
            Event::Begin {
                at,
                step,
                project,
                rawr,
                previous,
            } => {
                self.clear();
                let notes = std::mem::take(&mut self.line.notes);
                self.line = State::new();
                self.line.notes = notes;
                self.line.project = project;
                self.line.places = Places {
                    store: Some(canonical(rawr.join("store"))),
                    home: std::env::var_os("HOME")
                        .filter(|home| !home.is_empty())
                        .map(PathBuf::from),
                };
                let file = rawr.join(PROGRESS);
                self.line.start(at, step, Some(file), previous);
                self.next_draw = at + TICK;
            }
            Event::Finish { success, done } => {
                self.finish(success);
                let _ = done.send(());
            }
            Event::BeginPhases => self.line.phases = true,
            Event::Phase { phase, mark } => self.phase(phase, mark),
            Event::Stage {
                stage,
                step,
                at,
                mark,
            } => {
                if let Some(began) = mark {
                    self.mark(step, began);
                }
                self.line.advance(stage, step, at);
                // The build that feeds extraction is a check's extracting
                // phase; a launch's line names it by its step.
                if stage == 2 && self.line.launch.is_none() {
                    self.show_phase(EXTRACTING);
                }
            }
            Event::Again { step, at, mark } => {
                if let Some(began) = mark {
                    self.mark(step, began);
                }
                self.line.again(step, at);
            }
            Event::Plan(units) => self.line.units = Some(units),
            Event::Said { lane, said, at } => {
                if self.line.launch.is_some() {
                    self.line.hear_in(lane, said, at);
                } else if matches!(said, Said::Finished(_))
                    && lane.is_none()
                    && self.line.phase == Some(EXTRACTING)
                {
                    self.line.extracted += 1;
                    self.draw();
                }
            }
            Event::Alongside { name, lane, at } => self.line.begin_alongside(name, lane, at),
            Event::Done { lane, at } => self.line.end_alongside(lane, at),
            Event::Line { line, done } => {
                self.above(line);
                let _ = done.send(());
            }
            Event::Blocked { line, done } => {
                if !(self.terminal && self.line.launch.is_some()) {
                    self.above(line);
                }
                let _ = done.send(());
            }
            Event::Note { key, line, done } => {
                if !self.line.notes.contains(&key) {
                    self.line.notes.push(key);
                    SAID.fetch_add(1, Ordering::Relaxed);
                    self.above(styled_note(line, &self.style()));
                }
                let _ = done.send(());
            }
            Event::Restored(done) => {
                if self.line.launch.is_none() {
                    self.clear();
                }
                self.release();
                let _ = done.send(());
            }
            Event::Flush(done) => {
                self.clear();
                self.release();
                let _ = done.send(());
            }
            Event::Stop(done) => {
                self.leave(Ending::Interrupted, Instant::now());
                self.line.launch = None;
                self.clear();
                self.release();
                let _ = done.send(());
            }
            Event::BeginRound => self.rounds.push(Round::default()),
            Event::Count { stage, amount } => {
                if let Some(round) = self.rounds.last_mut() {
                    *stage(round) += amount;
                }
            }
            Event::Rounds(answer) => {
                let _ = answer.send(self.rounds.clone());
            }
            Event::Phases { round, answer } => {
                let _ = answer.send(self.phases(round));
            }
        }
    }

    fn finish(&mut self, success: bool) {
        let state = &mut self.line;
        let mut report = None;
        if state.launch.is_some() {
            state.close();
            if let Some(file) = state.file.as_ref().filter(|_| success && state.compiled) {
                if let Some(parent) = file.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(file, format(&state.current));
            }
            // A launch that was shown says where its time went.
            report = (success && state.shown).then(|| state.report(Instant::now()));
        }
        if !success {
            self.leave(Ending::Failed, Instant::now());
        }
        self.clear();
        self.line.launch = None;
        if let Some(report) = report {
            // A terminal shows the report as the block's last frame; a log
            // keeps it on one line.
            let text = if self.terminal {
                render_report(&report, &self.style()).join("\n")
            } else {
                report.line()
            };
            self.above(text);
        }
        self.line.phases = false;
        self.line.phase = None;
        self.line.step = None;
    }

    fn phase(&mut self, phase: &'static str, mark: Option<Instant>) {
        if let Some(at) = mark {
            self.mark(phase, at);
        }
        self.show_phase(phase);
    }

    /// Show `phase` on the line: a launch's step, or a check's phase.
    fn show_phase(&mut self, phase: &'static str) {
        if self.line.launch.is_some() {
            if self.line.step != Some(phase) {
                self.line.name_step(phase, Instant::now());
                self.draw();
            }
            return;
        }
        if !self.line.phases || self.line.phase == Some(phase) {
            return;
        }
        self.line.phase = Some(phase);
        if phase == EXTRACTING {
            self.line.extracted = 0;
        }
        self.draw();
    }

    /// Mark `phase` as begun `at` in the current round, unless it is the
    /// phase the round is in; outside a round, nothing is marked.
    fn mark(&mut self, phase: &'static str, at: Instant) {
        let Some(round) = self.rounds.len().checked_sub(1) else {
            return;
        };
        let current = self
            .marks
            .last()
            .filter(|(index, _, _)| *index == round)
            .map(|(_, current, _)| *current);
        if current != Some(phase) {
            self.marks.push((round, phase, at));
        }
    }

    fn phases(&self, index: usize) -> Phases {
        let marks = self
            .marks
            .iter()
            .filter(|(round, _, _)| *round == index)
            .collect::<Vec<_>>();
        // A round's last phase ends where a later round begins, else now.
        let end = self
            .marks
            .iter()
            .find(|(round, _, _)| *round > index)
            .map_or_else(Instant::now, |(_, _, began)| *began);
        Phases(
            marks
                .iter()
                .enumerate()
                .map(|(at, (_, phase, began))| {
                    let ended = marks.get(at + 1).map_or(end, |(_, _, next)| *next);
                    (*phase, ended.duration_since(*began))
                })
                .collect(),
        )
    }

    /// Print `line` above the status line, or hold it while a program has
    /// the terminal raw, so it never lands inside a full-screen program.
    fn above(&mut self, mut line: String) {
        if crate::process::terminal::raw() {
            self.held.push(line);
            return;
        }
        let shown = self.line.drawn > 0;
        self.clear();
        if !line.ends_with('\n') {
            line.push('\n');
        }
        self.write(&line);
        if shown {
            self.draw();
        }
    }

    /// Print the held lines; any still held when a program has the
    /// terminal raw again.
    fn release(&mut self) {
        for line in std::mem::take(&mut self.held) {
            self.above(line);
        }
    }

    fn draw(&mut self) {
        let (Some(_), Some(since)) = (self.line.launch, self.line.since) else {
            self.draw_phase();
            return;
        };
        if self.line.drawn == 0 && since.elapsed() < QUIET {
            return;
        }
        // A program that has the screen draws it alone.
        if crate::process::terminal::raw() {
            return;
        }
        self.line.shown = true;
        if self.terminal {
            let style = self.style();
            self.line.tick = self.line.tick.wrapping_add(1);
            let block = self.line.block(Instant::now());
            let lines = render_block(&block, self.line.tick, &style);
            let mut text = self.clearing();
            text.push_str(&lines.join("\n"));
            self.write(&text);
            self.line.drawn = lines.len();
        } else {
            let status = self.line.status(Instant::now(), Clock::Seconds);
            let waiting = self
                .line
                .own()
                .is_some_and(|task| task.counts.waiting.is_some());
            let announced = self.line.label().map(|label| (label, waiting));
            if self.line.announced != announced {
                let line = render(&status, 0, &Style::PLAIN);
                self.write(&format!("{line}\n"));
                self.line.announced = announced;
            }
        }
    }

    /// Leave a launch's block on the screen as its last frame at `at`,
    /// what it was doing marked as `ending` stopped it, with the cursor on
    /// the line below, and draw it no more. A block never drawn, or a
    /// screen a program has, is left alone.
    fn leave(&mut self, ending: Ending, at: Instant) {
        if !self.terminal
            || self.line.launch.is_none()
            || self.line.drawn == 0
            || crate::process::terminal::raw()
        {
            return;
        }
        let block = self.line.block(at).end(ending);
        let lines = render_block(&block, self.line.tick, &self.style());
        let mut text = self.clearing();
        text.push_str(&lines.join("\n"));
        text.push('\n');
        self.line.drawn = 0;
        self.write(&text);
    }

    /// The style of the terminal, or of a log.
    fn style(&self) -> Style {
        (self.styled)()
    }

    /// What clears the lines drawn and leaves the cursor where they began.
    fn clearing(&self) -> String {
        match self.line.drawn {
            0 => String::new(),
            1 => "\r\x1b[2K".to_owned(),
            lines => format!("\r\x1b[{}A\x1b[J", lines - 1),
        }
    }

    /// Draw a check's phase in place. A phase line is for a person at a
    /// terminal; a log or a test reading stderr sees none of it.
    fn draw_phase(&mut self) {
        let Some(phase) = self.line.phase.filter(|_| self.line.phases) else {
            return;
        };
        if !self.terminal || crate::process::terminal::raw() {
            return;
        }
        let count = (phase == EXTRACTING).then_some((self.line.extracted, self.line.units));
        let line = render_phase(step_name(phase), count, &Style::terminal());
        self.write(&format!("\r\x1b[2K{line}"));
        self.line.drawn = 1;
    }

    fn clear(&mut self) {
        // While a program has the screen, the line stays until it is restored.
        if self.line.drawn > 0 && !crate::process::terminal::raw() {
            let clearing = self.clearing();
            self.line.drawn = 0;
            self.write(&clearing);
        }
    }

    /// Write `text` from one buffer and flush it.
    fn write(&mut self, text: &str) {
        let _ = self
            .out
            .write_all(text.as_bytes())
            .and_then(|()| self.out.flush());
    }
}

/// How one status line is drawn: `width` is `None` for plain (non-terminal) lines.
struct Style {
    width: Option<usize>,
    unicode: bool,
    color: bool,
    truecolor: bool,
}

impl Style {
    /// A plain line, for a log.
    const PLAIN: Self = Self {
        width: None,
        unicode: false,
        color: false,
        truecolor: false,
    };

    /// The style of the terminal stderr is.
    fn terminal() -> Self {
        let width = rustix::termios::tcgetwinsize(std::io::stderr()).map_or(80, |size| size.ws_col);
        let utf8 = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
            .is_some_and(|value| value.to_ascii_lowercase().replace('-', "").contains("utf8"));
        Self {
            width: Some(usize::from(if width == 0 { 80 } else { width })),
            unicode: utf8,
            color: std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
            truecolor: palette::truecolor(),
        }
    }
}

/// The CLI's palette: the site's two reds (site/src/styles/tokens.css's
/// `--red` in its light and dark themes) and grays.
pub mod palette {
    /// One terminal color: 24-bit RGB with a 256-color fallback.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Color {
        pub rgb: (u8, u8, u8),
        pub ansi256: u8,
    }

    /// #E4002B: the one colored swatch (the spinner).
    pub const RED: Color = Color {
        rgb: (228, 0, 43),
        ansi256: 160,
    };
    /// #F87171: the `rawr` mark and counts.
    pub const LIGHT_RED: Color = Color {
        rgb: (248, 113, 113),
        ansi256: 203,
    };
    /// #C8C8C8: labels.
    pub const LIGHT_GRAY: Color = Color {
        rgb: (200, 200, 200),
        ansi256: 251,
    };
    /// #8A8A8A: secondary figures such as elapsed time.
    pub const MID_GRAY: Color = Color {
        rgb: (138, 138, 138),
        ansi256: 245,
    };
    /// #4A4A4A: separators and empty space.
    pub const DARK_GRAY: Color = Color {
        rgb: (74, 74, 74),
        ansi256: 239,
    };

    impl Color {
        /// Wrap `text` in this foreground color (`bold` optional), then reset.
        #[must_use]
        pub fn paint(self, text: &str, bold: bool, truecolor: bool) -> String {
            let weight = if bold { "1;" } else { "" };
            let (r, g, b) = self.rgb;
            if truecolor {
                format!("\x1b[{weight}38;2;{r};{g};{b}m{text}\x1b[0m")
            } else {
                format!("\x1b[{weight}38;5;{}m{text}\x1b[0m", self.ansi256)
            }
        }
    }

    /// Whether the terminal advertises 24-bit color.
    #[must_use]
    pub fn truecolor() -> bool {
        std::env::var("COLORTERM")
            .is_ok_and(|value| matches!(value.as_str(), "truecolor" | "24bit"))
    }
}

/// A launch's line: the `rawr` mark, a spinner at `tick`, and what the
/// line says, cut to the terminal's width. A line with no width is a plain
/// line for a log.
fn render(status: &Status, tick: usize, style: &Style) -> String {
    render_marked(status, &spinner(tick, style), style)
}

/// The spinner at `tick`, as `style` draws it.
fn spinner(tick: usize, style: &Style) -> String {
    const SPIN: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    if style.unicode {
        SPIN[tick % SPIN.len()]
    } else {
        ['|', '/', '-', '\\'][tick % 4]
    }
    .to_string()
}

/// The cross that marks what a launch that stopped was doing.
fn cross(style: &Style) -> String {
    if style.unicode { "✗" } else { "x" }.to_owned()
}

/// [`render`] with `spin` in the spinner's place.
fn render_marked(status: &Status, spin: &str, style: &Style) -> String {
    use palette::{DARK_GRAY, LIGHT_GRAY, LIGHT_RED, MID_GRAY, RED};
    let separator = if style.unicode { " · " } else { " - " };
    let Some(width) = style.width else {
        return format!("rawr > {}", status.plain(separator));
    };
    let line = format!("rawr {spin} {}", status.plain(separator));
    if line.chars().count() >= width {
        return line.chars().take(width.saturating_sub(1)).collect();
    }
    if !style.color {
        return line;
    }
    let tc = style.truecolor;
    let parts = status
        .0
        .iter()
        .map(|(part, tone)| {
            let color = match tone {
                Tone::Label => LIGHT_GRAY,
                Tone::Count => LIGHT_RED,
                Tone::Quiet => MID_GRAY,
            };
            color.paint(part, false, tc)
        })
        .collect::<Vec<_>>();
    format!(
        "{} {} {}",
        LIGHT_RED.paint("rawr", true, tc),
        RED.paint(spin, false, tc),
        parts.join(&DARK_GRAY.paint(separator, false, tc)),
    )
}

/// A launch's block on a terminal: its header as a launch's line draws it,
/// then its rows.
fn render_block(block: &Block, tick: usize, style: &Style) -> Vec<String> {
    let mark = match block.ended {
        Some(_) => cross(style),
        None => spinner(tick, style),
    };
    let mut lines = vec![render_marked(&block.header, &mark, style)];
    lines.extend(render_rows(&block.rows, tick, style));
    lines
}

/// A launch's report on a terminal: `rawr ready in` its whole time, then
/// its rows as a finished block draws them.
fn render_report(report: &Report, style: &Style) -> Vec<String> {
    use palette::{DARK_GRAY, LIGHT_GRAY, LIGHT_RED, MID_GRAY};
    let total = Elapsed(report.total).to_string();
    let separator = if style.unicode { " · " } else { " - " };
    let waited = (!report.waited.is_zero()).then(|| format!("waited {}", Elapsed(report.waited)));
    let mut header = format!("rawr ready in {total}");
    if let Some(waited) = &waited {
        header.push_str(separator);
        header.push_str(waited);
    }
    let width = style.width.unwrap_or(usize::MAX);
    let header = if header.chars().count() >= width {
        header.chars().take(width.saturating_sub(1)).collect()
    } else if style.color {
        let tc = style.truecolor;
        let mut painted = format!(
            "{} {} {}",
            LIGHT_RED.paint("rawr", true, tc),
            LIGHT_GRAY.paint("ready in", false, tc),
            MID_GRAY.paint(&total, false, tc),
        );
        if let Some(waited) = &waited {
            painted.push_str(&DARK_GRAY.paint(separator, false, tc));
            painted.push_str(&MID_GRAY.paint(waited, false, tc));
        }
        painted
    } else {
        header
    };
    let mut lines = vec![header];
    lines.extend(render_rows(&report.rows(), 0, style));
    lines
}

/// Each of `rows` on a line of its own, indented by its depth, marked by
/// the spinner at `tick` while it runs, by a check once done and by a
/// cross once stopped, cut to the terminal's width.
fn render_rows(rows: &[Row], tick: usize, style: &Style) -> Vec<String> {
    use palette::{DARK_GRAY, LIGHT_GRAY, LIGHT_RED, MID_GRAY, RED};
    let separator = if style.unicode { " · " } else { " - " };
    let width = style.width.unwrap_or(usize::MAX);
    let tc = style.truecolor;
    let mut lines = Vec::with_capacity(rows.len());
    for row in rows {
        let running = row.mark == Mark::Running;
        let mark = match (row.mark, style.unicode) {
            (Mark::Running, _) => spinner(tick, style),
            (Mark::Done, true) => "✓".to_owned(),
            (Mark::Done, false) => "+".to_owned(),
            (Mark::Stopped, _) => cross(style),
        };
        let indent = " ".repeat(INDENT + row.depth * INDENT);
        let line = format!("{indent}{mark} {}", row.parts.plain(separator));
        if line.chars().count() >= width {
            lines.push(line.chars().take(width.saturating_sub(1)).collect());
            continue;
        }
        if !style.color {
            lines.push(line);
            continue;
        }
        let parts = row
            .parts
            .0
            .iter()
            .map(|(part, tone)| {
                let color = match (tone, running) {
                    (Tone::Label, true) => LIGHT_GRAY,
                    (Tone::Count, true) => LIGHT_RED,
                    _ => MID_GRAY,
                };
                color.paint(part, false, tc)
            })
            .collect::<Vec<_>>();
        let mark = if row.mark == Mark::Done {
            MID_GRAY.paint(&mark, false, tc)
        } else {
            RED.paint(&mark, false, tc)
        };
        lines.push(format!(
            "{indent}{mark} {}",
            parts.join(&DARK_GRAY.paint(separator, false, tc))
        ));
    }
    lines
}

/// A note in the launch line's colors: the `rawr` mark as the line draws it,
/// then the text as a label. A note that doesn't start with `rawr: `, or a
/// terminal without color, keeps its plain text.
fn styled_note(line: String, style: &Style) -> String {
    use palette::{LIGHT_GRAY, LIGHT_RED};
    let Some(text) = line.strip_prefix("rawr: ") else {
        return line;
    };
    if !style.color || style.width.is_none() {
        return line;
    }
    let tc = style.truecolor;
    format!(
        "{} {}",
        LIGHT_RED.paint("rawr", true, tc),
        LIGHT_GRAY.paint(text, false, tc)
    )
}

/// One check phase's line: its name, and `count`'s finished units of the
/// planned total when the phase counts them.
fn render_phase(phase: &str, count: Option<(usize, Option<usize>)>, style: &Style) -> String {
    use palette::{LIGHT_GRAY, LIGHT_RED, RED};
    let count = match count {
        // Cargo may report more finished units than the plan listed.
        Some((done, Some(total))) => format!("{} of {total}", done.min(total)),
        Some((done, None)) => done.to_string(),
        None => String::new(),
    };
    let line = if count.is_empty() {
        format!("rawr > {phase}")
    } else {
        format!("rawr > {phase}  {count}")
    };
    let width = style.width.unwrap_or(usize::MAX);
    if line.chars().count() >= width {
        return line.chars().take(width.saturating_sub(1)).collect();
    }
    if !style.color {
        return line;
    }
    let tc = style.truecolor;
    let mut painted = format!(
        "{} {} {}",
        LIGHT_RED.paint("rawr", true, tc),
        RED.paint(">", false, tc),
        LIGHT_GRAY.paint(phase, false, tc),
    );
    if !count.is_empty() {
        painted.push_str("  ");
        painted.push_str(&LIGHT_RED.paint(&count, false, tc));
    }
    painted
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A printer's output as a test reads it: each write, sent on.
    struct Kept(mpsc::Sender<Vec<u8>>);

    impl Write for Kept {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let _ = self.0.send(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn kept() -> (Printer, mpsc::Receiver<Vec<u8>>) {
        let (written, kept) = mpsc::channel();
        (Printer::new(Box::new(Kept(written)), false), kept)
    }

    fn text(kept: &mpsc::Receiver<Vec<u8>>) -> String {
        String::from_utf8(kept.try_iter().flatten().collect()).unwrap()
    }

    #[test]
    fn a_flush_answers_after_every_line_sent_before_it_is_written() {
        let (printer, kept) = kept();
        let (sender, events) = mpsc::channel();
        let printing = std::thread::spawn(move || printer.run(&events));
        let (unheard, _) = mpsc::channel();
        for (key, line) in [
            ("one", "rawr: one\n"),
            ("two", "rawr: two"),
            ("one", "rawr: again"),
        ] {
            let event = Event::Note {
                key: key.into(),
                line: line.into(),
                done: unheard.clone(),
            };
            assert!(sender.send(event).is_ok(), "the printer runs");
        }
        let line = Event::Line {
            line: "rawr: three".into(),
            done: unheard,
        };
        assert!(sender.send(line).is_ok(), "the printer runs");
        let (done, flushed) = mpsc::channel();
        assert!(sender.send(Event::Flush(done)).is_ok(), "the printer runs");
        assert_eq!(flushed.recv(), Ok(()));
        assert_eq!(text(&kept), "rawr: one\nrawr: two\nrawr: three\n");
        drop(sender);
        assert!(
            printing.join().is_ok(),
            "the printer ends with its last sender"
        );
    }

    #[test]
    fn a_flush_prints_the_lines_held_while_a_program_had_the_terminal() {
        let (mut printer, kept) = kept();
        printer.held.push("rawr: the program ended".into());
        let (done, flushed) = mpsc::channel();
        printer.hear(Event::Flush(done));
        assert_eq!(flushed.try_recv(), Ok(()));
        assert!(printer.held.is_empty());
        assert_eq!(text(&kept), "rawr: the program ended\n");
    }

    #[test]
    fn the_printer_counts_toward_the_last_round_and_marks_its_phases() {
        let (mut printer, _kept) = kept();
        let now = Instant::now();
        printer.hear(Event::Count {
            stage: |round| &mut round.parsed,
            amount: 9,
        });
        printer.hear(Event::BeginRound);
        printer.hear(Event::Count {
            stage: |round| &mut round.parsed,
            amount: 2,
        });
        for phase in ["resolving", "resolving", "reading API"] {
            printer.hear(Event::Phase {
                phase,
                mark: Some(now),
            });
        }
        printer.hear(Event::Phase {
            phase: "classifying",
            mark: None,
        });
        let (answer, rounds) = mpsc::channel();
        printer.hear(Event::Rounds(answer));
        let expected = Round {
            parsed: 2,
            ..Round::default()
        };
        assert_eq!(rounds.try_recv(), Ok(vec![expected]));
        let phases = printer.phases(0).0;
        let names = phases.iter().map(|(phase, _)| *phase).collect::<Vec<_>>();
        assert_eq!(names, ["resolving", "reading API"]);
    }

    #[test]
    fn the_printer_thread_never_waits_for_itself() {
        PRINTING.set(true);
        let heard = ask(Event::Rounds);
        PRINTING.set(false);
        assert!(
            heard.is_none(),
            "an event the printer sends itself is never queued"
        );
    }

    #[test]
    fn a_check_phase_line_names_the_phase_and_its_finished_units() {
        assert_eq!(render_phase("resolving", None, &WIDE), "rawr > resolving");
        assert_eq!(
            render_phase(step_name(EXTRACTING), Some((12, Some(340))), &WIDE),
            "rawr > type-checking dependencies  12 of 340"
        );
        assert_eq!(
            render_phase(step_name(EXTRACTING), Some((400, Some(340))), &WIDE),
            "rawr > type-checking dependencies  340 of 340"
        );
        assert_eq!(
            render_phase(step_name(EXTRACTING), Some((7, None)), &WIDE),
            "rawr > type-checking dependencies  7"
        );
        let narrow = Style {
            width: Some(12),
            ..WIDE
        };
        assert_eq!(render_phase("classifying", None, &narrow), "rawr > clas");
    }

    const WIDE: Style = Style {
        width: Some(120),
        unicode: true,
        color: false,
        truecolor: false,
    };

    // Cargo's own lines, as `cargo build --message-format=json-render-diagnostics`
    // wrote them, with their paths shortened.
    const BUILD_SCRIPT: &[u8] = br#"{"reason":"compiler-artifact","package_id":"path+file:///w/dep-one#0.2.0","manifest_path":"/w/dep-one/Cargo.toml","target":{"kind":["custom-build"],"crate_types":["bin"],"name":"build-script-build","src_path":"/w/dep-one/build.rs","edition":"2021","doc":false,"doctest":false,"test":false},"profile":{"opt_level":"0","debuginfo":0,"debug_assertions":true,"overflow_checks":true,"test":false},"features":[],"filenames":["/t/debug/build/dep-one-2bd1384c031aee2f/build-script-build"],"executable":null,"fresh":false}"#;
    const BUILD_SCRIPT_RAN: &[u8] = br#"{"reason":"build-script-executed","package_id":"path+file:///w/dep-one#0.2.0","linked_libs":[],"linked_paths":[],"cfgs":[],"env":[],"out_dir":"/t/debug/build/dep-one-1283f485e2d1bc32/out"}"#;
    const DEP_ONE: &[u8] = br#"{"reason":"compiler-artifact","package_id":"path+file:///w/dep-one#0.2.0","manifest_path":"/w/dep-one/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"dep_one","src_path":"/w/dep-one/src/lib.rs","edition":"2021","doc":true,"doctest":true,"test":true},"profile":{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":false},"features":[],"filenames":["/t/debug/deps/libdep_one-7cdabcd64dd5618a.rlib","/t/debug/deps/libdep_one-7cdabcd64dd5618a.rmeta"],"executable":null,"fresh":false}"#;
    const SERDE: &[u8] = br#"{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#serde@1.0.219","manifest_path":"/c/serde-1.0.219/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"serde","src_path":"/c/serde-1.0.219/src/lib.rs","edition":"2018","doc":true,"doctest":true,"test":true},"profile":{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":false},"features":["default","std"],"filenames":["/t/debug/deps/libserde-0c1f.rlib"],"executable":null,"fresh":true}"#;
    const FINISHED_BUILD: &[u8] = br#"{"reason":"build-finished","success":true}"#;
    const COMPILING_DEP_ONE: &str = "   Compiling dep-one v0.2.0 (/w/dep-one)";
    const COMPILING_SERDE: &str = "   Compiling serde v1.0.219";
    const COMPILING_WGPU: &str = "   Compiling iced_wgpu v0.13.5";
    const BLOCKING: &str = "    Blocking waiting for file lock on build directory";
    const FINISHED: &str =
        "    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.45s";

    fn directories() -> Directories {
        Directories::new(
            PathBuf::from("/Users/a/target-textfix"),
            PathBuf::from("/p/target/rawr/runner/target"),
        )
    }

    fn package(name: &str, version: &str) -> Package {
        Package {
            name: name.into(),
            version: version.into(),
        }
    }

    const LOADING: &str = "loading the program";
    const RESOLVING: &str = "running cargo metadata";
    const RESOLVING_GROUP: &str = super::RESOLVING;
    const BUILDING: &str = "building the program";
    const STARTING: &str = "starting the program";

    fn launch(previous: Option<[usize; 4]>) -> (State, Instant) {
        let now = Instant::now();
        let mut state = State::new();
        state.start(now, LOADING, None, previous);
        (state, now)
    }

    /// A state that hears Cargo's `stderr` and `stdout` lines at `at`.
    fn hear(state: &mut State, stderr: &[&str], stdout: &[&[u8]], at: Instant) {
        for line in stderr {
            if let Some(said) = stderr_said(line, &directories()) {
                state.hear(said, at);
            }
        }
        for line in stdout {
            if let Some(said) = stdout_said(line) {
                state.hear(said, at);
            }
        }
    }

    #[test]
    fn cargo_lines_say_what_moves_the_line() {
        assert_eq!(stdout_said(BUILD_SCRIPT), Some(Said::Finished(None)));
        assert_eq!(stdout_said(BUILD_SCRIPT_RAN), Some(Said::Finished(None)));
        assert_eq!(
            stdout_said(DEP_ONE),
            Some(Said::Finished(Some(package("dep-one", "0.2.0"))))
        );
        assert_eq!(
            stdout_said(SERDE),
            Some(Said::Finished(Some(package("serde", "1.0.219"))))
        );
        assert_eq!(stdout_said(FINISHED_BUILD), None);
        assert_eq!(
            super::package("serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)"),
            Some(package("serde", "1.0.219"))
        );
        let directories = directories();
        assert_eq!(
            stderr_said(COMPILING_DEP_ONE, &directories),
            Some(Said::Compiling(package("dep-one", "0.2.0")))
        );
        assert_eq!(
            stderr_said(BLOCKING, &directories),
            Some(Said::Waits {
                what: "another cargo to release target-textfix".into(),
                place: None,
            })
        );
        assert_eq!(
            stderr_said(
                "    Blocking waiting for file lock on package cache",
                &directories
            ),
            Some(Said::Waits {
                what: "another cargo to release Cargo's package cache".into(),
                place: None,
            })
        );
        assert_eq!(stderr_said(FINISHED, &directories), Some(Said::Moved));
        assert_eq!(stderr_said("", &directories), None);
        assert_eq!(
            cargos_own(BLOCKING),
            "    Blocking waiting for file lock on build directory (Cargo's own lock)"
        );
    }

    #[test]
    fn a_moving_build_says_its_count_the_crate_compiling_longest_and_the_clock() {
        let (mut state, now) = launch(Some([0, 0, 340, 0]));
        state.advance(3, BUILDING, now);
        let at = now + Duration::from_secs(190);
        hear(
            &mut state,
            &[COMPILING_SERDE, COMPILING_WGPU, COMPILING_DEP_ONE],
            &[SERDE, BUILD_SCRIPT, BUILD_SCRIPT_RAN],
            at,
        );
        let line = |state: &State| {
            render(
                &state.status(now + Duration::from_secs(192), Clock::Seconds),
                2,
                &WIDE,
            )
        };
        // serde is done and dep-one's build script ran, so iced_wgpu has
        // compiled longest of the rest.
        assert_eq!(
            line(&state),
            "rawr ⠹ building the program · 3 of about 340 crates · iced_wgpu · 3m12.0s"
        );
        hear(&mut state, &[], &[DEP_ONE], at);
        assert_eq!(
            line(&state),
            "rawr ⠹ building the program · 4 of about 340 crates · iced_wgpu · 3m12.0s"
        );

        // The unit graph's count is the total, said as it is.
        let (mut state, now) = launch(None);
        state.advance(2, NIGHTLY_CHECK, now);
        state.units = Some(340);
        state.tasks[state.main.unwrap()].counts.finished = 211;
        hear(&mut state, &[COMPILING_WGPU], &[SERDE], now);
        assert_eq!(
            state
                .status(now + Duration::from_secs(9), Clock::Seconds)
                .plain(" · "),
            "type-checking dependencies · 212 of 340 crates · iced_wgpu · 9.0s"
        );
        let plain = render(&state.status(now, Clock::Seconds), 0, &Style::PLAIN);
        assert_eq!(
            plain,
            "rawr > type-checking dependencies - 212 of 340 crates - iced_wgpu - 0.0s"
        );
    }

    #[test]
    fn a_stalled_build_moves_only_its_clock() {
        let (mut state, now) = launch(Some([0, 0, 340, 0]));
        state.advance(3, BUILDING, now);
        hear(
            &mut state,
            &[COMPILING_SERDE, COMPILING_WGPU],
            &[SERDE],
            now + Duration::from_secs(60),
        );
        let at = |minutes: u64, clock| {
            state
                .status(now + Duration::from_secs(minutes * 60 + 30), clock)
                .plain(" · ")
        };
        assert_eq!(
            at(2, Clock::Seconds),
            "building the program · 1 of about 340 crates · iced_wgpu · 2m30.0s"
        );
        assert_eq!(
            at(22, Clock::Seconds),
            "building the program · 1 of about 340 crates · iced_wgpu · 22m30.0s"
        );
        // An observer hears the same text, once a minute while it stalls.
        assert_eq!(
            at(22, Clock::Minutes),
            "building the program · 1 of about 340 crates · iced_wgpu · 22m"
        );
        assert_eq!(
            state
                .status(now + Duration::from_secs(22 * 60 + 59), Clock::Minutes)
                .plain(" · "),
            at(22, Clock::Minutes)
        );
        assert_eq!(
            state
                .status(now + Duration::from_secs(20), Clock::Minutes)
                .plain(" · "),
            "building the program · 1 of about 340 crates · iced_wgpu"
        );
    }

    #[test]
    fn a_build_blocked_on_a_lock_says_it_waits_on_which_directory_and_since_when() {
        let (mut state, now) = launch(Some([0, 0, 340, 0]));
        state.advance(3, BUILDING, now);
        let blocked = now + Duration::from_secs(30);
        hear(&mut state, &[BLOCKING], &[], blocked);
        // Cargo says it again for the same lock: the wait began when first
        // heard.
        hear(
            &mut state,
            &[BLOCKING],
            &[],
            blocked + Duration::from_secs(5),
        );
        let later = blocked + Duration::from_secs(240);
        assert_eq!(
            render(&state.status(later, Clock::Seconds), 0, &WIDE),
            "rawr ⠋ building the program · waiting for another cargo to release target-textfix · 4m00.0s"
        );
        assert_eq!(
            state.status(later, Clock::Minutes).plain(" · "),
            "building the program · waiting for another cargo to release target-textfix · 4m"
        );
        // Once Cargo has the lock, it compiles, and the line says so.
        hear(&mut state, &[COMPILING_WGPU], &[], later);
        assert_eq!(
            state.status(later, Clock::Seconds).plain(" · "),
            "building the program · 0 of about 340 crates · iced_wgpu · 4m30.0s"
        );
        // A wait that ends with the child, every unit fresh, is over too.
        hear(&mut state, &[BLOCKING], &[], later);
        state.hear(Said::Ended, later);
        assert_eq!(
            state.status(later, Clock::Seconds).plain(" · "),
            "building the program · 4m30.0s"
        );
    }

    #[test]
    fn a_launch_line_is_painted_and_cut_to_the_terminal() {
        let status = Status(vec![
            ("building runner".into(), Tone::Label),
            ("3 crates".into(), Tone::Count),
            ("9s".into(), Tone::Quiet),
        ]);
        let colored = Style {
            width: Some(120),
            unicode: true,
            color: true,
            truecolor: true,
        };
        assert_eq!(
            render(&status, 3, &colored),
            "\x1b[1;38;2;248;113;113mrawr\x1b[0m \x1b[38;2;228;0;43m⠸\x1b[0m \
             \x1b[38;2;200;200;200mbuilding runner\x1b[0m\x1b[38;2;74;74;74m · \x1b[0m\
             \x1b[38;2;248;113;113m3 crates\x1b[0m\x1b[38;2;74;74;74m · \x1b[0m\
             \x1b[38;2;138;138;138m9s\x1b[0m"
        );
        let ascii = Style {
            width: Some(120),
            unicode: false,
            color: false,
            truecolor: false,
        };
        assert_eq!(
            render(&status, 1, &ascii),
            "rawr / building runner - 3 crates - 9s"
        );
        // A line wider than the terminal is cut, unpainted, short of its
        // last column.
        let narrow = Style {
            width: Some(20),
            ..colored
        };
        assert_eq!(render(&status, 0, &narrow), "rawr ⠋ building run");
    }

    #[test]
    fn a_duration_keeps_its_shape_and_width_as_it_grows() {
        let said = |millis| Elapsed(Duration::from_millis(millis)).to_string();
        assert_eq!(said(100), "0.1s");
        assert_eq!(said(9_500), "9.5s");
        assert_eq!(said(198_000), "3m18.0s");
        assert_eq!(said(724_300), "12m04.3s");
        // A tenth rounds, and a minute's last tenth rounds into the next.
        assert_eq!(said(59_960), "1m00.0s");
        assert_eq!(said(0), "0.0s");
        let columns =
            [100, 9_500, 198_000, 724_300].map(|millis| column(Duration::from_millis(millis)));
        assert_eq!(columns, ["    0.1s", "    9.5s", " 3m18.0s", "12m04.3s"]);
    }

    #[test]
    fn each_task_has_a_row_with_its_own_time_and_crates_and_a_done_group_has_one() {
        const RUNTIME: &str = "compiling the runtime";
        let (mut state, now) = launch(None);
        state.project = "try".into();
        let at = |secs| now + Duration::from_secs(secs);
        state.begin_alongside(RUNTIME, RUNTIME, at(1));
        state.advance(2, NIGHTLY_CHECK, at(3));
        hear(&mut state, &[COMPILING_SERDE], &[SERDE], at(10));
        state.hear_in(
            Some(RUNTIME),
            Said::Compiling(package("wgpu", "1.0.0")),
            at(5),
        );
        // The check's step counts nothing the dependencies' build counted.
        state.name_step("checking", at(60));
        // A round's next resolution, an earlier stage's work, is a step
        // of its own, and its dependencies' build goes on with its own.
        state.advance(1, RESOLVING, at(61));
        state.advance(2, NIGHTLY_CHECK, at(62));
        state.name_step("checking", at(63));
        let block = state.block(at(72));
        let lines = block
            .rows
            .iter()
            .map(|row| (row.depth, row.mark == Mark::Running, row.parts.plain(" · ")))
            .collect::<Vec<_>>();
        // The width counts the groups' sub-steps, shown or not.
        let name = |name: &str| format!("{name:<28}");
        assert_eq!(block.header.plain(" · "), "preparing try · 1m12.0s");
        assert_eq!(
            lines,
            [
                (0, false, format!("{} ·     3.0s", name(LOADING))),
                (
                    0,
                    true,
                    format!("{} ·  1m11.0s · 0 crates · wgpu", name(RUNTIME))
                ),
                (
                    0,
                    false,
                    format!("{} ·    58.0s · 1 crates", name(IMPORTING))
                ),
                (0, true, format!("{} ·    10.0s", name(CHECKING))),
                (0, false, format!("{} ·     1.0s", name(RESOLVING_GROUP))),
            ]
        );
        assert_eq!(
            state.status(at(72), Clock::Seconds).plain(" · "),
            "checking the program · 1m12.0s"
        );
        state.end_alongside(RUNTIME, at(80));
        // A launch that prepares again goes on with the steps it ran.
        state.again(LOADING, at(85));
        state.advance(4, STARTING, at(86));
        assert_eq!(
            state.report(at(90)).line(),
            "rawr: ready in 1m30.0s: loading the program 4.0s, \
             importing dependencies 58.0s, checking the program 23.0s, \
             resolving dependencies 1.0s, starting the program 4.0s; \
             alongside, compiling the runtime 1m19.0s"
        );
    }

    #[test]
    fn a_running_group_shows_its_sub_steps_and_the_report_is_the_finished_tree() {
        const RUNTIME: &str = "compiling the runtime";
        let (mut state, now) = launch(None);
        state.project = "rawr-try".into();
        let at = |millis| now + Duration::from_millis(millis);
        state.begin_alongside(RUNTIME, RUNTIME, at(0));
        for (millis, step) in [
            (100, "collecting imports"),
            (300, "planning imports"),
            (400, "reading Cargo configuration"),
            (500, "opening the cache"),
            (600, "searching the cache"),
        ] {
            state.name_step(step, at(millis));
        }
        for package in [package("syn", "2.0.0"), package("wgpu", "1.0.0")] {
            state.hear_in(Some(RUNTIME), Said::Compiling(package), at(700));
        }
        for _ in 0..3 {
            state.hear_in(Some(RUNTIME), Said::Finished(None), at(800));
        }
        let frame = |state: &State, millis| render_block(&state.block(at(millis)), 9, &WIDE);
        // The group runs: its sub-step that runs is under it, and those
        // that took no moment are not.
        assert_eq!(
            frame(&state, 2_000),
            [
                "rawr ⠏ preparing rawr-try · 2.0s",
                "  ✓ loading the program           ·     0.1s",
                "  ⠏ compiling the runtime         ·     2.0s · 3 crates · syn",
                "  ✓ collecting imports            ·     0.2s",
                "  ✓ planning imports              ·     0.1s",
                "  ⠏ resolving dependencies        ·     1.6s",
                "    ⠏ searching the cache         ·     1.4s",
            ]
        );
        state.name_step("loading cached bindings", at(2_600));
        // Done, the group is one row with its total; the next one runs.
        assert_eq!(
            frame(&state, 5_000),
            [
                "rawr ⠏ preparing rawr-try · 5.0s",
                "  ✓ loading the program           ·     0.1s",
                "  ⠏ compiling the runtime         ·     5.0s · 3 crates · syn",
                "  ✓ collecting imports            ·     0.2s",
                "  ✓ planning imports              ·     0.1s",
                "  ✓ resolving dependencies        ·     2.2s",
                "  ⠏ importing dependencies        ·     2.4s",
                "    ⠏ loading cached bindings     ·     2.4s",
            ]
        );
        state.end_alongside(RUNTIME, at(10_000));
        state.advance(3, "generating the runner", at(12_000));
        state.advance(3, BUILDING, at(15_000));
        hear(&mut state, &[], &[SERDE, DEP_ONE], at(16_000));
        state.advance(4, STARTING, at(20_000));
        let report = state.report(at(21_000));
        assert_eq!(
            render_report(&report, &WIDE),
            [
                "rawr ready in 21.0s",
                "  ✓ resolving dependencies ·     2.2s",
                "  ✓ importing dependencies ·     9.4s",
                "  ✓ generating the runner  ·     3.0s",
                "  ✓ building the program   ·     5.0s · 2 crates",
                "  ✓ starting the program   ·     1.0s",
                "  ✓ compiling the runtime  ·    10.0s · 3 crates",
            ]
        );
        assert_eq!(
            report.line(),
            "rawr: ready in 21.0s: resolving dependencies 2.2s, \
             importing dependencies 9.4s, generating the runner 3.0s, \
             building the program 5.0s, starting the program 1.0s; \
             alongside, compiling the runtime 10.0s"
        );
    }

    const STORE: &str = "/Users/a/rawr-try/target/rawr/store";

    /// A launch of rawr-try begun `at`, whose sequence is looking up the
    /// stored resolution from 0.4 s on and waits for its own store, held by
    /// another rawr, from 0.5 s on.
    fn blocked_on_the_store(at: Instant) -> State {
        let mut state = State::new();
        state.start(at, LOADING, None, None);
        state.project = "rawr-try".into();
        state.places = Places {
            store: Some(PathBuf::from(STORE)),
            home: Some(PathBuf::from("/Users/a")),
        };
        let after = |millis| at + Duration::from_millis(millis);
        for (millis, step) in [
            (100, "collecting imports"),
            (300, "planning imports"),
            (400, "searching the cache"),
        ] {
            state.name_step(step, after(millis));
        }
        let wait = Said::Waits {
            what: "the cache".into(),
            place: Some(PathBuf::from(STORE)),
        };
        state.hear(wait, after(500));
        state
    }

    #[test]
    fn a_wait_shows_apart_from_its_steps_time_and_no_total_counts_it() {
        let now = Instant::now();
        let mut state = blocked_on_the_store(now);
        let at = |millis| now + Duration::from_millis(millis);
        let name = |depth: usize, name: &str| format!("{name:<width$}", width = 22 - depth * 2);
        // The step worked 0.1 s and has waited 70 s: its row and its group's
        // say 0.1 s, the wait apart, and only the header's clock counts it.
        assert_eq!(
            render_block(&state.block(at(70_500)), 9, &WIDE),
            [
                "rawr ⠏ preparing rawr-try · 1m10.5s".to_owned(),
                format!("  ✓ {} ·     0.1s", name(0, LOADING)),
                format!("  ✓ {} ·     0.2s", name(0, "collecting imports")),
                format!("  ✓ {} ·     0.1s", name(0, "planning imports")),
                format!("  ⠏ {} ·     0.1s", name(0, RESOLVING_GROUP)),
                format!(
                    "    ⠏ {} ·     0.1s · waiting 1m10.0s for the cache",
                    name(1, "searching the cache")
                ),
            ]
        );
        assert_eq!(
            state.status(at(70_500), Clock::Seconds).plain(" · "),
            "searching the cache · waiting for the cache · 1m10.0s"
        );
        // Another project's store is named, from the home directory.
        let other = Wait {
            what: "the cache".into(),
            place: Some(PathBuf::from("/Users/a/other/target/rawr/store")),
            since: now,
        };
        assert_eq!(
            state.places.said(&other),
            "the cache at ~/other/target/rawr/store"
        );
        // The wait ends; the step works 0.1 s more and the next 0.4 s.
        state.hear(Said::Moved, at(70_500));
        state.name_step("restoring the cached resolution", at(70_600));
        state.advance(4, STARTING, at(71_000));
        let report = state.report(at(71_500));
        assert_eq!(
            render_report(&report, &WIDE),
            [
                "rawr ready in 1.5s · waited 1m10.0s".to_owned(),
                format!("  ✓ {} ·     0.6s", "resolving dependencies"),
                format!("  ✓ {}   ·     0.5s", STARTING),
            ]
        );
        assert_eq!(
            report.line(),
            "rawr: ready in 1.5s, waited 1m10.0s: resolving dependencies 0.6s, \
             starting the program 0.5s"
        );
    }

    #[test]
    fn a_waits_own_line_is_for_a_log_or_outside_a_launch() {
        const LINE: &str = "    Blocking waiting for file lock on the store at /p/store";
        let blocked = |terminal: bool, launch: bool| {
            let (written, kept) = mpsc::channel();
            let mut printer = Printer::new(Box::new(Kept(written)), terminal);
            printer.styled = || WIDE;
            printer.line.launch = launch.then(Instant::now);
            let (done, answered) = mpsc::channel();
            printer.hear(Event::Blocked {
                line: LINE.into(),
                done,
            });
            assert_eq!(answered.try_recv(), Ok(()));
            text(&kept)
        };
        assert_eq!(blocked(true, true), "", "the waiting row says it");
        assert_eq!(blocked(false, true), format!("{LINE}\n"));
        assert_eq!(blocked(true, false), format!("{LINE}\n"));
    }

    #[test]
    fn an_interrupt_leaves_the_last_frame_with_the_cursor_below_it() {
        let began = Instant::now()
            .checked_sub(Duration::from_secs(10))
            .expect("the clock has run ten seconds");
        let (written, kept) = mpsc::channel();
        let mut printer = Printer::new(Box::new(Kept(written)), true);
        printer.styled = || WIDE;
        printer.line = blocked_on_the_store(began);
        printer.draw();
        assert!(printer.line.drawn > 1, "the block is up");
        printer.leave(Ending::Interrupted, began + Duration::from_millis(71_700));
        let name = |depth: usize, name: &str| format!("{name:<width$}", width = 22 - depth * 2);
        let frame = [
            "rawr ✗ preparing rawr-try · 1m11.7s".to_owned(),
            format!("  ✓ {} ·     0.1s", name(0, LOADING)),
            format!("  ✓ {} ·     0.2s", name(0, "collecting imports")),
            format!("  ✓ {} ·     0.1s", name(0, "planning imports")),
            format!("  ✗ {} ·     0.1s", name(0, RESOLVING_GROUP)),
            format!(
                "    ✗ {} ·     0.1s · waiting 1m11.2s for the cache · interrupted",
                name(1, "searching the cache")
            ),
        ];
        // The frame drawn last is cleared once, and the stopped frame takes
        // its place, ending its last line.
        let written = text(&kept);
        let (_, last) = written
            .rsplit_once("\x1b[J")
            .expect("the drawn block is cleared once");
        assert_eq!(last, format!("{}\n", frame.join("\n")));
        // The process stops: nothing more is cleared or drawn.
        let (done, stopped) = mpsc::channel();
        printer.hear(Event::Stop(done));
        assert_eq!(stopped.try_recv(), Ok(()));
        assert!(printer.line.launch.is_none());
        printer.draw();
        assert_eq!(text(&kept), "");
    }

    #[test]
    fn the_checks_own_steps_nest_under_it() {
        assert_eq!(
            member("checking › lowering the program"),
            Some(Member {
                group: CHECKING,
                sub: Some("lowering the program"),
            })
        );
        assert_eq!(
            member(step_name("checking")),
            Some(Member {
                group: CHECKING,
                sub: None,
            })
        );
        assert_eq!(member(BUILDING), None);
    }

    #[test]
    fn every_task_of_a_launch_is_named_by_the_step_its_work_began_with() {
        let (mut state, now) = launch(None);
        assert_eq!(state.label(), Some(LOADING));
        state.name_step("reading API", now);
        assert_eq!(state.label(), Some("reading dependency APIs"));
        state.advance(3, BUILDING, now);
        assert_eq!(state.label(), Some(BUILDING));
        // An earlier stage's work names its own step in the stage the
        // launch is in, never that stage's.
        state.advance(1, RESOLVING, now);
        assert_eq!((state.stage, state.label()), (3, Some(RESOLVING)));
        state.advance(4, STARTING, now);
        assert_eq!(state.label(), Some(STARTING));
        let names = state.tasks.iter().map(|task| task.name).collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                LOADING,
                "reading dependency APIs",
                BUILDING,
                RESOLVING,
                STARTING
            ]
        );
        assert!(
            names.iter().all(|name| !STAGES.contains(name)),
            "no work is billed to a stage's catch-all name"
        );
    }

    #[test]
    fn each_stage_records_its_count_for_the_next_launch() {
        assert_eq!(count(b"{\"pkg_id\":1}{\"pkg_id\":2}", b"\"pkg_id\""), 2);
        let (mut state, now) = launch(None);
        state.advance(2, NIGHTLY_CHECK, now);
        hear(&mut state, &[COMPILING_SERDE], &[SERDE, DEP_ONE], now);
        state.advance(3, BUILDING, now);
        assert!(state.compiled);
        assert_eq!(state.current, [0, 2, 0, 0]);
        let records = [0, 284, 120, 0];
        assert_eq!(parse(&format(&records)), Some(records));
        // A record written with each stage's time still reads.
        assert_eq!(
            parse("0 2000\n284 10000\n120 7000\n0 1000\n"),
            Some(records)
        );
        assert_eq!(parse("1\n3\n"), None);
    }
}

#[cfg(test)]
mod source_split_tests {
    /// The runner's Rust sources split by the unit that compiles each
    /// and by file name, its manifests left out (#2698).
    #[test]
    fn the_runners_sources_split_by_unit_and_file() {
        let (units, names) = super::source_split(
            [
                ("src/rawr_tables.rs", 10),
                ("rawr-crates/naga/src/rawr_rows.rs", 7),
                ("rawr-crates/naga/src/lib.rs", 3),
                ("rawr-crates/glam/src/lib.rs", 2),
                ("rawr-crates/glam/Cargo.toml", 99),
            ]
            .into_iter(),
        );
        assert_eq!(
            units.into_iter().collect::<Vec<_>>(),
            [("glam", 2), ("naga", 10), ("runner", 10)]
        );
        assert_eq!(names["lib.rs"], 5);
        assert!(!names.contains_key("Cargo.toml"));
    }

    /// The adapter bodies a generation rendered are said by kind, the
    /// largest first, and counted afresh for the next generation (#2698).
    #[test]
    fn the_adapter_bodies_are_said_by_kind() {
        let mut adapters = super::ADAPTERS.lock().unwrap();
        adapters.insert("fields", (2, 3 * 1_048_576));
        adapters.insert("method calls", (1, 1_048_576));
        drop(adapters);
        assert_eq!(
            super::adapters_said(),
            "fields 2 in 3.0 MB, method calls 1 in 1.0 MB"
        );
        assert_eq!(super::adapters_said(), "");
    }
}
