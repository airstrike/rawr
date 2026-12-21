//! Bodies read or lowered beside one another, on as many threads as the
//! machine runs at once.
//!
//! A round reads its bodies against one program and one set of models,
//! and what it finds in one changes neither before the next round, so no
//! body's reading takes anything from another's. Each runs from the same
//! state whichever thread runs it and whatever ran there before: the
//! engine, the program and the models it borrows, which nothing changes
//! while a wave runs, and what the lowering keeps by thread, which each
//! starts with as the wave's own thread had it ([`Thread`]). What a body
//! writes outside itself, as the allocations it charges, it gives back
//! instead, and the wave's own thread applies each body's in the
//! program's order. So a wave gives the same results, in the same order,
//! on any number of threads.

use rawr_resolve::std_trait;

/// What the lowering keeps by thread that a body reads: the program's
/// names of std's traits, its mirrors, and the crate trait instances
/// bound so far, which each thread of a wave reads and adds to alike.
struct Thread {
    traits: std_trait::Carried,
    mirrors: std::sync::Arc<super::ty::Mirrored>,
    cells: super::exact::Shelf,
}

impl Thread {
    /// This thread's.
    fn here() -> Self {
        Self {
            traits: std_trait::Carried::here(),
            mirrors: super::ty::mirrors(),
            cells: super::exact::shelf(),
        }
    }

    /// Take them on another thread, which keeps nothing else.
    fn enter(&self) {
        super::ty::lower_mirrors(std::sync::Arc::clone(&self.mirrors));
        super::exact::share(super::exact::Shelf::clone(&self.cells));
    }
}

/// What `run` gives of each of `jobs`, in their order.
///
/// # Panics
///
/// Panics as the first job that panicked did, once each thread is done.
pub(super) fn each<J: Sync, T: Send>(jobs: &[J], run: impl Fn(&J) -> T + Sync) -> Vec<T> {
    each_with(jobs, || (), |(), job| run(job))
}

/// What `run` gives of each of `jobs`, in their order, each thread's with
/// the scratch space `scratch` makes it, which `run` leaves as it found it.
///
/// # Panics
///
/// Panics as the first job that panicked did, once each thread is done.
pub(super) fn each_with<J: Sync, S, T: Send>(
    jobs: &[J],
    scratch: impl Fn() -> S + Sync,
    run: impl Fn(&mut S, &J) -> T + Sync,
) -> Vec<T> {
    let thread = Thread::here();
    let apart = |space: &mut S, job: &J| thread.traits.apart(|| run(space, job));
    let ran = match threads(jobs.len()) {
        0 | 1 => {
            let mut space = scratch();
            jobs.iter().map(|job| apart(&mut space, job)).collect()
        }
        threads => on(threads, jobs, &thread, (scratch, apart)),
    };
    ran.into_iter()
        .map(|(made, written)| {
            for (name, definition) in written {
                std_trait::written(&name, definition);
            }
            made
        })
        .collect()
}

/// How many threads run `jobs` jobs.
fn threads(jobs: usize) -> usize {
    #[cfg(any(test, feature = "test-fixtures"))]
    if ALONE.get() {
        return jobs.min(1);
    }
    // A page's wasm starts no thread.
    if cfg!(target_family = "wasm") {
        return jobs.min(1);
    }
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(jobs)
}

#[cfg(any(test, feature = "test-fixtures"))]
thread_local! {
    /// Whether this thread's waves run on it alone (`alone`).
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `compile` with each of its waves on this thread alone, which a
/// compile whose waves run on several is compared with.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn alone<T>(compile: impl FnOnce() -> T) -> T {
    ALONE.set(true);
    let compiled = compile();
    ALONE.set(false);
    compiled
}

/// The stack of a wave's thread, reserved and not committed: a body nests
/// as deep there as on a program's main thread.
const STACK: usize = 16 << 20;

/// What `run` gives of each of `jobs`, in their order, each thread with its
/// own `scratch`, on `threads` threads, this one among them, each taking the next job none has taken.
fn on<J: Sync, S, T: Send>(
    threads: usize,
    jobs: &[J],
    thread: &Thread,
    (scratch, run): (impl Fn() -> S + Sync, impl Fn(&mut S, &J) -> T + Sync),
) -> Vec<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let next = AtomicUsize::new(0);
    let work = || {
        let mut space = scratch();
        let mut made = Vec::new();
        while let Some((at, job)) = {
            let at = next.fetch_add(1, Ordering::Relaxed);
            jobs.get(at).map(|job| (at, job))
        } {
            made.push((at, run(&mut space, job)));
        }
        made
    };
    let mut made = std::thread::scope(|scope| {
        let others = (1..threads)
            .filter_map(|_| {
                // A thread the system can't start leaves its jobs to the
                // others.
                std::thread::Builder::new()
                    .name("rawr lowering".to_owned())
                    .stack_size(STACK)
                    .spawn_scoped(scope, || {
                        thread.enter();
                        work()
                    })
                    .ok()
            })
            .collect::<Vec<_>>();
        let mut made = work();
        for other in others {
            match other.join() {
                Ok(theirs) => made.extend(theirs),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        made
    });
    made.sort_unstable_by_key(|(at, _)| *at);
    made.into_iter().map(|(_, made)| made).collect()
}

#[cfg(test)]
mod tests {
    use super::{alone, each};
    use rawr_resolve::std_trait;

    /// Each job's result is in its place, on one thread and on several.
    #[test]
    fn a_wave_gives_its_jobs_results_in_their_order() {
        let jobs = (0..500_usize).collect::<Vec<_>>();
        let run = |job: &usize| job * 3;
        let expected = jobs.iter().map(run).collect::<Vec<_>>();
        assert_eq!(each(&jobs, run), expected);
        assert_eq!(alone(|| each(&jobs, run)), expected);
    }

    /// A std trait one job names by its path is no other job's to read,
    /// whichever thread ran which, and is the program's once the wave
    /// ends.
    #[test]
    fn what_a_job_names_reaches_no_other_job() {
        let jobs = (0..200_usize).collect::<Vec<_>>();
        let known = |job: &usize| {
            let before = std_trait::named("Hasher", []).is_some();
            if job.is_multiple_of(2) {
                std_trait::by_path(&["std", "hash", "Hasher"]);
            }
            (before, std_trait::named("Hasher", []).is_some())
        };
        let wave = || {
            std_trait::begin();
            for (job, found) in jobs.iter().zip(each(&jobs, known)) {
                assert_eq!(found, (false, job.is_multiple_of(2)), "job {job}");
            }
            assert!(std_trait::named("Hasher", []).is_some());
        };
        wave();
        alone(wave);
    }

    /// A job that panics on another thread panics the wave as it did.
    #[test]
    fn a_job_that_panics_panics_the_wave() {
        let jobs = (0..64_usize).collect::<Vec<_>>();
        let caught = std::panic::catch_unwind(|| {
            each(&jobs, |job| assert_ne!(*job, 40, "the fortieth body"));
        });
        let panic = caught.expect_err("the wave panics");
        let message = panic
            .downcast_ref::<String>()
            .expect("an assertion's message is a string");
        assert!(message.contains("the fortieth body"), "{message}");
    }
}
