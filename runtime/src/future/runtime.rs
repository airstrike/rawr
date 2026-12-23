//! The runtime half of [`crate::future`]: futures Rawr code holds, and
//! [`Script`], which polls one as a std future.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Context, Waker};

use super::{Frame, Poll};

use crate::{item, Dynamic, EvalAltResult, Position, RawrResultOf};

/// What a native future gives when it ends: a function that makes its Rawr
/// value on the owner thread, where imported values are stored.
pub type Finish = Box<dyn FnOnce() -> RawrResultOf<Dynamic> + Send>;

/// A native future, made on the thread that first polls it.
pub type Native = Pin<Box<dyn std::future::Future<Output = Finish> + Send>>;

/// What makes a native future.
type Make = Box<dyn FnOnce() -> Native + Send>;

/// Work for the owner thread, boxed.
type Work = Box<dyn FnOnce() + Send>;

/// The native values a future's bodies hold, in an arena that goes with it
/// to the threads that poll it (`island::arrive`).
type Away = Box<dyn std::any::Any + Send>;

/// A future as Rawr code holds it.
#[derive(Clone)]
pub struct Future(Arc<Mutex<Option<Kind>>>);

enum Kind {
    /// An async body's step function, not yet started, the program that
    /// made it, as any thread may call it, and the arena it carries the
    /// native values it captured in ([`Future::carry`]).
    Script(item::Value, Option<Program>, Option<Away>),
    /// A native future, made when first polled.
    Native(Make),
    /// Futures polled together; their outputs in order, as a tuple.
    Join(Vec<Future>),
    /// A value already there.
    Ready(Dynamic),
    /// `std::future::poll_fn`'s closure, called with a [`Context`] each
    /// time the future is polled, and the program that made it: its
    /// `Poll<T>` is an `Option` at runtime, `Some` once it is ready.
    PollFn(item::Value, Option<Program>),
    /// A future that code polled by hand (`Future::poll`), where its
    /// poller goes on from.
    Polled(Box<Poller>),
}

impl std::fmt::Debug for Future {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Future")
    }
}

impl Future {
    /// The future a crate's `T` carried as `value`, where a later bound
    /// needs `Future`: as iced's `Task::future` takes what `window::run(id,
    /// f)` gave back of a script `f` that returns an `async` block (#551).
    ///
    /// # Panics
    ///
    /// When `value` holds no future: Rawr gives a crate's `T` a future's
    /// holder only where the program's checker typed it as one.
    #[must_use]
    pub fn held(value: crate::Value) -> Self {
        value
            .into_inner()
            .try_cast::<Self>()
            .expect("a crate's `T` the program typed as a future holds one")
    }

    /// The future of an async body whose step function is `step`: called
    /// with `()` it starts, and called with a [`Frame`] it goes on.
    #[must_use]
    pub fn script(step: item::Value) -> Self {
        Self::of(Kind::Script(step, here(), None))
    }

    /// A native future that `make` makes on the thread that first polls it.
    #[must_use]
    pub fn native(make: impl FnOnce() -> Native + Send + 'static) -> Self {
        Self::of(Kind::Native(Box::new(make)))
    }

    /// The futures in `parts`, polled together; their outputs make one
    /// tuple, in order, as `join!` gives them.
    #[must_use]
    pub fn join(parts: Vec<Self>) -> Self {
        Self::of(Kind::Join(parts))
    }

    /// A future whose output is `value`.
    #[must_use]
    pub fn ready(value: Dynamic) -> Self {
        Self::of(Kind::Ready(value))
    }

    /// The future `std::future::poll_fn` makes of the closure `poll`,
    /// which each poll calls with a [`Context`] and which gives `Some` of
    /// its output once it is ready, `None` while it is pending.
    #[must_use]
    pub fn poll_fn(poll: item::Value) -> Self {
        Self::of(Kind::PollFn(poll, here()))
    }

    fn of(kind: Kind) -> Self {
        Self(Arc::new(Mutex::new(Some(kind))))
    }

    /// Poll this future once, as `Future::poll` does, with the task's
    /// waker `waker`: `Some` of its output once it ends, `None` while it is
    /// pending. Its poller stays with it between polls, so a later poll or
    /// `.await` goes on from where this one left it, and a poll after it
    /// ended fails as Rust's futures may.
    pub fn poll_once(&self, waker: &Waker) -> RawrResultOf<Option<Dynamic>> {
        let kind = lock(&self.0).take();
        let mut poller = match kind {
            Some(Kind::Polled(poller)) => *poller,
            kind => Poller::of(kind),
        };
        let polled = poller.poll(&mut Context::from_waker(waker));
        let left = match polled {
            std::task::Poll::Pending => poller,
            std::task::Poll::Ready(_) => Poller::Failed(None),
        };
        *lock(&self.0) = Some(Kind::Polled(Box::new(left)));
        match polled {
            std::task::Poll::Pending => Ok(None),
            std::task::Poll::Ready(output) => output.map(Some),
        }
    }

    /// Run this future as a std future. Its first run takes it: a copy
    /// that runs again panics, as a moved future can't be polled twice.
    #[must_use]
    pub fn into_script(self) -> Script {
        let away = match &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            Some(Kind::Script(_, _, away)) => away.take(),
            _ => None,
        };
        Script {
            poller: Poller::from(&self),
            away,
        }
    }

    /// Give `carry` the step function of this future's body, whose
    /// captures it may change, to carry the native values they hold on
    /// this thread to the threads that poll it, in the arena it gives
    /// back, as a tokio worker polls a program's `async move { .. bytes ..
    /// }` (#1985). Where an owner serves the steps, they run on it, where
    /// the values are, and nothing is carried.
    pub fn carry(&self, carry: impl FnOnce(&mut Dynamic) -> Option<Away>) {
        if served() {
            return;
        }
        let mut kind = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(Kind::Script(step, _, away @ None)) = &mut *kind else {
            return;
        };
        let mut value = Dynamic::from(step.clone());
        *away = carry(&mut value);
        if let Ok(rebound) = value.try_cast_result::<item::Value>() {
            *step = rebound;
        }
    }

    /// Run this future as a std future of `T`, which `finish` makes from
    /// its Rawr output on the owner thread, where the program's imported
    /// values are stored: where native code takes a future of a type of
    /// its own, as iced's `Task::future(impl Future<Output = T>)` does.
    #[must_use]
    pub fn into_native<T, F>(self, finish: F) -> Converted<T, F>
    where
        T: Send + 'static,
        F: FnOnce(Dynamic) -> T + Send + 'static,
    {
        Converted {
            script: self.into_script(),
            finish: Some(finish),
            output: None,
        }
    }
}

/// A Rawr future as a [`std::future::Future`] of the native value its
/// output makes ([`Future::into_native`]).
pub struct Converted<T, F> {
    script: Script,
    finish: Option<F>,
    output: Option<Made<T>>,
}

/// The value a [`Converted`] gives, once the owner thread made it, and who
/// waits for it.
type Made<T> = Arc<Mutex<(Option<T>, Option<Waker>)>>;

// Nothing is pinned in place: the script is polled through its own handle.
impl<T, F> Unpin for Converted<T, F> {}

impl<T, F> std::future::Future for Converted<T, F>
where
    T: Send + 'static,
    F: FnOnce(Dynamic) -> T + Send + 'static,
{
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> std::task::Poll<T> {
        use std::task::Poll::{Pending, Ready};
        let this = self.get_mut();
        if let Some(output) = &this.output {
            let mut state = lock(output);
            return match state.0.take() {
                Some(value) => Ready(value),
                None => {
                    state.1 = Some(cx.waker().clone());
                    Pending
                }
            };
        }
        let Self {
            script,
            finish,
            output,
        } = this;
        // The output is made in the script's arena, as its bodies run.
        script.polled(|poller| {
            let value = match poller.poll(cx) {
                Pending => return Pending,
                Ready(Ok(value)) => value,
                Ready(Err(error)) => panic!("{}", message(&error)),
            };
            let Some(finish) = finish.take() else {
                panic!("rawr: a future was polled after it ended");
            };
            if owns() || !served() {
                return Ready(finish(value));
            }
            let made = Arc::new(Mutex::new((None, Some(cx.waker().clone()))));
            let shared = Arc::downgrade(&made);
            *output = Some(made);
            on_owner(move || {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let made = finish(value);
                let waker = {
                    let mut state = lock(&shared);
                    state.0 = Some(made);
                    state.1.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            });
            Pending
        })
    }
}

/// A Rawr future as a [`std::future::Future`], which is `Send`.
pub struct Script {
    poller: Poller,
    /// The native values its bodies hold between two polls on threads no
    /// owner serves, which go with it to the thread that polls it next.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    away: Option<Box<dyn std::any::Any + Send>>,
}

impl std::fmt::Debug for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Script")
    }
}

impl Script {
    /// Poll for the Rawr output, or the error that ended it.
    pub fn poll_output(&mut self, cx: &mut Context<'_>) -> std::task::Poll<RawrResultOf<Dynamic>> {
        self.polled(|poller| poller.poll(cx))
    }

    /// `work` with the poller where the script's bodies run. On a thread
    /// that no owner serves, as a tokio worker polling iced's
    /// `Task::perform` future, that is inside the arena the script takes
    /// from poll to poll, so the native values a body holds across an
    /// `.await` are there on whichever thread polls it next (#1949).
    /// A script that carries the native values its body captured polls in
    /// their arena on the owner thread too (`Future::carry`).
    fn polled<R>(&mut self, work: impl FnOnce(&mut Poller) -> R) -> R {
        if (owns() || served()) && self.away.is_none() {
            return work(&mut self.poller);
        }
        #[cfg(feature = "rust-import")]
        let arrived = crate::island::arrive(&mut self.away);
        let output = work(&mut self.poller);
        #[cfg(feature = "rust-import")]
        if arrived {
            self.away = crate::island::depart();
        }
        output
    }
}

impl std::future::Future for Script {
    type Output = crate::Value;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> std::task::Poll<Self::Output> {
        // The output leaves the arena its bodies ran in, which ends with
        // the future, with the native values it holds (#1957).
        #[cfg(feature = "rust-import")]
        let polled = self.polled(|poller| {
            poller
                .poll(cx)
                .map(|output| output.map(crate::island::output))
        });
        #[cfg(not(feature = "rust-import"))]
        let polled = self.poll_output(cx);
        match polled {
            std::task::Poll::Pending => std::task::Poll::Pending,
            std::task::Poll::Ready(Ok(value)) => std::task::Poll::Ready(crate::Value::from(value)),
            std::task::Poll::Ready(Err(error)) => panic!("{}", message(&error)),
        }
    }
}

/// The text of a script failure, as `rawr run` prints it.
#[must_use]
pub fn message(error: &EvalAltResult) -> String {
    match error {
        EvalAltResult::ErrorRuntime(value, ..) if value.is_string() => value.to_string(),
        error => error.to_string(),
    }
}

/// A run-time failure with `message`, as a native future's output gives
/// one.
pub fn error(message: impl Into<String>) -> Box<EvalAltResult> {
    failure(message)
}

fn failure(message: impl Into<String>) -> Box<EvalAltResult> {
    EvalAltResult::ErrorRuntime(message.into().into(), Position::NONE).into()
}

enum Poller {
    Script(Box<Stepper>),
    Native {
        make: Option<Make>,
        running: Option<Native>,
        made: Option<Arc<Slot>>,
    },
    /// Each part until it ends, then its output: a part that ended is
    /// dropped then, with what it captured, as `join!` drops it.
    Join(Vec<(Option<Poller>, Option<Dynamic>)>),
    Ready(Option<Dynamic>),
    Failed(Option<Box<EvalAltResult>>),
    /// `poll_fn`'s closure, called on each poll.
    PollFn(Box<Called>),
}

impl From<&Future> for Poller {
    fn from(future: &Future) -> Self {
        Self::of(lock(&future.0).take())
    }
}

impl Poller {
    /// The poller of a future of `kind`, which it takes; `None` is one
    /// already awaited.
    fn of(kind: Option<Kind>) -> Self {
        match kind {
            None => Self::Failed(Some(failure("rawr: this future was already awaited"))),
            Some(Kind::Script(step, program, _)) => {
                Self::Script(Box::new(Stepper::new(step, program)))
            }
            Some(Kind::Native(make)) => Self::Native {
                make: Some(make),
                running: None,
                made: None,
            },
            Some(Kind::Join(parts)) => Self::Join(
                parts
                    .iter()
                    .map(|part| (Some(Self::from(part)), None))
                    .collect(),
            ),
            Some(Kind::Ready(value)) => Self::Ready(Some(value)),
            Some(Kind::PollFn(poll, program)) => Self::PollFn(Box::new(Called::new(poll, program))),
            Some(Kind::Polled(poller)) => *poller,
        }
    }
}

impl Poller {
    fn poll(&mut self, cx: &mut Context<'_>) -> std::task::Poll<RawrResultOf<Dynamic>> {
        use std::task::Poll::{Pending, Ready};
        match self {
            Self::Script(stepper) => stepper.poll(cx),
            Self::Native {
                make,
                running,
                made,
            } => {
                if let Some(slot) = made {
                    return slot.poll(cx);
                }
                if running.is_none() {
                    let Some(make) = make.take() else {
                        return Ready(Err(failure(
                            "rawr: a native future was polled after it ended",
                        )));
                    };
                    *running = Some(make());
                }
                let Some(future) = running.as_mut() else {
                    return Pending;
                };
                match future.as_mut().poll(cx) {
                    Pending => Pending,
                    Ready(finish) => {
                        *running = None;
                        let slot = Slot::run(finish, cx.waker());
                        let output = slot.poll(cx);
                        *made = Some(slot);
                        output
                    }
                }
            }
            Self::Join(parts) => {
                let mut pending = false;
                for (part, output) in parts.iter_mut() {
                    let Some(poller) = part.as_mut() else {
                        continue;
                    };
                    match poller.poll(cx) {
                        Pending => pending = true,
                        Ready(Ok(value)) => {
                            *output = Some(value);
                            *part = None;
                        }
                        Ready(Err(error)) => return Ready(Err(error)),
                    }
                }
                if pending {
                    return Pending;
                }
                Ready(Ok(Dynamic::from_array(
                    parts
                        .iter_mut()
                        .filter_map(|(_, output)| output.take())
                        .collect(),
                )))
            }
            Self::Ready(value) => match value.take() {
                Some(value) => Ready(Ok(value)),
                None => Ready(Err(failure("rawr: a future was polled after it ended"))),
            },
            Self::Failed(error) => Ready(Err(error
                .take()
                .unwrap_or_else(|| failure("rawr: a future was polled after it ended")))),
            Self::PollFn(called) => called.poll(cx),
        }
    }
}

/// The context a future is polled with, as Rawr code holds it: what
/// `poll_fn`'s closure and `Future::poll` take, the polling task's waker.
#[derive(Clone)]
pub struct Waking(Waker);

impl std::fmt::Debug for Waking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Context { waker: .. }")
    }
}

impl Waking {
    /// The context of a task that `waker` wakes, as
    /// `Context::from_waker(&waker)` makes it.
    #[must_use]
    pub fn new(waker: Waker) -> Self {
        Self(waker)
    }

    /// The polling task's waker.
    #[must_use]
    pub fn waker(&self) -> &Waker {
        &self.0
    }
}

/// The `Poll` a call of `poll_fn`'s closure gave, `Some` once it is ready.
/// A closure gives back each `&mut` parameter it takes after its value
/// (`Callable::call_places`), as it does its `&mut Context`.
fn polled(output: Dynamic) -> Option<Dynamic> {
    let output = if output.is_array() {
        output.into_array().ok()?.into_iter().next()?
    } else {
        output
    };
    crate::option::take_value(output)
}

/// `poll_fn`'s closure, called on the owner thread or where it is polled,
/// as an async body's steps are ([`Stepper`]).
struct Called {
    shared: Arc<Mutex<Call>>,
    program: Option<Program>,
}

struct Call {
    /// The closure, with what it captured; dropped once it is ready.
    poll: Option<item::Value>,
    /// What a call the owner ran gave: `Some` of the output once ready.
    output: Option<RawrResultOf<Option<Dynamic>>>,
    /// Whether a call waits for the owner.
    queued: bool,
    /// Whether the task polled again while a call waited: what the call
    /// polled woke it before the call ended, so the call's end wakes it.
    repolled: bool,
    waker: Option<Waker>,
}

impl Called {
    fn new(poll: item::Value, program: Option<Program>) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Call {
                poll: Some(poll),
                output: None,
                queued: false,
                repolled: false,
                waker: None,
            })),
            program,
        }
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> std::task::Poll<RawrResultOf<Dynamic>> {
        use std::task::Poll::{Pending, Ready};
        let ready = |output: RawrResultOf<Option<Dynamic>>| match output {
            Ok(Some(value)) => Ready(Ok(value)),
            Ok(None) => Pending,
            Err(error) => Ready(Err(error)),
        };
        let mut call = lock(&self.shared);
        // A call the owner ran: a pending one registered the waker with
        // what it polled, which woke this poll to call again.
        if let Some(output @ (Ok(Some(_)) | Err(_))) = call.output.take() {
            call.poll = None;
            return ready(output);
        }
        if call.queued {
            call.repolled = true;
            call.waker = Some(cx.waker().clone());
            return Pending;
        }
        let Some(poll) = call.poll.clone() else {
            return Ready(Err(failure("rawr: a future was polled after it ended")));
        };
        let context = Dynamic::from(Waking(cx.waker().clone()));
        let output = if owns() {
            drop(call);
            let _entry = trampoline();
            with_host(|host| host.invoke(&poll, &mut [context]))
        } else if !served() {
            drop(call);
            self.program.clone().map(|program| {
                let _entry = entry();
                let _running = Running::enter(&program);
                program.invoke(&poll, &mut [context])
            })
        } else {
            call.queued = true;
            call.waker = Some(cx.waker().clone());
            drop(call);
            let shared = Arc::downgrade(&self.shared);
            send(Job::new(move || {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let _entry = trampoline();
                let output = with_host(|host| host.invoke(&poll, &mut [context]))
                    .unwrap_or_else(|| Err(failure("rawr: no program runs async code here")))
                    .map(polled);
                let waker = {
                    let mut call = lock(&shared);
                    call.queued = false;
                    let ended = !matches!(output, Ok(None));
                    call.output = Some(output);
                    // A pending call registered the waker with what it
                    // polled, which wakes the task to call again; one that
                    // ended, or that was woken while it ran, wakes it now.
                    let repolled = std::mem::take(&mut call.repolled);
                    call.waker.take().filter(|_| ended || repolled)
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            }));
            return Pending;
        };
        let output = output
            .unwrap_or_else(|| Err(failure("rawr: no program runs async code on this thread")))
            .map(polled);
        if matches!(output, Ok(Some(_)) | Err(_)) {
            lock(&self.shared).poll = None;
        }
        ready(output)
    }
}

/// An async body run step by step: on the owner thread, or where it is
/// polled when no owner serves this process's async code.
struct Stepper {
    shared: Arc<Mutex<Step>>,
    awaiting: Option<Box<Poller>>,
    /// The program the body was made in, as any thread may call it.
    program: Option<Program>,
}

pub(crate) struct Step {
    /// The step function, with what the body captured; dropped when the
    /// body ends, as Rust drops a finished future's state.
    step: Option<item::Value>,
    /// The suspended body, once it has awaited.
    frame: Option<Frame>,
    /// The awaited future's output, to resume with.
    input: Option<Dynamic>,
    state: State,
    waker: Option<Waker>,
    /// Whether the reload's live bodies list it (`live`): from its
    /// first suspension on.
    listed: bool,
}

enum State {
    /// Ready to run its next step.
    Idle,
    /// Its next step waits for the owner.
    Queued,
    /// The step awaits this future.
    Awaiting(Future),
    /// The body ended.
    Done(RawrResultOf<Dynamic>),
    /// A step panicked; its poller panics with the same payload.
    Panicked(Box<dyn std::any::Any + Send>),
    /// The output was taken.
    Taken,
}

impl Stepper {
    fn new(step: item::Value, program: Option<Program>) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Step {
                step: Some(step),
                frame: None,
                input: None,
                state: State::Idle,
                waker: None,
                listed: false,
            })),
            awaiting: None,
            program,
        }
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> std::task::Poll<RawrResultOf<Dynamic>> {
        use std::task::Poll::{Pending, Ready};
        loop {
            if let Some(awaiting) = self.awaiting.as_mut() {
                let output = match awaiting.poll(cx) {
                    Pending => return Pending,
                    Ready(output) => output,
                };
                self.awaiting = None;
                let mut step = lock(&self.shared);
                match output {
                    Ok(value) => {
                        step.input = Some(value);
                        step.state = State::Idle;
                    }
                    Err(error) => {
                        step.state = State::Taken;
                        return Ready(Err(error));
                    }
                }
            }
            let mut step = lock(&self.shared);
            match std::mem::replace(&mut step.state, State::Taken) {
                State::Idle => {
                    if owns() {
                        drop(step);
                        // A step is a call from native code into script
                        // code: outside every other one, the generation
                        // offered last is admitted first, and a suspended
                        // body resumes in it (D553.1).
                        let _entry = trampoline();
                        run(&self.shared, |step, arguments| {
                            with_host(|host| host.invoke(step, arguments))
                        });
                    } else if !served() {
                        // No owner drains steps, as in an iced app whose
                        // main thread runs its event loop: the step runs
                        // where its executor polls it, as Rust's does,
                        // in an evaluation of its own (D490, #1949).
                        drop(step);
                        let program = self.program.clone();
                        run(&self.shared, |step, arguments| {
                            let program = program?;
                            let _entry = entry();
                            let _running = Running::enter(&program);
                            Some(program.invoke(step, arguments))
                        });
                    } else {
                        step.state = State::Queued;
                        step.waker = Some(cx.waker().clone());
                        drop(step);
                        // A queued step holds its body weakly: a future
                        // dropped before the owner reaches it runs no more.
                        let shared = Arc::downgrade(&self.shared);
                        send(Job::new(move || {
                            let Some(shared) = shared.upgrade() else {
                                return;
                            };
                            let _entry = trampoline();
                            run(&shared, |step, arguments| {
                                with_host(|host| host.invoke(step, arguments))
                            });
                            let waker = lock(&shared).waker.take();
                            drop(shared);
                            if let Some(waker) = waker {
                                waker.wake();
                            }
                        }));
                        return Pending;
                    }
                }
                State::Queued => {
                    step.state = State::Queued;
                    step.waker = Some(cx.waker().clone());
                    return Pending;
                }
                State::Awaiting(future) => {
                    drop(step);
                    self.awaiting = Some(Box::new(Poller::from(&future)));
                }
                State::Done(output) => return Ready(output),
                State::Panicked(payload) => std::panic::resume_unwind(payload),
                State::Taken => {
                    return Ready(Err(failure("rawr: a future was polled after it ended")))
                }
            }
        }
    }
}

impl Drop for Stepper {
    /// A body dropped before it ends, as a cancelled task's is, drops what it
    /// holds on the owner thread: a suspended `for` loop's iterator can only
    /// be dropped where it was made.
    fn drop(&mut self) {
        if owns() {
            return;
        }
        let mut step = lock(&self.shared);
        let held = (step.frame.take(), step.step.take(), step.input.take());
        drop(step);
        if held.0.is_some() || held.1.is_some() || held.2.is_some() {
            send(Job::new(move || drop(held)));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run one step of the body in `shared` by `invoke`, which calls the step
/// function in the program: `None` when no program runs here.
fn run(
    shared: &Arc<Mutex<Step>>,
    invoke: impl FnOnce(&item::Value, &mut [Dynamic]) -> Option<RawrResultOf<Dynamic>>,
) {
    let (step, argument) = {
        let mut state = lock(shared);
        let argument = match (state.frame.take(), state.input.take()) {
            (Some(frame), input) => frame.resume(input.unwrap_or(Dynamic::UNIT)),
            (None, _) => Dynamic::UNIT,
        };
        let Some(step) = state.step.clone() else {
            state.state = State::Done(Err(failure("rawr: a future was polled after it ended")));
            return;
        };
        (step, argument)
    };
    // A panic in a step, as native code's, is its future's: it reaches the
    // thread that polls it, not the owner's runtime.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        invoke(&step, &mut [argument])
            .unwrap_or_else(|| Err(failure("rawr: no program runs async code on this thread")))
    }));
    let mut state = lock(shared);
    let state = &mut *state;
    let result = match result {
        Ok(result) => result,
        Err(payload) => {
            state.state = State::Panicked(payload);
            state.step = None;
            state.frame = None;
            return;
        }
    };
    state.state = match result {
        Err(error) => State::Done(Err(error)),
        // A body that never awaits gives its output as it is.
        Ok(output) if !output.is::<Poll>() => State::Done(Ok(output)),
        Ok(output) => match output.cast::<Poll>() {
            Poll::Ready(value) => State::Done(Ok(value)),
            Poll::Pending { future, frame } => {
                state.frame = Some(frame);
                if !state.listed {
                    state.listed = true;
                    suspend(shared);
                }
                match future.try_cast::<Future>() {
                    Some(future) => State::Awaiting(future),
                    None => State::Done(Err(failure(
                        "rawr: an async body awaited a value that is not a future",
                    ))),
                }
            }
        },
    };
    if matches!(state.state, State::Done(_)) {
        state.step = None;
        state.frame = None;
    }
}

/// List the body in `shared`, which suspended for the first time, among
/// the live bodies a reload checks: one that waits in a function the
/// reload changed can't resume (#2117).
fn suspend(shared: &Arc<Mutex<Step>>) {
    crate::live::live().suspended.push(Arc::downgrade(shared));
}

/// The step function of each async body suspended now, with the hash of
/// the body it waits in: it resumes only in a generation whose function
/// has the same one.
pub fn suspended() -> Vec<(item::Value, u64)> {
    let steps = crate::live::live().suspended.alive();
    steps
        .iter()
        .filter_map(|shared| {
            let step = lock(shared);
            Some((step.step.clone()?, step.frame.as_ref()?.body()?))
        })
        .collect()
}

/// A native output made a Rawr value on the owner thread.
struct Slot {
    output: Mutex<(Option<RawrResultOf<Dynamic>>, Option<Waker>)>,
}

impl Slot {
    fn run(finish: Finish, waker: &Waker) -> Arc<Self> {
        let slot = Arc::new(Self {
            output: Mutex::new((None, Some(waker.clone()))),
        });
        if owns() {
            lock(&slot.output).0 = Some(finish());
        } else {
            let shared = Arc::downgrade(&slot);
            send(Job::new(move || {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let output = finish();
                let waker = {
                    let mut state = lock(&shared.output);
                    state.0 = Some(output);
                    state.1.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            }));
        }
        slot
    }

    fn poll(&self, cx: &mut Context<'_>) -> std::task::Poll<RawrResultOf<Dynamic>> {
        let mut state = lock(&self.output);
        match state.0.take() {
            Some(output) => std::task::Poll::Ready(output),
            None => {
                state.1 = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        }
    }
}

/// The program an owner thread runs async steps in.
pub trait Host {
    /// Call `function` with `arguments` in the current generation.
    fn invoke(&self, function: &item::Value, arguments: &mut [Dynamic]) -> RawrResultOf<Dynamic>;

    /// The program as any thread may call it, each call with an evaluation
    /// of its own (D490), for a script closure native code calls.
    fn share(&self) -> Option<Program> {
        None
    }
}

thread_local! {
    static HOST: RefCell<Option<Rc<dyn Host>>> = const { RefCell::new(None) };
}

/// The running program as any thread may use it: each call runs with an
/// evaluation of its own (D490).
pub trait Remote: crate::func::SendSync {
    /// Call `function` with `arguments`.
    fn invoke(&self, function: &item::Value, arguments: &mut [Dynamic]) -> RawrResultOf<Dynamic>;

    /// Check `value` against the exact type `witness` proves.
    fn validate(
        &self,
        witness: &crate::host::runtime::Witness,
        value: &Dynamic,
    ) -> Result<(), String>;

    /// A copy of `value` made by its type's own `Clone`, when the program
    /// wrote one; `None` for a derived `Clone`, which copies the value.
    fn clone_value(&self, value: &Dynamic) -> Option<RawrResultOf<Dynamic>> {
        let _ = value;
        None
    }

    /// `value`'s `Debug` text as its derived `Debug` writes it.
    fn debug(&self, value: &Dynamic) -> Option<String> {
        let _ = value;
        None
    }

    /// `lhs == rhs` by their script type's own `PartialEq`, when the
    /// program wrote one, and else as a derived one compares them.
    fn equal(&self, lhs: &Dynamic, rhs: &Dynamic) -> Option<RawrResultOf<bool>> {
        let _ = (lhs, rhs);
        None
    }

    /// `lhs`'s `partial_cmp` of `rhs`, or with `total` its `cmp`, by their
    /// script type's own `PartialOrd` or `Ord` when the program wrote one,
    /// and else as a derived one orders them. `Ok(None)` when unordered.
    fn compare(
        &self,
        lhs: &Dynamic,
        rhs: &Dynamic,
        total: bool,
    ) -> Option<RawrResultOf<Option<std::cmp::Ordering>>> {
        let _ = (lhs, rhs, total);
        None
    }

    /// `value`'s text as its script type's own `Display` writes it; `None`
    /// when the type has none.
    fn display(&self, value: &Dynamic) -> Option<RawrResultOf<String>> {
        let _ = value;
        None
    }

    /// The `Default` of the script type at `path` (`State`, `app::State`):
    /// its own `impl Default`, or the derived one (D594). `None` when the
    /// program has no such type.
    fn default_of(&self, path: &str) -> Option<RawrResultOf<Dynamic>> {
        let _ = path;
        None
    }

    /// Whether `value` is of the script type the runner names by `path`
    /// (`State`, `app::State`): the tag a class stand-in reads (D1125.1).
    fn is_of(&self, value: &Dynamic, path: &str) -> bool {
        let _ = (value, path);
        false
    }

    /// The function the program holds at `path`, its owner's path and the
    /// member (`Arc::Program<Message>::draw`): a function of a script impl
    /// native code calls through the owner's proxy (D594).
    fn member(&self, path: &str) -> Option<item::Value> {
        let _ = path;
        None
    }

    /// The witness of each parameter of the function at `path`, as
    /// [`Remote::member`] finds it, where it has one: what a native value
    /// native code gives it is attested as (D594).
    fn member_witnesses(&self, path: &str) -> Vec<Option<crate::host::runtime::Witness>> {
        let _ = path;
        Vec::new()
    }

    /// Whether `function`, a callable `from` made, runs here: the same
    /// item by its stable key and signature, and for a lifted closure the
    /// same closures in the function that writes it (D553.5).
    fn rebinds(&self, function: &item::Value, from: &dyn Remote) -> bool {
        let _ = (function, from);
        false
    }

    /// The closures written by the function that writes `closure`, each by
    /// its key and signature, which carries its captures' names and types.
    /// `None` when this program can't say.
    fn closures(&self, closure: &item::Key) -> Option<&[item::Value]> {
        let _ = closure;
        None
    }

    /// The schema of the script type `identity` this program's code makes
    /// values of; `None` when it has no such type (#1746).
    fn makes(
        &self,
        identity: &crate::type_def::Identity,
    ) -> Option<&crate::program::schema::Fingerprint> {
        let _ = identity;
        None
    }
}

/// A program any thread may call into.
pub type Program = Arc<dyn Remote>;

thread_local! {
    /// How many calls from native code into script code this thread is
    /// inside (D553.1). A marked `main`'s own frame is not one.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// How many marked functions' trampolines outside every call from
    /// native code into script code this thread is inside: they run as
    /// `main`'s own frame does, so [`DEPTH`] doesn't count them.
    static CALLS: Cell<usize> = const { Cell::new(0) };
    /// Where this thread is in the first call after a swap (D553.6).
    static FIRST: Cell<First> = const { Cell::new(First::Returned) };
}

/// The first call from native code into the program after a swap
/// (D553.6): a panic before it returns may come of the swap, as a
/// framework's check that its hooks keep their order, and restarts the
/// program; a later one is the program's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum First {
    /// A swap was admitted, and no call since returned.
    #[cfg_attr(
        not(feature = "rust-import"),
        expect(dead_code, reason = "only an island's admission swaps")
    )]
    Open,
    /// The program failed in it, or a panic unwound it.
    Failed,
    /// It returned, or no swap was admitted.
    Returned,
}

/// The thread that owns the program admitted a swap: its first call from
/// native code from now is the one a panic restarts the program in
/// (D553.6).
#[cfg(feature = "rust-import")]
pub(crate) fn swapped() {
    FIRST.set(First::Open);
}

/// The program failed in a call from native code, which panics with its
/// failure: in the first call after a swap, that panic restarts it.
#[cfg(feature = "rust-import")]
pub(crate) fn failed() {
    if FIRST.get() == First::Open {
        FIRST.set(First::Failed);
    }
}

/// An outermost call from native code into script code ended: the first
/// one after a swap returned, unless a panic unwinds it.
fn outermost_ended() {
    if DEPTH.get() != 0 || CALLS.get() != 0 {
        return;
    }
    match (FIRST.get(), std::thread::panicking()) {
        (First::Open, true) => FIRST.set(First::Failed),
        (First::Open, false) => FIRST.set(First::Returned),
        (First::Failed | First::Returned, _) => {}
    }
}

/// The status a runner ends with when its program panicked in the first
/// call from native code after a swap, or before that call returned: `rawr
/// run` starts the program again, with the new code (D553.6). A later
/// panic is the program's own, and ends it with Rust's 101.
pub const PANICKED_AFTER_SAVE: i32 = 77;

/// The status a runner whose program panicked on this thread ends with:
/// [`PANICKED_AFTER_SAVE`] when the panic came in the first
/// call after a swap, or before it returned, and Rust's 101 otherwise.
#[must_use]
pub fn panicked() -> i32 {
    match FIRST.get() {
        First::Open | First::Failed => PANICKED_AFTER_SAVE,
        First::Returned => 101,
    }
}

/// What other threads hand the thread that owns the program: the
/// generation the reload thread offered last (D553.3), and the jobs any
/// thread sends an owner that drains them itself, as the thread running
/// the runtime entry's `block_on` does in its own poll (D527), with what
/// wakes it. They share one lock.
struct Inbox {
    /// The latest generation offered, as what admits it on the owner. A
    /// newer offer replaces an older one.
    offered: Option<Box<dyn FnOnce() + Send>>,
    jobs: VecDeque<Job>,
    /// What wakes the owner when a job arrives, once it polled.
    waker: Option<Waker>,
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    offered: None,
    jobs: VecDeque::new(),
    waker: None,
});

/// Whether the [`INBOX`] holds an offer, read at each entry.
static WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether this process has reached a point that admits a generation
/// ([`admits`]).
static ENTERED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this process has reached a point that admits a generation
/// [`offer`]ed: an outermost call from native code into script code, an
/// executor's poll that runs a step of an async body among them, or a
/// [`sleep`] outside every such call. A program that never reaches one, as
/// a `main` that loops in script code alone and never sleeps, would never
/// run the new generation.
#[must_use]
pub fn admits() -> bool {
    ENTERED_ONCE.load(std::sync::atomic::Ordering::Acquire)
}

/// Offer a committed generation to the thread that owns the program
/// (D553.3): `admit` runs there at its next outermost entry from native
/// code, so the whole call tree of each entry runs in one generation. The
/// latest offer wins.
///
/// A program that shows windows runs its event loop on the main thread,
/// which is idle between events: the main thread admits the offer there,
/// outside every call into script code, and then its windows redraw, so
/// the frame that follows draws with the new generation without any input
/// (#1479, #1889). The frame need not call marked code for the generation
/// to be admitted first.
pub fn offer(admit: impl FnOnce() + Send + 'static) {
    let older = {
        let mut inbox = lock(&INBOX);
        WAITING.store(true, std::sync::atomic::Ordering::Release);
        // A generation a [`defer`] holds is older: this one replaces it.
        inbox.offered.replace(Box::new(move || {
            drop(DEFERRED.take());
            admit();
        }))
    };
    drop(older);
    crate::redraw::windows_after(admit_idle);
}

thread_local! {
    /// What admits the generation the thread that owns the program
    /// [`defer`]red, kept on that thread.
    static DEFERRED: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// On the thread that owns the program, admit a generation its admission
/// gave back as waiting (D1164) at the next point that admits one, as
/// [`offer`] does, unless a newer one is offered first, which replaces it.
/// Nothing redraws for it: what it waits for ends at a call.
pub fn defer(admit: impl FnOnce() + 'static) {
    DEFERRED.set(Some(Box::new(admit)));
    let mut inbox = lock(&INBOX);
    if inbox.offered.is_none() {
        WAITING.store(true, std::sync::atomic::Ordering::Release);
        inbox.offered = Some(Box::new(|| {
            if let Some(admit) = DEFERRED.take() {
                admit();
            }
        }));
    }
}

/// Admit the generation offered last when this thread owns the program
/// and is outside every call from native code into script code, as an
/// event loop is between events, or a page's handler of an edit is.
/// Inside one, the next outermost entry admits it.
pub fn admit_idle() {
    if outermost() {
        admit_waiting(Point::Idle);
    }
}

/// Inside a call from native code into script code until it drops
/// (D553.1). The outermost one on the thread that owns the program first
/// admits the generation [`offer`]ed last.
#[must_use]
pub fn entry() -> Entry {
    let depth = DEPTH.with(|depth| depth.replace(depth.get() + 1));
    if depth == 0 {
        admit_offered(Point::Entry);
    }
    Entry(())
}

/// A call native code makes through a marked function's trampoline (D501),
/// or a step of an async body an executor polls, on the thread that owns
/// the program. Outside every call from native code into script code, it
/// runs as a marked `main`'s own frame does (#1119):
/// it first admits the generation [`offer`]ed last, and the callables it
/// gives native code are held (D553.5), so native code's calls of them are
/// the outermost entries that admit newer ones. A native `main` whose
/// marked `run()` starts iced's event loop takes each save at iced's next
/// call of `update` or `view`. Inside one, it is an [`entry`].
pub fn trampoline() -> Trampoline {
    if !outermost() {
        return Trampoline::Inner(entry());
    }
    admit_offered(Point::Trampoline);
    CALLS.set(CALLS.get() + 1);
    Trampoline::Outermost
}

/// The guard [`trampoline`] gives: an [`Entry`] inside a call from native
/// code into script code, and otherwise one that notes the call's end.
#[must_use]
pub enum Trampoline {
    /// Inside a call from native code into script code: an [`Entry`].
    Inner(Entry),
    /// Outside every one, as `main`'s own frame runs.
    Outermost,
}

impl Drop for Trampoline {
    fn drop(&mut self) {
        if let Self::Outermost = self {
            CALLS.set(CALLS.get().saturating_sub(1));
            outermost_ended();
        }
    }
}

/// What the outermost entry from native code, or a sleep outside every
/// one, does first: note that the process reached a point that admits, and
/// on the thread that owns the program, admit the generation offered last.
fn admit_offered(point: Point) {
    if !ENTERED_ONCE.load(std::sync::atomic::Ordering::Relaxed) {
        ENTERED_ONCE.store(true, std::sync::atomic::Ordering::Release);
    }
    admit_waiting(point);
}

/// Where the owner thread admits a generation (D553.1, D1141.1).
#[derive(Clone, Copy, Debug)]
enum Point {
    /// The outermost call from native code into script code.
    Entry,
    /// A marked function's trampoline outside every such call.
    Trampoline,
    /// A sleep of script code outside every such call.
    Sleep,
    /// The main thread between events.
    Idle,
    /// A call from a crate frame run from source into the program while no
    /// program frame is live but `main`'s.
    #[cfg(feature = "rust-import")]
    CrateCall,
}

impl Point {
    const fn name(self) -> &'static str {
        match self {
            Self::Entry => "an entry from native code",
            Self::Trampoline => "a trampoline",
            Self::Sleep => "a sleep",
            Self::Idle => "an idle main thread",
            #[cfg(feature = "rust-import")]
            Self::CrateCall => "a call from a crate frame into the program",
        }
    }
}

/// On the thread that owns the program, admit the generation offered last,
/// if one waits.
fn admit_waiting(point: Point) {
    if !(WAITING.load(std::sync::atomic::Ordering::Acquire) && owns()) {
        return;
    }
    let admit = {
        let mut inbox = lock(&INBOX);
        WAITING.store(false, std::sync::atomic::Ordering::Release);
        inbox.offered.take()
    };
    // In a memoizing framework, such as Freya, nothing calls the new
    // generation until something marks a scope dirty: an edit shows at the
    // next event or state change, not at once. Showing it at once needs a
    // framework API that marks every scope dirty and keeps its hooks, which
    // Freya doesn't have (`Runner::reload` resets hooks). D553.7 logs this
    // for a later revisit, such as an upstream proposal.
    if let Some(admit) = admit {
        // `RAWR_VERBOSE` says where each generation is admitted.
        if std::env::var_os("RAWR_VERBOSE").is_some_and(|value| !value.is_empty() && value != "0") {
            eprintln!("rawr runner: a generation is admitted at {}", point.name());
        }
        admit();
    }
}

/// The guard [`entry`] gives.
pub struct Entry(());

impl Drop for Entry {
    fn drop(&mut self) {
        DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
        outermost_ended();
    }
}

/// The script frames live on a thread past `main`'s own (D1141.1): how
/// many the program writes, each of a crate module run from source by its
/// function's name and arity, and of each frame, innermost last, whether
/// a crate module's writes it.
#[cfg(feature = "rust-import")]
struct Frames {
    program: usize,
    crates: Vec<(crate::ImmutableString, usize)>,
    kinds: Vec<bool>,
}

#[cfg(feature = "rust-import")]
thread_local! {
    /// This thread's live script frames past `main`'s own.
    static FRAMES: RefCell<Frames> = const {
        RefCell::new(Frames {
            program: 0,
            crates: Vec::new(),
            kinds: Vec::new(),
        })
    };
}

/// What a live crate frame's call lends of it, for an admission's census
/// (D1202.1): its bindings as the call site lent them (`Lent`), at the
/// call depth the frame runs at, and the frame's function's name.
#[cfg(all(feature = "rust-import", feature = "debugging"))]
struct CrateLent {
    level: usize,
    frame: crate::ImmutableString,
    lent: crate::eval::Lent,
}

#[cfg(all(feature = "rust-import", feature = "debugging"))]
thread_local! {
    /// The bindings each live crate frame on this thread lent the call it
    /// is in, innermost last.
    static CRATE_LENT: RefCell<Vec<CrateLent>> = const { RefCell::new(Vec::new()) };
}

/// Note what a call made at depth `level` was lent of its caller, when the
/// caller is a crate frame run from source (D1202.1).
#[cfg(all(feature = "rust-import", feature = "debugging"))]
pub(crate) fn lend_crate_frame(level: usize, lent: &crate::eval::Lent) {
    let frame = FRAMES.with_borrow(|frames| {
        (frames.kinds.last() == Some(&true))
            .then(|| frames.crates.last().map(|(name, _)| name.clone()))
            .flatten()
    });
    if let Some(frame) = frame {
        CRATE_LENT.with_borrow_mut(|lents| {
            lents.push(CrateLent {
                level,
                frame,
                lent: lent.clone(),
            });
        });
    }
}

/// Drop what [`lend_crate_frame`] noted for the call made at `level`,
/// once it returned.
#[cfg(all(feature = "rust-import", feature = "debugging"))]
pub(crate) fn unlend_crate_frame(level: usize) {
    CRATE_LENT.with_borrow_mut(|lents| {
        if lents.last().is_some_and(|lent| lent.level == level) {
            lents.pop();
        }
    });
}

/// Where a crate frame's value a census took is put back.
#[cfg(all(feature = "rust-import", feature = "debugging"))]
enum FramePlace {
    Local(std::ptr::NonNull<crate::Scope<'static>>, usize),
    This(std::ptr::NonNull<Dynamic>),
}

/// The values of the live crate frames on this thread, taken out of their
/// places for an admission's census, which walks each as a root
/// (D1202.1), and put back by [`FrameRoots::restore`] (D1202.2).
#[cfg(all(feature = "rust-import", feature = "debugging"))]
pub(crate) struct FrameRoots {
    places: Vec<(FramePlace, crate::ImmutableString, crate::ImmutableString)>,
    /// How many places the census can't reach: a binding a call holds by
    /// reference, or a live crate frame whose call lent it nothing.
    pub(crate) unreached: usize,
}

#[cfg(all(feature = "rust-import", feature = "debugging"))]
impl FrameRoots {
    /// The values each live crate frame's call lent: its locals and its
    /// receiver, except the one the call holds by reference.
    pub(crate) fn take() -> (Self, Vec<Dynamic>) {
        let live = FRAMES.with_borrow(|frames| frames.crates.len());
        let mut roots = Self {
            places: Vec::new(),
            unreached: 0,
        };
        let mut values = Vec::new();
        CRATE_LENT.with_borrow(|lents| {
            roots.unreached = live.saturating_sub(lents.len());
            for CrateLent { frame, lent, .. } in lents {
                let held = lent.held();
                if let Some(this) = lent.this() {
                    if held == Some(crate::eval::Held::This) {
                        roots.unreached += 1;
                    } else {
                        // SAFETY: the call site lent its most recent borrow
                        // of its receiver and uses it again only once the
                        // call returns; the census runs inside that call,
                        // on this thread (`Lent`).
                        let value = unsafe { &mut *this.as_ptr() };
                        values.push(std::mem::take(value));
                        roots.places.push((
                            FramePlace::This(this),
                            frame.clone(),
                            crate::ImmutableString::from("self"),
                        ));
                    }
                }
                let Some(pointer) = lent.scope() else {
                    roots.unreached += 1;
                    continue;
                };
                // SAFETY: as for the receiver, of the caller's scope.
                let scope = unsafe { &mut *pointer.as_ptr() };
                for index in 0..scope.len() {
                    let name = crate::ImmutableString::from(scope.get_entry_by_index(index).0);
                    let value = scope.get_mut_by_index(index);
                    if held == Some(crate::eval::Held::Local(std::ptr::from_ref(value))) {
                        roots.unreached += 1;
                        continue;
                    }
                    values.push(std::mem::take(value));
                    roots
                        .places
                        .push((FramePlace::Local(pointer, index), frame.clone(), name));
                }
            }
        });
        (roots, values)
    }

    /// The frame and the binding the value at `index` of [`Self::take`]'s
    /// values came from.
    pub(crate) fn named(&self, index: usize) -> Option<(&str, &str)> {
        self.places
            .get(index)
            .map(|(_, frame, local)| (frame.as_str(), local.as_str()))
    }

    /// Put each of `values`, the census's walk over, back where
    /// [`Self::take`] took it.
    pub(crate) fn restore(self, values: impl IntoIterator<Item = Dynamic>) {
        for ((place, ..), value) in self.places.into_iter().zip(values) {
            match place {
                // SAFETY: as in `take`, while the same call runs.
                FramePlace::Local(scope, index) => unsafe {
                    *(*scope.as_ptr()).get_mut_by_index(index) = value;
                },
                // SAFETY: as in `take`.
                FramePlace::This(this) => unsafe {
                    *this.as_ptr() = value;
                },
            }
        }
    }
}

/// A live script frame past `main`'s own, which ends as it drops
/// ([`frame`]), with the program's callables it was given as a crate
/// frame, which count as held while it lives (D1141.2).
#[cfg(feature = "rust-import")]
pub(crate) struct LiveFrame {
    crate_frame: bool,
    _kept: Vec<Arc<Held>>,
    _other: Option<Other>,
}

/// The frame of a call of `function` with `arguments`, made at call depth
/// `level`: `main`'s own frame, at depth 0, is none. A crate module's run
/// from source is no program frame, and is kept by its name for the checks
/// of an admission (D1141.1, D1141.2). A crate frame the program calls
/// holds the callables of the program it is given, as native code that
/// holds them does: each counts in [`kept`] while the frame lives, and in
/// [`held`] when `main`'s own frame gave it (D553.5).
#[cfg(feature = "rust-import")]
pub(crate) fn frame(
    function: &crate::ast::ScriptFuncDef,
    arguments: &[&mut Dynamic],
    level: usize,
) -> Option<LiveFrame> {
    if level == 0 {
        return None;
    }
    let (called_by_program, called_by_main, crate_call, outermost_crate) =
        FRAMES.with_borrow_mut(|frames| {
            let by_crate = frames.kinds.last() == Some(&true);
            let called = (
                !by_crate,
                // Whether this thread owns the program matters only for
                // a call `main`'s own frame makes.
                frames.kinds.is_empty() && owns(),
                // A call from a crate frame into the program while no
                // program frame is live but `main`'s (D1141.1).
                by_crate && !function.crate_frame && frames.program == 0,
                frames.kinds.is_empty() && function.crate_frame,
            );
            frames.kinds.push(function.crate_frame);
            if function.crate_frame {
                frames
                    .crates
                    .push((function.name.clone(), function.params.len()));
            } else {
                frames.program += 1;
            }
            called
        });
    if crate_call && outermost() {
        admit_offered(Point::CrateCall);
    }
    // Another thread's outermost crate frame runs in its own generation,
    // and one that outlives a save is a long-lived loop (D1141.4).
    let other = (outermost_crate && !owns()).then(|| Other::enter(&function.name));
    let held = arguments
        .iter()
        .filter(|_| function.crate_frame && called_by_program)
        .filter(|argument| argument.is::<item::Value>())
        .collect::<Vec<_>>();
    let program = if held.is_empty() { None } else { here() };
    let kept = match program {
        Some(program) => held
            .into_iter()
            .map(|argument| {
                let kept = keep(&argument.clone_cast::<item::Value>(), &program);
                // One `main`'s own frame gave is held as `main` gives it.
                if called_by_main {
                    crate::live::live().held.push(Arc::downgrade(&kept));
                }
                kept
            })
            .collect(),
        None => Vec::new(),
    };
    Some(LiveFrame {
        crate_frame: function.crate_frame,
        _kept: kept,
        _other: other,
    })
}

/// How many generations the owner thread admitted (D1141.4).
#[cfg(feature = "rust-import")]
static ADMITTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The outermost crate frames live on threads that don't own the program:
/// each by its number and its function's name, with how many generations
/// were admitted when it started.
#[cfg(feature = "rust-import")]
static OTHERS: Mutex<Vec<(u64, crate::ImmutableString, u64)>> = Mutex::new(Vec::new());

/// The next number [`Other`] takes.
#[cfg(feature = "rust-import")]
static OTHER_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// An outermost crate frame live on a thread that doesn't own the program,
/// held in [`OTHERS`] while it lives.
#[cfg(feature = "rust-import")]
struct Other(u64);

#[cfg(feature = "rust-import")]
impl Other {
    fn enter(name: &crate::ImmutableString) -> Self {
        let id = OTHER_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let started = ADMITTED.load(std::sync::atomic::Ordering::Acquire);
        lock(&OTHERS).push((id, name.clone(), started));
        Self(id)
    }
}

#[cfg(feature = "rust-import")]
impl Drop for Other {
    fn drop(&mut self) {
        lock(&OTHERS).retain(|(id, ..)| *id != self.0);
    }
}

/// Note that the owner thread admitted a generation (D1141.4).
#[cfg(feature = "rust-import")]
pub(crate) fn admitted() {
    ADMITTED.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// The function of a crate frame on another thread that started before the
/// generation admitted last and still runs: a loop that outlives a save,
/// which the program restarts for (D1141.4). One that started since
/// finishes in its own generation.
#[cfg(feature = "rust-import")]
pub(crate) fn outliving_other() -> Option<crate::ImmutableString> {
    let admitted = ADMITTED.load(std::sync::atomic::Ordering::Acquire);
    lock(&OTHERS)
        .iter()
        .find(|(_, _, started)| *started < admitted)
        .map(|(_, name, _)| name.clone())
}

#[cfg(feature = "rust-import")]
impl Drop for LiveFrame {
    fn drop(&mut self) {
        FRAMES.with_borrow_mut(|frames| {
            frames.kinds.pop();
            if self.crate_frame {
                frames.crates.pop();
            } else {
                frames.program = frames.program.saturating_sub(1);
            }
        });
    }
}

/// Whether every script frame live on this thread past `main`'s own is a
/// crate module's run from source (D1141.1): no program frame is live but
/// `main`'s.
#[cfg(feature = "rust-import")]
pub(crate) fn only_crate_frames() -> bool {
    FRAMES.with_borrow(|frames| frames.program == 0)
}

/// Each crate module's function run from source whose frame is live on
/// this thread, by its name and arity (D1141.2).
#[cfg(feature = "rust-import")]
pub(crate) fn crate_frames() -> Vec<(crate::ImmutableString, usize)> {
    FRAMES.with_borrow(|frames| frames.crates.clone())
}

/// Whether this thread is outside every call from native code into script
/// code: a marked `main`'s own frame runs here.
#[must_use]
pub fn outermost() -> bool {
    DEPTH.with(Cell::get) == 0
}

/// How a host waits out a sleep ([`on_sleep`]).
type Sleep = Rc<dyn Fn(std::time::Duration)>;

thread_local! {
    /// How this thread waits out a sleep, when its host said ([`on_sleep`]).
    static SLEEP: RefCell<Option<Sleep>> = const { RefCell::new(None) };
}

/// Wait out a `std::thread::sleep` of script code on this thread.
///
/// Outside every call from native code into script code, as a `main` that
/// loops in script code is, a sleep is a point where the program waits on
/// nothing of its own: it admits the generation [`offer`]ed last there, as
/// an outermost entry does, so such a loop takes each reload at its next
/// sleep. The thread then waits as its host said with [`on_sleep`], or as
/// [`wait`] waits.
pub fn sleep(duration: std::time::Duration) {
    if outermost() {
        admit_offered(Point::Sleep);
    }
    match SLEEP.with_borrow(Clone::clone) {
        Some(sleep) => sleep(duration),
        None => wait(duration),
    }
}

/// Wait out each sleep of script code on this thread with `sleep`, as a
/// page does that hands its event loop the time.
pub fn on_sleep(sleep: impl Fn(std::time::Duration) + 'static) {
    SLEEP.set(Some(Rc::new(sleep)));
}

/// Wait out `duration` on this thread, as std's sleep does.
#[cfg(not(target_arch = "wasm32"))]
pub fn wait(duration: std::time::Duration) {
    std::thread::sleep(duration);
}

/// Wait out `duration` on this thread. wasm32 has no sleep of its own: it
/// waits on the clock.
#[cfg(target_arch = "wasm32")]
pub fn wait(duration: std::time::Duration) {
    let until = crate::Instant::now() + duration;
    while crate::Instant::now() < until {
        std::hint::spin_loop();
    }
}

/// A callable native code holds, by its function and the program that
/// made it. One a marked `main`'s own frame gave is listed as held too:
/// `main` never runs again to make another, so a generation it can't run
/// in restarts the program (D553.5).
pub struct Held {
    function: item::Value,
    program: Program,
}

/// Each callable a marked `main`'s own frame gave native code that native
/// code still holds, with the program that made it.
pub fn held() -> Vec<(item::Value, Program)> {
    let held = crate::live::live().held.alive();
    held.iter()
        .map(|held| (held.function.clone(), held.program.clone()))
        .collect()
}

/// `function` of `program` as a callable native code holds, among the
/// live callables a reload checks while it is held (#1746).
fn keep(function: &item::Value, program: &Program) -> Arc<Held> {
    let kept = Arc::new(Held {
        function: function.bind(Vec::new()),
        program: program.clone(),
    });
    crate::live::live().kept.push(Arc::downgrade(&kept));
    kept
}

/// Each callable native code holds, with the program that made it.
pub fn kept() -> Vec<(item::Value, Program)> {
    let kept = crate::live::live().kept.alive();
    kept.iter()
        .map(|kept| (kept.function.clone(), kept.program.clone()))
        .collect()
}

/// The program the process runs, for script values native code holds
/// (`rawr_runtime::Value`'s `Clone` and `Debug`) on any thread: the shared program
/// of the generation the island installed last, which threads that don't
/// own the program call into.
fn published() -> Option<Program> {
    #[cfg(feature = "rust-import")]
    {
        crate::island::published()
    }
    #[cfg(not(feature = "rust-import"))]
    {
        None
    }
}

/// The program script code runs in on this thread: the generation current
/// here, and else the one the process published.
pub(crate) fn current_program() -> Option<Program> {
    with_host(|host| host.share()).flatten().or_else(published)
}

/// A copy of `value` by its script type's own `Clone` (review 8).
pub(crate) fn clone_value(value: &Dynamic) -> Option<RawrResultOf<Dynamic>> {
    published()?.clone_value(value)
}

/// A script closure native code calls (D513.7 b): `F: FnOnce() -> R` takes
/// one, as `spawn_blocking` does. Each call runs the closure with what it
/// captured, in an evaluation of its own on the calling thread (D490). The
/// imported values a closure captured live on the owner thread, so a call
/// on another thread can't reach them.
///
/// A call from native code is an entry (D553.1): the outermost one admits
/// a newer generation, and the closure runs there when it rebinds by its
/// stable identity. Otherwise it runs in the generation that made it.
#[derive(Clone)]
pub struct Callable {
    function: item::Value,
    program: Program,
    /// What the reload's live callables hold it by (`live`), as
    /// kept, and as held too when a marked `main`'s own frame made it.
    _kept: Arc<Held>,
}

impl std::fmt::Debug for Callable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Callable")
    }
}

impl Callable {
    /// The script closure `function` holds, on the owner thread.
    pub fn new(function: Dynamic) -> RawrResultOf<Self> {
        let actual = function.type_name();
        let function = function
            .try_cast_result::<item::Value>()
            .map_err(|_| failure(format!("expected a closure, found `{actual}`")))?;
        let program =
            here().ok_or_else(|| failure("rawr: no program runs closures on this thread"))?;
        let kept = keep(&function, &program);
        if outermost() {
            crate::live::live().held.push(Arc::downgrade(&kept));
        }
        Ok(Self {
            function,
            program,
            _kept: kept,
        })
    }

    /// The function `function` of `program`, as native code calls it
    /// through a proxy (D594).
    pub(crate) fn of_item(function: item::Value, program: Program) -> Self {
        let kept = keep(&function, &program);
        Self {
            function,
            program,
            _kept: kept,
        }
    }

    /// The program this call runs in: the generation current on this
    /// thread when the closure rebinds there, and else the one that made it.
    fn program(&self) -> Program {
        match with_host(|host| host.share()).flatten() {
            Some(current)
                if !std::ptr::addr_eq(Arc::as_ptr(&current), Arc::as_ptr(&self.program))
                    && current.rebinds(&self.function, self.program.as_ref()) =>
            {
                current
            }
            _ => self.program.clone(),
        }
    }

    /// Call the closure with `arguments`.
    pub fn call(&self, arguments: &mut [Dynamic]) -> RawrResultOf<Dynamic> {
        let _entry = entry();
        self.program().invoke(&self.function, arguments)
    }

    /// Call the closure with `arguments`, where each index in `mutable` is
    /// an argument it takes `&mut` (D594). A function changes its first
    /// `&mut` parameter in place and gives the others back after its value,
    /// as `[value, ..copied]`; a method or an associated function gives back
    /// all but its receiver, and a closure all of them
    /// (`resolve::lower_nominal::copied_parameters`). Each given back is
    /// stored in its argument's place, so the caller finds every `&mut`
    /// argument where it lent it.
    pub fn call_places(
        &self,
        arguments: &mut [Dynamic],
        mutable: &[usize],
    ) -> RawrResultOf<Dynamic> {
        let _entry = entry();
        let program = self.program();
        self.invoke_places(&program, arguments, mutable)
    }

    /// [`Callable::call_places`] in `program`, the generation the caller
    /// entered and found the function in (`crossing::Member`).
    pub(crate) fn call_places_in(
        &self,
        program: &Program,
        arguments: &mut [Dynamic],
        mutable: &[usize],
    ) -> RawrResultOf<Dynamic> {
        self.invoke_places(program, arguments, mutable)
    }

    /// Validate erased inputs and invoke mutable places in one selected
    /// program generation. Validation and reconciliation cannot rebind the call.
    pub fn call_places_checked(
        &self,
        arguments: &mut [Dynamic],
        mutable: &[usize],
        witnesses: &[Option<crate::host::runtime::Witness>],
    ) -> RawrResultOf<Dynamic> {
        let _entry = entry();
        let program = self.program();
        Self::validate_arguments(&program, arguments, witnesses)?;
        self.invoke_places(&program, arguments, mutable)
    }

    fn invoke_places(
        &self,
        program: &Program,
        arguments: &mut [Dynamic],
        mutable: &[usize],
    ) -> RawrResultOf<Dynamic> {
        let result = program.invoke(&self.function, arguments)?;
        let copied = match self.function.kind() {
            item::Kind::Function
                if self.function.captures().is_empty()
                    && !self.function.key().name().contains("{closure#") =>
            {
                mutable.get(1..).unwrap_or_default()
            }
            item::Kind::Method => mutable
                .iter()
                .position(|index| *index != 0)
                .map_or(&[][..], |at| &mutable[at..]),
            _ => mutable,
        };
        if copied.is_empty() {
            return Ok(result);
        }
        let actual = result.type_name();
        let returned = result
            .into_array()
            .ok()
            .filter(|returned| returned.len() == copied.len() + 1)
            .ok_or_else(|| {
                failure(format!(
                    "rawr: a function native code called gave back `{actual}`, not its `&mut` arguments"
                ))
            })?;
        let mut returned = returned.into_iter();
        let result = returned.next().unwrap_or(Dynamic::UNIT);
        for (index, value) in copied.iter().zip(returned) {
            if let Some(place) = arguments.get_mut(*index) {
                // Native references carry direct authority. Their completed
                // stores already happened, including on an earlier error.
                if crate::place::get(place).is_none() {
                    *place = value;
                }
            }
        }
        Ok(result)
    }

    /// Call the closure with `arguments`, each first checked against the
    /// witness of the closure's parameter at its place: native code that
    /// gives a closure a value of another type is refused (review 2).
    pub fn call_checked(
        &self,
        arguments: &mut [Dynamic],
        witnesses: &[Option<crate::host::runtime::Witness>],
    ) -> RawrResultOf<Dynamic> {
        let _entry = entry();
        let program = self.program();
        Self::validate_arguments(&program, arguments, witnesses)?;
        program.invoke(&self.function, arguments)
    }

    fn validate_arguments(
        program: &Program,
        arguments: &[Dynamic],
        witnesses: &[Option<crate::host::runtime::Witness>],
    ) -> RawrResultOf<()> {
        for (index, (argument, witness)) in arguments.iter().zip(witnesses).enumerate() {
            if let Some(witness) = witness {
                program.validate(witness, argument).map_err(|reason| {
                    failure(format!(
                        "rawr: native code gave a closure's argument {index} a value that is not its type: {reason}"
                    ))
                })?;
            }
        }
        Ok(())
    }
}

/// Work for the owner thread.
pub struct Job(Work);

impl Job {
    fn new(work: impl FnOnce() + Send + 'static) -> Self {
        Self(Box::new(work))
    }

    /// Run it, on the owner thread.
    pub fn run(self) {
        (self.0)();
    }
}

#[allow(clippy::type_complexity)]
static FORWARD: OnceLock<Box<dyn Fn(Job) + Send + Sync>> = OnceLock::new();

/// Whether the [`INBOX`] ever had a waker: [`drive`] only ever sets it, so
/// a thread asks this without the lock.
static DRIVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// Whether this thread is inside the runtime entry's poll (D527).
    static ENTERED: Cell<bool> = const { Cell::new(false) };
}

/// Make the owner the thread that polls with `waker`, as the runtime entry
/// does each time it polls the program's `main`: jobs from other threads
/// queue for [`drain`] and wake it (D527).
pub fn drive(waker: &Waker) {
    lock(&INBOX).waker = Some(waker.clone());
    DRIVEN.store(true, std::sync::atomic::Ordering::Release);
}

/// Run every job queued for the owner, in order, on this, the owner thread.
pub fn drain() {
    loop {
        let job = lock(&INBOX).jobs.pop_front();
        match job {
            Some(job) => job.run(),
            None => break,
        }
    }
}

/// This thread is inside the runtime entry's poll until the guard drops: a
/// native function that returns a future runs at once, in the runtime's
/// context, as Rust calls it (D527).
#[must_use]
pub fn enter() -> Entered {
    Entered(ENTERED.with(|entered| entered.replace(true)))
}

/// The guard [`enter`] gives.
pub struct Entered(bool);

impl Drop for Entered {
    fn drop(&mut self) {
        ENTERED.with(|entered| entered.set(self.0));
    }
}

/// Whether this thread runs inside the runtime entry's poll (D527).
#[must_use]
pub fn entered() -> bool {
    ENTERED.with(Cell::get)
}

/// Make this thread the owner that runs async steps in `host`, from now on.
pub fn serve(host: Rc<dyn Host>) {
    HOST.with(|slot| *slot.borrow_mut() = Some(host));
}

/// Where a step polled on another thread goes: `forward` hands it to the
/// owner thread, which [`Job::run`]s it. Set once.
pub fn forward(forward: impl Fn(Job) + Send + Sync + 'static) {
    let _ = FORWARD.set(Box::new(forward));
}

/// Run `work` on the owner thread: here when this is it, and else as a
/// [`Job`] it runs next. A native value that leaves its slot for a future
/// goes back this way when the future ends on another thread (D513.6).
pub fn on_owner(work: impl FnOnce() + Send + 'static) {
    if owns() {
        work();
    } else {
        send(Job::new(work));
    }
}

/// Whether an owner thread runs the steps other threads send it: the
/// runtime entry's poll drains them (D527), or a forward hands them on.
fn served() -> bool {
    if DRIVEN.load(std::sync::atomic::Ordering::Acquire) {
        return true;
    }
    FORWARD.get().is_some()
}

thread_local! {
    /// The program of the step running on this thread, which no owner
    /// serves: the futures and closures the step makes are its program's.
    static RUNNING: RefCell<Option<Program>> = const { RefCell::new(None) };
}

/// A step running in its program on a thread no owner serves, till it
/// drops.
struct Running(Option<Program>);

impl Running {
    fn enter(program: &Program) -> Self {
        Self(RUNNING.with(|running| running.replace(Some(program.clone()))))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let outer = self.0.take();
        RUNNING.with(|running| *running.borrow_mut() = outer);
    }
}

/// The program this thread's async bodies run in, as any thread may call
/// it: the step's running here, else the generation current here, else the
/// one the process published.
fn here() -> Option<Program> {
    if let Some(program) = RUNNING.with(|running| running.borrow().clone()) {
        return Some(program);
    }
    current_program()
}

/// Whether this thread runs async steps.
#[must_use]
pub fn owns() -> bool {
    HOST.with(|slot| slot.borrow().is_some())
}

fn with_host<T>(work: impl FnOnce(&dyn Host) -> T) -> Option<T> {
    let host = HOST.with(|slot| slot.borrow().clone())?;
    Some(work(host.as_ref()))
}

/// `value`'s `Debug` text through the program it belongs to (review 8).
pub(crate) fn debug(value: &Dynamic) -> Option<String> {
    published()?.debug(value)
}

/// `lhs == rhs` by their script type's `PartialEq`, through the program
/// they belong to.
pub(crate) fn equal(lhs: &Dynamic, rhs: &Dynamic) -> Option<RawrResultOf<bool>> {
    published()?.equal(lhs, rhs)
}

/// `lhs`'s `partial_cmp` of `rhs`, or with `total` its `cmp`, by their
/// script type's `PartialOrd` or `Ord`, through the program they belong to.
pub(crate) fn compare(
    lhs: &Dynamic,
    rhs: &Dynamic,
    total: bool,
) -> Option<RawrResultOf<Option<std::cmp::Ordering>>> {
    published()?.compare(lhs, rhs, total)
}

/// Whether `value` is of the script type the runner names by `path`,
/// through the program it belongs to.
pub(crate) fn is_of(value: &Dynamic, path: &str) -> bool {
    published().is_some_and(|program| program.is_of(value, path))
}

/// `value`'s text by its script type's own `Display`, through the program
/// it belongs to.
pub(crate) fn display(value: &Dynamic) -> Option<RawrResultOf<String>> {
    published()?.display(value)
}

fn send(job: Job) {
    if DRIVEN.load(std::sync::atomic::Ordering::Acquire) {
        let waker = {
            let mut inbox = lock(&INBOX);
            inbox.jobs.push_back(job);
            inbox.waker.clone()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        return;
    }
    match FORWARD.get() {
        Some(forward) => forward(job),
        // No owner serves this process: the job runs where it is, and
        // fails there when it needs the program.
        None => job.run(),
    }
}

#[cfg(test)]
mod tests;
