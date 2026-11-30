//! Places, as iced_core's `widget::tree` diffs a widget's children: generic
//! code that `events`' generic code calls through `events`' re-export of
//! this module, as iced_widget's `crate::core::widget::tree`.

/// Each of `items` after its place, as `tree::diff_children` walks any
/// widget's slice.
pub fn tallied<T: std::fmt::Display>(items: &[T]) -> String {
    items
        .iter()
        .enumerate()
        .map(|(at, item)| format!("{at}:{item}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A pinned boxed iterator, as futures-core's `BoxStream` is a
/// `Pin<Box<dyn Stream + Send>>` that futures-util's `stream` re-exports.
/// rawr refuses it in a crate's signature.
pub type Pinned<'a, T> = core::pin::Pin<Box<dyn Iterator<Item = T> + Send + 'a>>;

/// [`Pinned`] without `Send`, as futures-core's `LocalBoxStream`.
pub type LocalPinned<'a, T> = core::pin::Pin<Box<dyn Iterator<Item = T> + 'a>>;
