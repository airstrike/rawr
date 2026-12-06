//! An unbounded channel, as futures-channel's `mpsc::unbounded`: native
//! generic storage that holds what it is sent until it is read, and
//! drops what it holds when its receiver goes. A payload sent once the
//! receiver is gone is dropped by `start_send`, as futures's is.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// What both ends share.
struct Shared<T> {
    queue: VecDeque<T>,
    open: bool,
}

/// The sending end, as futures's `UnboundedSender<T>`.
pub struct UnboundedSender<T> {
    shared: Rc<RefCell<Shared<T>>>,
}

/// The receiving end, as futures's `UnboundedReceiver<T>`.
pub struct UnboundedReceiver<T> {
    shared: Rc<RefCell<Shared<T>>>,
}

/// A send to a channel whose receiver is gone, as futures's `SendError`.
#[derive(Debug)]
pub struct SendError;

/// A new channel's two ends.
pub fn unbounded<T>() -> (UnboundedSender<T>, UnboundedReceiver<T>) {
    let shared = Rc::new(RefCell::new(Shared {
        queue: VecDeque::new(),
        open: true,
    }));
    (
        UnboundedSender {
            shared: shared.clone(),
        },
        UnboundedReceiver { shared },
    )
}

impl<T> UnboundedSender<T> {
    /// Queues `message`, or drops it when the receiver is gone.
    pub fn start_send(&mut self, message: T) -> Result<(), SendError> {
        let mut shared = self.shared.borrow_mut();
        if !shared.open {
            return Err(SendError);
        }
        shared.queue.push_back(message);
        Ok(())
    }
}

impl<T> UnboundedReceiver<T> {
    /// The oldest message queued, if any.
    pub fn try_next(&mut self) -> Option<T> {
        self.shared.borrow_mut().queue.pop_front()
    }
}

impl<T> Drop for UnboundedReceiver<T> {
    fn drop(&mut self) {
        let mut shared = self.shared.borrow_mut();
        shared.open = false;
        shared.queue.clear();
    }
}

/// A value whose drops are counted, as a payload's native field that
/// must be dropped exactly once.
pub struct Noted {
    value: i64,
}

/// How many [`Noted`]s were dropped.
static DROPPED: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

impl Noted {
    /// A value of `value`.
    pub fn new(value: i64) -> Self {
        Noted { value }
    }

    /// Its value.
    pub fn value(&self) -> i64 {
        self.value
    }
}

impl std::fmt::Debug for Noted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Noted({})", self.value)
    }
}

impl Drop for Noted {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// How many [`Noted`]s were dropped so far.
pub fn dropped() -> i64 {
    DROPPED.load(std::sync::atomic::Ordering::SeqCst)
}
