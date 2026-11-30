//! An update trait with a blanket impl over closures, as iced's
//! `application::UpdateFn`, which the root's `reduce` names by its path as
//! `iced::run` does. `timed` declares a trait of the same name, as iced's
//! `application::timed` does.

pub mod timed;

/// Updates a state with a message.
pub trait UpdateFn<State, Message> {
    /// Applies `message` to `state`.
    fn update(&self, state: &mut State, message: Message);
}

impl<T, State, Message> UpdateFn<State, Message> for T
where
    T: Fn(&mut State, Message),
{
    fn update(&self, state: &mut State, message: Message) {
        self(state, message);
    }
}

/// Makes a state with `boot` and applies each message, as iced's
/// `application::application`, which iced's root re-exports beside the
/// module of the same name. Its state's `Default` runs it from source too,
/// with the trait.
pub fn updated<State, Message>(
    boot: impl Fn() -> State,
    update: impl UpdateFn<State, Message>,
    messages: Vec<Message>,
) -> State
where
    State: Default,
{
    let mut state = boot();
    for message in messages {
        update.update(&mut state, message);
    }
    state
}
