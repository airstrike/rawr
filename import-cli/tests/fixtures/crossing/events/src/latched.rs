//! A crate's private enum that a native type holds in its field and the
//! crate's generic code sends through a native channel: native code
//! holds it, so it keeps its wrapper, and the generic code's channel of
//! it is refused at check, naming the native type that holds it
//! (D1143.1).

use parts::channel;

/// What a latch is set to.
#[derive(Debug)]
enum Latch {
    Up(i64),
}

/// A latch native code holds.
pub struct Latched {
    latch: Latch,
}

/// A latch set to `at`.
pub fn latched(at: i64) -> Latched {
    Latched {
        latch: Latch::Up(at),
    }
}

/// How many messages `program` has, plus what `latched` is set to, read
/// back through a channel of latches. The program is made by `Default`,
/// so this runs from source (D1137.3).
pub fn relatched<P: crate::steered::Steering + Default>(latched: Latched) -> i64 {
    let messages = P::default().messages();
    let (mut sender, mut receiver) = channel::unbounded::<Latch>();
    let _ = sender.start_send(latched.latch);
    match receiver.try_next() {
        Some(Latch::Up(at)) => messages.len() as i64 + at,
        None => 0,
    }
}
