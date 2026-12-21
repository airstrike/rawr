//! What the model's transformations and a program's check report as they
//! work. The host installs a sink that shows it; with none installed, as in
//! a runner, nothing is reported.

use std::sync::OnceLock;
use std::time::Duration;

/// One report: a count a transformation makes, or a step of a program's
/// check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Report<'a> {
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
    /// Recorded calls of trait impls' bodies the program's adapters hold
    /// at the instances of their traits the start holds (D1157.2,
    /// D1159.1).
    Held(usize),
    /// Calls at a trait's object the program's adapters hold at a crate
    /// type a crate's body coerces to it too (D1157.2, D1159.1).
    Objected(usize),
    /// Members of crates' generic trait impls the contract holds
    /// (D1158.2, D1159).
    GenericMembers(usize),
    /// A program's check entered this step.
    Phase(&'static str),
    /// A round grew what the next check includes from source (D1130.1).
    GrewFromSource,
    /// How long each step of a program's check took, in order.
    CheckedSteps(&'a [(&'a str, Duration)]),
}

static SINK: OnceLock<fn(Report<'_>)> = OnceLock::new();

/// Send every report to `sink` from now on. The first sink installed stays.
pub fn install(sink: fn(Report<'_>)) {
    let _ = SINK.set(sink);
}

fn report(report: Report<'_>) {
    if let Some(sink) = SINK.get() {
        sink(report);
    }
}

/// Report `definitions` paths classified item by item.
pub(crate) fn classified(definitions: usize) {
    report(Report::Classified(definitions));
}

/// Report `outcomes` classified paths bindings were generated for.
pub(crate) fn generated(outcomes: usize) {
    report(Report::Generated(outcomes));
}

/// Report `units` of the facades' headers a plan wrote.
pub(crate) fn headed(units: usize) {
    report(Report::Headed(units));
}

/// Report `paths` whose sites a plan wrote.
pub(crate) fn sited(paths: usize) {
    report(Report::Sited(paths));
}

/// Report `members` trait impl members the program's adapters hold at its
/// held instances.
pub(crate) fn joined(members: usize) {
    report(Report::Joined(members));
}

/// Report `calls` recorded calls of trait impls' bodies the program's
/// adapters hold at the instances of their traits the start holds.
pub(crate) fn held(calls: usize) {
    report(Report::Held(calls));
}

/// Report `calls` calls at a trait's object the program's adapters hold at
/// a crate type a crate's body coerces to it.
pub(crate) fn objected(calls: usize) {
    report(Report::Objected(calls));
}

/// Report `members` members of generic trait impls the contract holds.
pub(crate) fn generic_members(members: usize) {
    report(Report::GenericMembers(members));
}

/// Report that a program's check entered `step`.
pub fn phase(step: &'static str) {
    report(Report::Phase(step));
}

/// Report that a round grew what the next check includes from source, so
/// a runner build again after it is a miss of the prepared set (D1130.1).
pub fn grew_from_source() {
    report(Report::GrewFromSource);
}

/// Report how long each step of a program's check took, `steps`, in order.
pub fn checked_steps(steps: &[(&str, Duration)]) {
    report(Report::CheckedSteps(steps));
}
