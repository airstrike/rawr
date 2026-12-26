//! The items a facade's entries give, each a crate item's binding and its
//! values form (`imported_item`, `imported_values`): converted apart on
//! bounded workers, then taken in the facade's order, so the items the
//! facade holds, what the check retains and the first error are those one
//! thread converting in order gives (#2734).

use std::sync::atomic::{AtomicUsize, Ordering};

use rawr_import_model::classify::Outcome;
use rawr_import_model::contract::Allocation;
use rawr_runtime::host;

use super::{Error, Types};

/// The most workers one facade's conversion takes.
const MOST_WORKERS: usize = 8;

/// How many items a worker takes at once; a facade with no more converts
/// on its own thread. A test takes one at a time, so a fixture's few items
/// spread over its workers.
const CHUNK: usize = if cfg!(test) { 1 } else { 16 };

/// One step of a facade's entries, in the order its build takes them.
pub(super) enum Step<'contract> {
    /// A path of this many bytes, retained.
    Retain(usize),
    /// An item left out for naming a type parameter it doesn't declare,
    /// reported at its path.
    LeftOut(String, Outcome<'contract>),
    /// The next item converted.
    Convert,
}

/// One item to convert: its path and outcome, and whether it is a member
/// of an alias, whose members are reached only where they take no
/// receiver: its methods are reached through the values of the type the
/// alias names.
pub(super) struct Job<'contract> {
    path: String,
    outcome: Outcome<'contract>,
    alias: bool,
}

impl<'contract> Job<'contract> {
    pub(super) const fn new(path: String, outcome: Outcome<'contract>, alias: bool) -> Self {
        Self {
            path,
            outcome,
            alias,
        }
    }
}

/// One item converted: its binding and then its values form, each with
/// what converting it retained. The values form is converted only where
/// the binding was.
pub(super) struct Converted {
    item: Option<(Result<Option<host::item::Definition>, Error>, Allocation)>,
    values: Option<(Result<Option<host::item::Definition>, Error>, Allocation)>,
}

impl Converted {
    fn new(job: &Job<'_>, types: &Types, allocation: &Allocation) -> Self {
        let reached = |item: &host::item::Definition| !job.alias || item.receiver().is_none();
        let mut retained = allocation.fork();
        let item = super::imported_item(types, &job.path, job.outcome, &mut retained)
            .map(|item| item.filter(reached));
        let values = item.is_ok().then(|| {
            let mut retained = allocation.fork();
            let values = super::imported_values(types, &job.path, job.outcome, &mut retained)
                .map(|values| values.filter(reached));
            (values, retained)
        });
        Self {
            item: Some((item, retained)),
            values,
        }
    }

    /// The item's binding, what converting it retained joined into
    /// `allocation`.
    pub(super) fn item(
        &mut self,
        allocation: &mut Allocation,
    ) -> Result<Option<host::item::Definition>, Error> {
        let (item, retained) = self
            .item
            .take()
            .expect("an item's binding is taken once, before its values form");
        allocation.join(retained)?;
        item
    }

    /// The item's values form, what converting it retained joined into
    /// `allocation`.
    pub(super) fn values(
        self,
        allocation: &mut Allocation,
    ) -> Result<Option<host::item::Definition>, Error> {
        let (values, retained) = self
            .values
            .expect("the values form is taken only after the binding converted");
        allocation.join(retained)?;
        values
    }
}

/// How many workers a facade's conversion takes here: one where there are
/// no threads.
pub(super) fn workers() -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(MOST_WORKERS)
    }
}

/// Each of `jobs` converted by `types`, in their order, on at most
/// `workers` threads, each conversion retaining into a fork of
/// `allocation`. Each result is its job's alone, so the order the workers
/// finish in changes nothing.
pub(super) fn convert(
    jobs: &[Job<'_>],
    types: &Types,
    allocation: &Allocation,
    workers: usize,
) -> Vec<Converted> {
    let one = |job: &Job<'_>| Converted::new(job, types, allocation);
    let workers = workers.min(jobs.len().div_ceil(CHUNK));
    if workers <= 1 {
        return jobs.iter().map(one).collect();
    }
    let next = AtomicUsize::new(0);
    let mut chunks = std::thread::scope(|scope| {
        let handles = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                        let Some(chunk) = jobs.get(start..jobs.len().min(start + CHUNK)) else {
                            break;
                        };
                        if chunk.is_empty() {
                            break;
                        }
                        done.push((start, chunk.iter().map(one).collect::<Vec<_>>()));
                    }
                    done
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect::<Vec<_>>()
    });
    chunks.sort_unstable_by_key(|(start, _)| *start);
    chunks.into_iter().flat_map(|(_, chunk)| chunk).collect()
}

#[cfg(test)]
mod tests {
    use rawr_import_model::test_fixture;

    /// Items converted on several workers come back in the order they were
    /// given, each as one thread converting it gives it, retaining as much.
    #[test]
    fn items_converted_on_several_workers_come_back_in_order() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        for graph in [
            test_fixture::graph(),
            test_fixture::support_outcomes(),
            test_fixture::future_closure_functions(),
        ] {
            let contract = graph
                .classify(&rawr_import_model::classify::Policy::standard(), &limits)
                .expect("the fixture classifies");
            let allocation = contract
                .allocation(&limits)
                .expect("the contract's allocation");
            let jobs = contract
                .outcomes()
                .enumerate()
                .map(|(index, outcome)| {
                    super::Job::new(format!("item{index}"), outcome, index % 2 == 0)
                })
                .collect::<Vec<_>>();
            assert!(jobs.len() > 1, "the fixture has items to spread");
            let converted = |workers| {
                super::convert(&jobs, &super::Types::default(), &allocation, workers)
                    .into_iter()
                    .map(|mut converted| {
                        let mut retained = allocation.fork();
                        let item = format!("{:?}", converted.item(&mut retained));
                        let values = format!("{:?}", converted.values(&mut retained));
                        (item, values, retained.retained_usage())
                    })
                    .collect::<Vec<_>>()
            };
            let alone = converted(1);
            for workers in [2, 4, 8] {
                assert_eq!(converted(workers), alone);
            }
        }
    }
}
