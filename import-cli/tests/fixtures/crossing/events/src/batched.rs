//! A crate's generic code that merges pinned boxed sources, as iced's
//! `Task::batch` pushes each task's `BoxStream<Action<T>>` into futures's
//! `SelectAll::new()`: run from source at the program's message, the
//! merged collection's `St` is `Pin<Box<dyn Source<Item = M> + Send>>`
//! (D1142.4).

use parts::merged::{self, Merged, SourceExt};
use parts::tally::PinnedSource;

/// Each group's messages and the state's default, taken in turn from
/// one source per group, and how many groups there were.
pub fn batched<M>(groups: Vec<Vec<M>>) -> (usize, Vec<M>)
where
    M: Default + Send + 'static,
{
    let mut select_all = Merged::new();
    let mut units = 0;
    for group in groups {
        let source: PinnedSource<'static, M> = merged::listed(group);
        select_all.push(source);
        units += 1;
    }
    select_all.push(merged::listed(vec![M::default()]));
    (units, merged::collected(merged::boxed(select_all)))
}

/// `first`'s messages, then `second`'s, then the state's default, as
/// iced's `Task::chain` chains its tasks' `BoxStream`s through
/// futures-util's `StreamExt::chain`, a blanket extension trait's method
/// on a native trait object.
pub fn chained<M>(first: Vec<M>, second: Vec<M>) -> Vec<M>
where
    M: Default + Send + 'static,
{
    let first: PinnedSource<'static, M> = merged::listed(first);
    let second: PinnedSource<'static, M> = merged::listed(second);
    let mut messages = merged::collected(merged::boxed(first.chain(second)));
    messages.push(M::default());
    messages
}

/// What [`held`] gathers into, as iced's `Instance` holds its state.
pub struct Held<M> {
    /// The messages gathered so far.
    pub messages: Vec<M>,
}

/// Appends `more` to `messages`.
fn appended<M>(messages: &mut Vec<M>, more: Vec<M>) {
    messages.extend(more);
}

/// `items` gathered through a mutable borrow of a local's field, then the
/// state's default, as iced's `Instance::update` lends
/// `&mut self.state`.
pub fn held<M>(items: Vec<M>) -> Vec<M>
where
    M: Default + Send + 'static,
{
    let mut held = Held {
        messages: Vec::new(),
    };
    appended(&mut held.messages, merged::collected(merged::listed(items)));
    held.messages.push(M::default());
    held.messages
}
