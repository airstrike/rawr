//! Gathering what a failed pass misses (D1189): bodies lowered only for
//! the items Rawr doesn't know that they name, in the mode that goes on
//! past misses. Nothing a gathering lowers runs, and nothing it lowers is
//! kept: it is lent no kept lowerings, checks or readings.

use super::entry::Body;
use super::imported::{again, checked_bodies, Revealed, Sourcing};
use super::instances::Instances;
use super::models::Models;
use super::ImportedContext;
use rawr_resolve::instantiation::Member;
use rawr_resolve::partial::Partial;
use rawr_resolve::{compile, Error, ImportedFailure, LoweringFailure, Program};
use rawr_runtime::host::{ImportAllocation, Registry};
use rawr_runtime::{Engine, Shared};
use std::collections::BTreeSet;

/// What `partial`, the program of what resolved in a pass that went past
/// a unit's failure, misses as a check lowers it against `host`, each
/// crate use decided by `sourcing` (D1189.1): what its reveal misses, or
/// what its bodies do once it reveals. Its lowering is lent nothing kept,
/// and nothing it lowers runs.
pub fn gather<A: ImportAllocation>(
    engine: &Engine,
    partial: Partial,
    host: &Shared<Registry>,
    allocation: &mut A,
    sourcing: Option<&dyn Sourcing>,
) -> Vec<Error> {
    let revealed = Revealed::sourcing(
        engine,
        partial.into_gathered(),
        host,
        allocation,
        None,
        sourcing,
    );
    match revealed {
        Ok(revealed) => misses(
            engine,
            (revealed.program(), revealed.instances()),
            revealed.models(),
            allocation,
            &BTreeSet::new(),
        ),
        Err(ImportedFailure::Lowering(mut failure)) => {
            let mut misses = failure.take_unknowns();
            let (_, error) = failure.into_parts();
            if let compile::Kind::Resolution(error) = error.kind() {
                misses.extend(missed(error.clone()));
            }
            misses
        }
        Err(ImportedFailure::Surface(_)) => Vec::new(),
    }
}

/// What the bodies of `program` miss that a reveal round which revealed
/// nothing did not lower (D1189.2): every body whose output is not opaque
/// and whose text names none of `unrevealed`, the members whose opaque
/// outputs no round revealed. A body that reads such an output may miss
/// what the program, once revealed, never misses, so it waits for the
/// round after the reveal. Each body is lowered as the check lowers it,
/// once more past its misses when it missed one (`again`).
pub(super) fn unrevealed_misses<A: ImportAllocation>(
    engine: &Engine,
    (program, instances): (&Program, &Instances),
    models: &Models,
    allocation: &mut A,
    unrevealed: &[Member],
) -> Vec<Error> {
    let names = unrevealed
        .iter()
        .filter_map(|member| match *member {
            Member::Function(index) => program.items()[index]
                .key
                .as_ref()
                .map(rawr_runtime::item::Key::name),
            Member::Method(id) => Some(program.method(id).name()),
        })
        .collect::<BTreeSet<_>>();
    misses(engine, (program, instances), models, allocation, &names)
}

/// What the bodies of `program` miss whose output is not opaque and whose
/// text names none of `skipped`, each lowered as the check lowers it,
/// once more past its misses when it missed one (`again`).
fn misses<A: ImportAllocation>(
    engine: &Engine,
    (program, instances): (&Program, &Instances),
    models: &Models,
    allocation: &mut A,
    skipped: &BTreeSet<&str>,
) -> Vec<Error> {
    let mut misses = Vec::new();
    for checked in checked_bodies(program, instances) {
        if opaque_output(&checked.body) {
            continue;
        }
        let text = checked.body.text(program);
        if words(&text).any(|word| skipped.contains(word)) {
            continue;
        }
        let mut lower = |recover: bool| {
            let mut uses = Vec::new();
            let mut dependencies = BTreeSet::new();
            let mut reads = Vec::new();
            let mut failure = None;
            let mut looked = super::demand::BoundInstances::new();
            checked.lower(
                (engine, program),
                models,
                (0, recover),
                ImportedContext {
                    native: None,
                    allocation: &mut *allocation,
                    failure: &mut failure,
                    source: checked.source,
                    uses: &mut uses,
                    dependencies: &mut dependencies,
                    reads: &mut reads,
                },
                &mut looked,
            )
        };
        let first = lower(false);
        let (lowered, more) = again(first, || lower(true));
        misses.extend(lowered.err().into_iter().chain(more).filter_map(missed));
    }
    misses
}

/// The item Rawr doesn't know that `error` misses, the ordinary miss
/// behind a call needing a proof-backed application among them
/// (`LoweringFailure::miss_of`).
fn missed(error: Error) -> Option<Error> {
    LoweringFailure::miss_of(&error).cloned()
}

/// Whether `body` is a member whose output is opaque: the reveal lowers
/// it, and gathered what it misses.
fn opaque_output(body: &Body<'_>) -> bool {
    match body {
        Body::Function(_, definition) => definition
            .output
            .as_ref()
            .is_some_and(rawr_runtime::resolved::Type::has_opaque),
        Body::Method(definition) => definition.output().has_opaque(),
        Body::Script(_) | Body::Instance(..) | Body::MethodInstance(..) => false,
    }
}

/// The identifiers `text` writes.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
}
