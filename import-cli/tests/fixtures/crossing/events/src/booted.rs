//! A program a crate's generic function builds in its own body, as iced's
//! `application` declares `struct Instance` and its `impl Program` there,
//! then hands to a generic `run`, as iced's `shell::run` takes it.

/// What a booted program is, as iced's `Program`.
pub trait Program {
    /// What runs its work.
    type Executor: Default + std::fmt::Debug;

    /// Its title.
    fn title(&self) -> String;
}

/// What runs a program's work, as iced re-exports iced_futures's
/// `backend::default::Executor`: a type of another crate, which the block's
/// impl below names through this crate's extern prelude.
pub use parts::Pool;

/// `title`'s program at the program's `Message`, run with `messages` of it,
/// as iced's `application` builds its program at the program's message.
pub fn booted<Message>(title: &str, messages: Vec<Message>) -> String {
    use std::marker::PhantomData;

    struct Instance<Message> {
        title: String,
        messages: Vec<Message>,
        _message: PhantomData<Message>,
    }

    impl<Message> Program for Instance<Message> {
        type Executor = parts::Pool;

        fn title(&self) -> String {
            format!("{} {}", self.title, self.messages.len())
        }
    }

    run(Instance {
        title: title.into(),
        messages,
        _message: PhantomData,
    })
}

/// `program`'s title on its executor.
fn run<P: Program>(program: P) -> String {
    format!("{} on {:?}", program.title(), P::Executor::default())
}
