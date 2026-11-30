//! A crate's generic type whose bound and field name a pinned boxed
//! object through an alias, as iced_futures's `subscription::Runner<I, F,
//! S, T>` has `F: FnOnce(&I, EventStream) -> S`, where `EventStream` is
//! futures's `BoxStream<'static, Event>`. Run from source at the program's
//! types, it holds the native pin and hands it on, never looking inside.

use parts::tally::PinnedSource;

/// What a runner's work reads, as iced_futures's `EventStream`.
pub type Feed = PinnedSource<'static, i64>;

/// The same feed written out, as futures-util's `stream` module names
/// `Pin<Box<dyn Stream<Item = T> + Send + 'a>>` itself.
pub type Written = core::pin::Pin<Box<dyn parts::tally::Source<Item = i64> + Send>>;

/// Data and the work that reads it with a feed, as iced_futures's
/// `Runner`.
pub struct Runner<I, F>
where
    F: FnOnce(&I, Written) -> i64,
{
    data: I,
    spawn: F,
}

/// The feed before a runner reads it, as iced_winit's private `Control`
/// holds native values: only `fed`'s body, run from source, builds and
/// reads one, so it runs from source with it (D1143).
struct Kept {
    feed: Written,
}

/// How many `messages` there are, plus the sum of a feed up to `end`.
pub fn fed<M>(messages: Vec<M>, end: i64) -> i64 {
    let kept = Kept {
        feed: parts::tally::counting(end),
    };
    let runner = Runner {
        data: messages,
        spawn: |messages: &Vec<M>, feed: Feed| messages.len() as i64 + parts::tally::drained(feed),
    };
    (runner.spawn)(&runner.data, kept.feed)
}
