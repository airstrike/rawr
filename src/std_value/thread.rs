//! `std::thread::spawn` and its `JoinHandle<T>`, `thread::scope` and its
//! `Scope` and `ScopedJoinHandle<T>`, and `std::sync::mpsc`'s `channel`,
//! `sync_channel`, `Sender<T>`, `SyncSender<T>` and `Receiver<T>`. Each
//! spawned closure runs on a thread of its own, in parallel with the others
//! (`eval::threads`), and a channel is std's own, carrying rawr's values.
//! Which methods each type has is std's (`std_method`), and so are the
//! errors a receive gives (`std_facade::sync`); how rawr runs each is here.
//!
//! A closure `spawn` takes must be `Send`, as std's bound says: one that
//! captures what rawr knows isn't `Send`, as an `Rc`, is rustc's E0277. A
//! scoped thread may borrow what outlives its scope, which joins it.

use crate::Dynamic;

/// A channel's receiving half, std's own, which one thread at a time
/// receives from.
#[derive(Clone)]
pub(crate) struct Receiver(
    pub(crate) crate::Shared<std::sync::Mutex<std::sync::mpsc::Receiver<Dynamic>>>,
);

impl Receiver {
    /// A channel's receiving half, which one thread at a time receives from.
    pub(crate) fn new(receiver: std::sync::mpsc::Receiver<Dynamic>) -> Self {
        Self(crate::Shared::new(std::sync::Mutex::new(receiver)))
    }

    /// The channel's receiving half, shared with every copy of this one.
    pub(crate) const fn channel(
        &self,
    ) -> &crate::Shared<std::sync::Mutex<std::sync::mpsc::Receiver<Dynamic>>> {
        &self.0
    }

    /// Each value the channel receives, waiting for the next, while a
    /// sender is left: what `Receiver::iter` gives, as a `for` walks it.
    pub(crate) fn values(value: Dynamic) -> Box<dyn Iterator<Item = Dynamic>> {
        let Some(receiver) = value.read_lock::<Self>().map(|receiver| receiver.0.clone()) else {
            return Box::new(std::iter::empty());
        };
        Box::new(std::iter::from_fn(move || {
            receiver
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv()
                .ok()
        }))
    }
}
