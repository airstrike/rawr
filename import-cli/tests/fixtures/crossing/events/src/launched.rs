//! A generic entry point that runs from source and hands the state's
//! `Default`, the program's `update` and its `view` to a native generic
//! builder, as iced's `run` hands `State::default`, `update` and `view` to
//! its `application`: `update` is taken through `UpdateFn`, which has an
//! impl for `()` beside the one for every `Fn`.

use std::fmt::Debug;

use crate::{Column, Element, UpdateFn};

/// The application of the state's default, `update` and `view`, run.
pub fn launch<State, Message>(
    update: impl UpdateFn<State, Message> + 'static,
    view: impl Fn(&State) -> Column<'static, Message> + 'static,
) where
    State: Default + 'static,
    Message: Debug + Clone + 'static,
{
    booted(State::default, update, view);
}

/// The application of the state `boot` makes, `update` and `view`, as
/// iced's `application(boot, update, view)`: each event presses the
/// view's widget and updates the state with its message.
pub fn booted<State, Message>(
    boot: impl Fn() -> State + 'static,
    update: impl UpdateFn<State, Message> + 'static,
    view: impl Fn(&State) -> Column<'static, Message> + 'static,
) where
    State: 'static,
    Message: Debug + Clone + 'static,
{
    let mut state = boot();
    for event in 1..=2 {
        let widget = view(&state);
        println!("{event} view {}", widget.label());
        if let Some(message) = widget.press() {
            println!("{event} message {message:?}");
            let _task = update.update(&mut state, message);
        }
    }
    println!("last view {}", view(&state).label());
}
