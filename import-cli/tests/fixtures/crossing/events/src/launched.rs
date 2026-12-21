//! A generic entry point that runs from source and hands the state's
//! `Default`, the program's `update` and its `view` to a native generic
//! builder, as iced's `run` hands `State::default`, `update` and `view` to
//! its `application`: `update` is taken through `UpdateFn`, which has an
//! impl for `()` beside the one for every `Fn`.

use std::fmt::Debug;

use crate::{Element, UpdateFn, ViewFn};

/// The application of the state's default, `update` and `view`, run.
pub fn launch<State, Message, Theme, Renderer>(
    update: impl UpdateFn<State, Message> + 'static,
    view: impl for<'a> ViewFn<'a, State, Message, Theme, Renderer> + 'static,
) where
    State: Default + 'static,
    Message: Debug + Send + Clone + 'static,
    Theme: Default + 'static,
    Renderer: 'static,
{
    booted(State::default, update, view);
}

/// The application of the state `boot` makes, `update` and `view`, as
/// iced's `application(boot, update, view)`: each event presses the
/// view's widget and updates the state with its message.
pub fn booted<State, Message, Theme, Renderer>(
    boot: impl Fn() -> State + 'static,
    update: impl UpdateFn<State, Message> + 'static,
    view: impl for<'a> ViewFn<'a, State, Message, Theme, Renderer> + 'static,
) where
    State: 'static,
    Message: Send + Debug + Clone + 'static,
    Theme: Default + 'static,
    Renderer: 'static,
{
    let mut state = boot();
    for event in 1..=2 {
        let pressed = {
            let widget = view.view(&state);
            println!("{event} view {}", widget.label());
            widget.press()
        };
        if let Some(message) = pressed {
            println!("{event} message {message:?}");
            let _task = update.update(&mut state, message);
        }
    }
    println!("last view {}", view.view(&state).label());
}

/// [`launch`], with a builder that runs as iced's event loop does: it
/// shows and presses the view `EVENTS_COUNT` times (3 by default), every
/// 250 ms when there are more than 3, and stops once the file
/// `EVENTS_STOP` names exists.
pub fn launch_looped<State, Message, Theme, Renderer>(
    update: impl UpdateFn<State, Message> + 'static,
    view: impl for<'a> ViewFn<'a, State, Message, Theme, Renderer> + 'static,
) where
    State: Default + 'static,
    Message: Debug + Send + Clone + 'static,
    Theme: Default + 'static,
    Renderer: 'static,
{
    looped(State::default, update, view);
}

/// [`booted`], looping as [`launch_looped`] says.
pub fn looped<State, Message, Theme, Renderer>(
    boot: impl Fn() -> State + 'static,
    update: impl UpdateFn<State, Message> + 'static,
    view: impl for<'a> ViewFn<'a, State, Message, Theme, Renderer> + 'static,
) where
    State: 'static,
    Message: Send + Debug + Clone + 'static,
    Theme: Default + 'static,
    Renderer: 'static,
{
    let stop = std::env::var_os("EVENTS_STOP");
    let events = std::env::var("EVENTS_COUNT")
        .ok()
        .and_then(|count| count.parse::<i64>().ok())
        .unwrap_or(3);
    let mut state = boot();
    for event in 1..=events {
        if stop
            .as_ref()
            .is_some_and(|path| std::path::Path::new(path).exists())
        {
            break;
        }
        let pressed = {
            let widget = view.view(&state);
            println!("{event} view {}", widget.label());
            widget.press()
        };
        if let Some(message) = pressed {
            println!("{event} message {message:?}");
            let _task = update.update(&mut state, message);
        }
        if events > 3 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}

/// The options a program picks from, as iced_widget's `combo_box::State<T>`:
/// a generic type whose `Default` the crate writes, bounded, which calls its
/// own constructor.
#[derive(Debug, Clone)]
pub struct Picks<T> {
    options: Vec<T>,
    shown: Vec<String>,
}

impl<T: std::fmt::Display + Clone> Picks<T> {
    /// The picks among `options`.
    pub fn new(options: Vec<T>) -> Self {
        let shown = options.iter().map(ToString::to_string).collect();
        Self { options, shown }
    }
}

/// How many options `picks` holds, each shown, as iced's
/// `combo_box(&state, ..)` takes the program's state.
pub fn picking<T: std::fmt::Display + Clone>(picks: &Picks<T>) -> usize {
    picks.options.len().min(picks.shown.len())
}

impl<T: std::fmt::Display + Clone> Default for Picks<T> {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}
