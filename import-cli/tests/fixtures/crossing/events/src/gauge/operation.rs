//! An operation over layers, as iced_core's `widget::operation`, whose
//! trait has a defaulted argument.

/// What an operation notes, as iced's `Operation<T = ()>`.
pub trait Operation<T = ()> {
    /// Notes `label`.
    fn note(&mut self, label: &str);
}

/// The labels an operation noted.
#[derive(Debug, Default)]
pub struct Collect {
    pub labels: Vec<String>,
}

impl Operation for Collect {
    fn note(&mut self, label: &str) {
        self.labels.push(label.to_owned());
    }
}

/// The labels `each` notes in an operation native code makes and lends,
/// as iced's `UserInterface::operate` lends a widget its operation.
pub fn collected(each: &mut dyn FnMut(&mut dyn Operation)) -> Vec<String> {
    let mut collect = Collect::default();
    each(&mut collect);
    collect.labels
}

/// Notes `label` twice, as iced's generic operation helpers.
pub fn twice<L>(_layer: &L, operation: &mut dyn Operation, label: &str) {
    operation.note(label);
    operation.note(label);
}
