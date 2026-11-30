//! A second update trait of the same name, which takes the time too, as
//! iced's `application::timed::UpdateFn`.

/// Updates a state with a message at a time.
pub trait UpdateFn<State, Message> {
    /// Applies `message` to `state` at `now`.
    fn update(&self, state: &mut State, message: Message, now: u64);
}

impl<T, State, Message> UpdateFn<State, Message> for T
where
    T: Fn(&mut State, Message, u64),
{
    fn update(&self, state: &mut State, message: Message, now: u64) {
        self(state, message, now);
    }
}
