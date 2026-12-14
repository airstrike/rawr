//! A probe that reaches a holder's own state, as iced's
//! `widget::Operation::scrollable` takes a scrollable's state as `&mut dyn
//! operation::Scrollable`.

/// A holder's state a probe moves, as iced's `operation::Scrollable`.
pub trait Scrolled {
    /// Moves the state by `by`.
    fn scroll_by(&mut self, by: u16);

    /// Where the state is.
    fn offset(&self) -> u16;
}

/// What probes a holder, as iced's `widget::Operation`, whose object
/// native code lends a holder's `operate`.
pub trait Probe {
    /// Probes the state of the scroller `label`, as iced's
    /// `Operation::scrollable`.
    fn scrollable(&mut self, _label: &str, _state: &mut dyn Scrolled) {}
}

/// A probe that moves each state it meets by two and notes where it put
/// it.
#[derive(Debug, Default)]
pub struct Nudge {
    notes: Vec<String>,
}

impl Probe for Nudge {
    fn scrollable(&mut self, label: &str, state: &mut dyn Scrolled) {
        state.scroll_by(2);
        self.notes.push(format!("{label}@{}", state.offset()));
    }
}

/// The notes a nudge takes of what `each` shows it, probed twice, as
/// iced's `Operation::traverse` lends its own object to a widget's
/// closure. The crate compiles it.
pub fn probed_with(each: &mut dyn FnMut(&mut dyn Probe)) -> Vec<String> {
    let mut nudge = Nudge::default();
    each(&mut nudge);
    each(&mut nudge);
    nudge.notes
}

/// Where a probed list is, private, as iced_widget's `scrollable::State`.
struct Offset(u16);

impl Offset {
    /// Whether shift is held, as iced_widget's private `State::update`
    /// reads `keyboard_modifiers.shift()` of a type a macro writes, which
    /// the running build holds. A concrete body no other crate reaches,
    /// so it runs from source with its caller.
    fn shifted(&self) -> bool {
        crate::keys::unmodified().shift()
    }
}

impl Scrolled for Offset {
    fn scroll_by(&mut self, by: u16) {
        self.0 += by;
    }

    fn offset(&self) -> u16 {
        self.0
    }
}

/// A widget that shows the probe its own state, as iced's `Scrollable`,
/// whose `operate` calls `operation.scrollable(.., state)` with its
/// private `State` on the `&mut dyn Operation` native code lends it.
/// It is generic, so no body the running build compiled makes one.
pub struct Probing<T>(pub T);

impl<T: Copy + Into<u16>, Message, Theme, Renderer> crate::widgets::Widget<Message, Theme, Renderer>
    for Probing<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut state = Offset(self.0.into());
        let notes = probed_with(&mut |probe: &mut dyn Probe| probe.scrollable("list", &mut state));
        let shifted = state.shifted();
        labels.push(format!(
            "probed {} {} {shifted}",
            notes.join(" "),
            state.offset()
        ));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}
