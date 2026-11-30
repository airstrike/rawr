//! A crate's generic fn that boxes and pins a private async fn's future as
//! `Pin<Box<dyn Future<Output = ()>>>`, holds it in its body's own struct
//! beside a `Context` of a native waker, and polls it by hand from a native
//! event loop's callbacks, as iced_winit's `run` polls `run_instance` from
//! its `Runner`. Run from source at the program's type, the future is
//! rawr's own (D1142.6).

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use parts::channel::{self, UnboundedReceiver, UnboundedSender};
use parts::looping::{self, task};

/// A program that takes events, as iced's `Program` takes messages.
pub trait Program {
    /// What it makes of `event`.
    fn update(&mut self, event: i64) -> String;
}

/// Runs a program made by `Default` for `events` events, whose instance
/// stops at the event `stop`: each line it made, how many polls ran, whether
/// it ended, and how many holders the log has once the runner is dropped.
pub fn run<P: Program + Default + 'static>(events: i64, stop: i64) -> String {
    let log = Rc::new(RefCell::new(Vec::new()));
    let (sender, receiver) = channel::unbounded();
    let instance: std::pin::Pin<Box<dyn Future<Output = ()>>> =
        Box::pin(run_instance::<P>(P::default(), receiver, stop, log.clone()));
    let context = task::Context::from_waker(task::noop_waker_ref());

    struct Runner {
        instance: std::pin::Pin<Box<dyn Future<Output = ()>>>,
        context: task::Context<'static>,
        sender: UnboundedSender<i64>,
        polls: i64,
        done: bool,
    }

    impl Runner {
        fn process_event(&mut self, event: i64) {
            if self.done {
                return;
            }
            self.sender.start_send(event).expect("Send event");
            self.polls += 1;
            if let task::Poll::Ready(()) = self.instance.as_mut().poll(&mut self.context) {
                self.done = true;
            }
        }
    }

    let mut runner = Runner {
        instance,
        context,
        sender,
        polls: 0,
        done: false,
    };
    looping::run(events, |event| runner.process_event(event));
    let (polls, done) = (runner.polls, runner.done);
    drop(runner);
    log.borrow_mut().push(format!(
        "polls {polls}, done {done}, held {}",
        Rc::strong_count(&log)
    ));
    let lines = log.borrow().join(", ");
    lines
}

/// Each event the program makes a line of, until the event `stop`, as
/// iced_winit's `run_instance` awaits its events.
async fn run_instance<P: Program>(
    mut program: P,
    mut receiver: UnboundedReceiver<i64>,
    stop: i64,
    log: Rc<RefCell<Vec<String>>>,
) {
    loop {
        let event = std::future::poll_fn(|_| match receiver.try_next() {
            Some(event) => task::Poll::Ready(event),
            None => task::Poll::Pending,
        })
        .await;
        if event == stop {
            log.borrow_mut().push(format!("stop {event}"));
            return;
        }
        let line = program.update(event);
        log.borrow_mut().push(line);
    }
}
