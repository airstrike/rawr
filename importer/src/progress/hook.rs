//! The counts the model's transformations report as they work. The host
//! installs a sink that shows them; with none installed, as in a runner,
//! nothing is reported.

use std::sync::OnceLock;

/// One count a transformation reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Count {
    /// Paths classified item by item in this round.
    Classified(usize),
    /// Classified paths bindings were generated for in this round.
    Generated(usize),
    /// Units of the facades' headers a plan wrote in this round.
    Headed(usize),
    /// Paths whose sites a plan wrote in this round.
    Sited(usize),
    /// Trait impl members the program's adapters hold at the instances of
    /// its types its own entries hold (D1159).
    Joined(usize),
    /// Members of crates' generic trait impls the contract holds
    /// (D1158.2, D1159).
    GenericMembers(usize),
}

static SINK: OnceLock<fn(Count)> = OnceLock::new();

/// Send every count to `sink` from now on. The first sink installed stays.
pub fn install(sink: fn(Count)) {
    let _ = SINK.set(sink);
}

fn report(count: Count) {
    if let Some(sink) = SINK.get() {
        sink(count);
    }
}

/// Report `definitions` paths classified item by item.
pub(crate) fn classified(definitions: usize) {
    report(Count::Classified(definitions));
}

/// Report `outcomes` classified paths bindings were generated for.
pub(crate) fn generated(outcomes: usize) {
    report(Count::Generated(outcomes));
}

/// Report `units` of the facades' headers a plan wrote.
pub(crate) fn headed(units: usize) {
    report(Count::Headed(units));
}

/// Report `paths` whose sites a plan wrote.
pub(crate) fn sited(paths: usize) {
    report(Count::Sited(paths));
}

/// Report `members` trait impl members the program's adapters hold at its
/// held instances.
pub(crate) fn joined(members: usize) {
    report(Count::Joined(members));
}

/// Report `members` members of generic trait impls the contract holds.
pub(crate) fn generic_members(members: usize) {
    report(Count::GenericMembers(members));
}
