//! The steps of one compile against a runner's retained surface, each
//! named as it begins (#2698).
//!
//! A compile that collects them ([`Collect`]) names its own steps, and
//! each pass it calls into names the pieces of its own work with
//! [`next`]: the resolver's whole-program passes, the lowering's models,
//! reveal, interface, sources and assembly. A piece of work a step does
//! again and again, as each part a lowering renews or lowers, is summed
//! by name within its step ([`Split`]). Under `RAWR_VERBOSE=1` they
//! are said once the compile ends, whether it lowered or stopped at a
//! miss, so no piece of a save's time goes unnamed. A compile nested in
//! another's collection names its steps there. A thread that collects
//! none names nothing.

use std::cell::RefCell;
use std::time::Duration;

// std's clock panics on wasm32-unknown-unknown; rawr's reads the page's.
use rawr_runtime::Instant;

/// The steps a compile on this thread took so far, and the one it is in.
struct Steps {
    step: &'static str,
    since: Instant,
    took: Vec<(&'static str, Duration)>,
    /// What the pieces of the steps' recurring work took, each summed by
    /// its step and its name ([`Split`]).
    within: Vec<((&'static str, &'static str), Duration)>,
}

impl Steps {
    /// Add `took` to what `piece` of the current step took.
    fn within(&mut self, piece: &'static str, took: Duration) {
        add(&mut self.within, (self.step, piece), took);
    }
}

/// Add `took` to `key`'s sum in `sums`, a new one last.
fn add<K: PartialEq>(sums: &mut Vec<(K, Duration)>, key: K, took: Duration) {
    match sums.iter_mut().find(|(summed, _)| *summed == key) {
        Some((_, sum)) => *sum += took,
        None => sums.push((key, took)),
    }
}

thread_local! {
    static STEPS: RefCell<Option<Steps>> = const { RefCell::new(None) };
}

/// A compile's collection of its steps on this thread, from its first;
/// said under `RAWR_VERBOSE=1` as it drops.
#[must_use = "the steps are collected while it lives"]
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
pub struct Collect {
    /// The collection this one stands inside, which a nested compile
    /// puts back as it ends.
    outer: Option<Steps>,
}

#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
impl Collect {
    /// Collect this thread's steps, from `step`, which begins now.
    pub fn begin(step: &'static str) -> Self {
        let outer = STEPS.with_borrow_mut(|steps| {
            steps.replace(Steps {
                step,
                since: Instant::now(),
                took: Vec::new(),
                within: Vec::new(),
            })
        });
        Self { outer }
    }
}

impl Drop for Collect {
    fn drop(&mut self) {
        let ended = STEPS.with_borrow_mut(|steps| std::mem::replace(steps, self.outer.take()));
        let Some(mut ended) = ended else {
            return;
        };
        ended.took.push((ended.step, ended.since.elapsed()));
        // A compile nested in another collection's names its steps there,
        // which says them with its own.
        let nested = STEPS.with_borrow_mut(|steps| {
            steps
                .as_mut()
                .map(|outer| {
                    outer.took.extend(ended.took.iter().copied());
                    for &(key, took) in &ended.within {
                        add(&mut outer.within, key, took);
                    }
                })
                .is_some()
        });
        if nested || !std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            return;
        }
        let took = ended
            .took
            .iter()
            .map(|(step, took)| format!("{step} {:.2} s", took.as_secs_f64()))
            .collect::<Vec<_>>();
        eprintln!("rawr runner: the compile's steps took: {}", took.join(", "));
        if !ended.within.is_empty() {
            let within = ended
                .within
                .iter()
                .map(|((step, piece), took)| {
                    format!("{step} › {piece} {:.2} s", took.as_secs_f64())
                })
                .collect::<Vec<_>>();
            eprintln!("rawr runner: within them: {}", within.join(", "));
        }
    }
}

/// The pieces of one run of a step's recurring work, each named as it
/// ends and summed by name within the step, when a compile on this
/// thread collects its steps: a lowering's part splits into the hits it
/// renews, what it lowers and how it keeps them, however many parts the
/// step lowers.
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
pub struct Split {
    since: Option<Instant>,
}

#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
impl Split {
    /// The work's first piece begins now.
    #[must_use]
    pub fn begin() -> Self {
        let collecting = STEPS.with_borrow(Option::is_some);
        Self {
            since: collecting.then(Instant::now),
        }
    }

    /// The piece `piece` ends now, and the next begins.
    pub fn end(&mut self, piece: &'static str) {
        let Some(since) = self.since else {
            return;
        };
        let now = Instant::now();
        STEPS.with_borrow_mut(|steps| {
            if let Some(steps) = steps {
                steps.within(piece, now.duration_since(since));
            }
        });
        self.since = Some(now);
    }
}

/// End this thread's current step and begin `step`, when a compile on it
/// collects its steps.
pub fn next(step: &'static str) {
    STEPS.with_borrow_mut(|steps| {
        if let Some(steps) = steps {
            let now = Instant::now();
            steps
                .took
                .push((steps.step, now.duration_since(steps.since)));
            steps.step = step;
            steps.since = now;
        }
    });
}

/// The steps this thread's collection took so far, the current one
/// last, by name.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn named() -> Vec<&'static str> {
    STEPS.with_borrow(|steps| {
        steps.as_ref().map_or_else(Vec::new, |steps| {
            steps
                .took
                .iter()
                .map(|(step, _)| *step)
                .chain([steps.step])
                .collect()
        })
    })
}

#[cfg(test)]
mod tests {
    /// A pass a compile calls names its work in that compile's steps,
    /// and a thread that collects none names nothing.
    #[test]
    fn a_pass_names_its_work_among_the_steps_of_the_compile_that_calls_it() {
        super::next("resolve");
        assert!(super::named().is_empty());
        let collect = super::Collect::begin("load");
        super::next("resolve");
        super::next("resolve › methods");
        assert_eq!(super::named(), ["load", "resolve", "resolve › methods"]);
        drop(collect);
        assert!(super::named().is_empty());
    }

    /// A piece of a step's recurring work is summed by name within the
    /// step it ran in, and a thread that collects no steps sums nothing.
    #[test]
    fn a_split_sums_each_piece_within_its_step() {
        let mut uncollected = super::Split::begin();
        uncollected.end("keying");
        let collect = super::Collect::begin("lower › sources");
        for _ in 0..2 {
            let mut split = super::Split::begin();
            split.end("keying");
            split.end("lowering");
        }
        let within = super::STEPS.with_borrow(|steps| {
            steps.as_ref().map_or_else(Vec::new, |steps| {
                steps.within.iter().map(|(key, _)| *key).collect::<Vec<_>>()
            })
        });
        assert_eq!(
            within,
            [
                ("lower › sources", "keying"),
                ("lower › sources", "lowering")
            ]
        );
        drop(collect);
    }

    /// A compile nested in another's collection names its steps among
    /// the outer collection's, before the step the outer one is in.
    #[test]
    fn a_nested_compile_names_its_steps_in_the_collection_around_it() {
        let outer = super::Collect::begin("save");
        let inner = super::Collect::begin("load");
        super::next("reveal");
        drop(inner);
        assert_eq!(super::named(), ["load", "reveal", "save"]);
        drop(outer);
    }
}
