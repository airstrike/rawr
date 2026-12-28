//! What a reader asked a registry (D1167.2, D1166).
//!
//! A kept result that read the registry, as a crate trait instance's cell
//! does, holds each query it made, by its arguments, and the registry it
//! made them of. A registry doesn't change once made, so the result holds
//! there without asking anything. A later registry, after a growth installs
//! more facades, keeps it while each query answers there what it answers
//! in the registry it was made against: the answers are asked only then,
//! and only of the results that are read again.
//!
//! Answers are compared as `Debug` writes them, each facade an answer names
//! written by its root alone (`facade::Fingerprint::rooted`): what a reader
//! read of a facade is the entries its queries found, so a growth that
//! loads more of a crate keeps a result whose queries answer the same. A
//! query of the fingerprints themselves compares them whole
//! (`digest_whole`).
//!
//! Recording is per thread. A recording nested in another is part of the
//! outer one, and so is a kept result that is read again inside one, so an
//! outer result holds what its nested results read.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::sync::Arc;

use sha2::{Digest as _, Sha256};

use super::Registry;

/// One query a reader made, which asks it of a registry: the digest of its
/// answer there.
type Query = Arc<dyn Fn(&Registry) -> [u8; 32] + Send + Sync>;

/// The queries a recording made of the registry.
#[derive(Clone, Default)]
pub struct Reads(Arc<Node>);

/// The queries one recording made, and the reads of each recording nested
/// in it or read again inside it.
#[derive(Default)]
struct Node {
    queries: Box<[Query]>,
    nested: Box<[Reads]>,
}

impl std::fmt::Debug for Reads {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Reads({}, {} nested)",
            self.0.queries.len(),
            self.0.nested.len()
        )
    }
}

/// The reads of one recording under way.
#[derive(Default)]
struct Frame {
    queries: Vec<Query>,
    nested: Vec<Reads>,
}

thread_local! {
    /// Each recording under way on this thread, innermost last.
    static FRAMES: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
    /// How many recordings are under way, which a query reads before it
    /// borrows `FRAMES`.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Whether this thread is answering a query to compare it, whose own
    /// queries are its answer's, not a reader's.
    static ANSWERING: Cell<bool> = const { Cell::new(false) };
}

/// Puts `ANSWERING` back as it was, as a comparison ends or unwinds.
struct Answering(bool);

impl Drop for Answering {
    fn drop(&mut self) {
        ANSWERING.set(self.0);
    }
}

/// The digest of `answer`, as `Debug` writes it with each facade's
/// fingerprint written as its root alone.
pub(super) fn digest(answer: &impl std::fmt::Debug) -> [u8; 32] {
    #[cfg(feature = "rust-import")]
    return super::facade::Fingerprint::rooted(|| digest_whole(answer));
    #[cfg(not(feature = "rust-import"))]
    digest_whole(answer)
}

/// The digest of `answer`, as `Debug` writes it, fingerprints whole.
pub(super) fn digest_whole(answer: &impl std::fmt::Debug) -> [u8; 32] {
    /// Writes into a digest.
    struct Writing(Sha256);

    impl std::fmt::Write for Writing {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.update(text.as_bytes());
            Ok(())
        }
    }

    let mut writing = Writing(Sha256::new());
    // Writing into a digest never fails.
    let _ = write!(writing, "{answer:?}");
    writing.0.finalize().into()
}

/// Add `reads` to the innermost recording under way on this thread.
fn nest(reads: Reads) {
    FRAMES.with_borrow_mut(|frames| {
        if let Some(frame) = frames.last_mut() {
            frame.nested.push(reads);
        }
    });
}

impl Registry {
    /// Note that a reader asked the registry `query` of the argument
    /// `argument` gives, when a recording is under way on this thread:
    /// `query` asks it of any registry, and gives the digest of its answer
    /// there. `argument` is made only for a recording, and nothing is
    /// answered until a check compares two registries.
    pub(super) fn ask<A: Send + Sync + 'static>(
        &self,
        argument: impl FnOnce() -> A,
        query: fn(&Registry, &A) -> [u8; 32],
    ) {
        if DEPTH.get() == 0 || ANSWERING.get() {
            return;
        }
        let argument = argument();
        let query: Query = Arc::new(move |registry| query(registry, &argument));
        FRAMES.with_borrow_mut(|frames| {
            if let Some(frame) = frames.last_mut() {
                frame.queries.push(query);
            }
        });
    }

    /// What `read` gives, with each query it made of a registry on this
    /// thread. Its reads are part of any recording under way around it.
    pub fn recording<T>(read: impl FnOnce() -> T) -> (T, Reads) {
        /// Ends the recording, as `read` ends or unwinds: the recordings
        /// under way are those there were when it began, the first of
        /// them `self.0`. A recording that unwinds leaves its frame, and
        /// what it read before it did is the read of the recording around
        /// it, which goes on when the panic is caught inside it.
        struct Ending(usize);

        impl Drop for Ending {
            fn drop(&mut self) {
                DEPTH.set(DEPTH.get() - 1);
                // A panic never unwinds out of a borrow of the frames.
                FRAMES.with(|frames| {
                    let Ok(mut frames) = frames.try_borrow_mut() else {
                        return;
                    };
                    let began = self.0.min(frames.len());
                    let left = frames.split_off(began);
                    if let Some(outer) = frames.last_mut() {
                        for frame in left {
                            outer.queries.extend(frame.queries);
                            outer.nested.extend(frame.nested);
                        }
                    }
                });
            }
        }

        let began = FRAMES.with_borrow_mut(|frames| {
            frames.push(Frame::default());
            frames.len() - 1
        });
        DEPTH.set(DEPTH.get() + 1);
        let ending = Ending(began);
        let found = read();
        let frame = FRAMES
            .with_borrow_mut(Vec::pop)
            .expect("a recording ends the frame it began");
        drop(ending);
        let reads = Reads(Arc::new(Node {
            queries: frame.queries.into(),
            nested: frame.nested.into(),
        }));
        nest(reads.clone());
        (found, reads)
    }

    /// Whether each of `reads`, which a reader made of this registry,
    /// answers in `other` what it answers here. Nothing is asked when the
    /// two are one registry, and each recording `reads` holds more than
    /// once is compared once.
    pub fn answers_same(&self, other: &Registry, reads: &Reads) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        let _restore = Answering(ANSWERING.replace(true));
        let mut seen = std::collections::HashSet::new();
        let mut pending = vec![reads];
        loop {
            let Some(reads) = pending.pop() else {
                return true;
            };
            if !seen.insert(Arc::as_ptr(&reads.0)) {
                continue;
            }
            if !reads
                .0
                .queries
                .iter()
                .all(|query| query(self) == query(other))
            {
                return false;
            }
            pending.extend(reads.0.nested.iter());
        }
    }

    /// `reads`, which a reader reads again, are part of any recording under
    /// way.
    pub fn read_again(reads: &Reads) {
        if DEPTH.get() > 0 {
            nest(reads.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Registry, DEPTH, FRAMES};

    /// A recording that unwinds ends its frame, as one that returns does:
    /// the recording around it, which caught the panic, goes on as the
    /// innermost, holds what it read before and what the inner one read,
    /// and no frame is left when it ends.
    #[test]
    fn a_recording_that_unwinds_leaves_the_one_around_it_as_it_was() {
        struct Square;
        let registry = Registry::new();
        let ((), outer) = Registry::recording(|| {
            let _ = registry.type_("shapes::Square");
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Registry::recording(|| {
                    let _ = registry.type_("shapes::Circle");
                    panic!("the inner read fails");
                })
            }));
            assert!(caught.is_err());
            assert_eq!(FRAMES.with_borrow(Vec::len), 1);
            let _ = registry.type_("shapes::Line");
        });
        assert_eq!(FRAMES.with_borrow(Vec::len), 0);
        assert_eq!(DEPTH.get(), 0);
        assert_eq!(format!("{outer:?}"), "Reads(3, 0 nested)");
        assert!(registry.answers_same(&Registry::new(), &outer));
        // The query the outer recording made before the panic is held.
        let mut changed = Registry::new();
        changed
            .register_type::<Square>("shapes::Square")
            .expect("the type registers");
        assert!(!registry.answers_same(&changed, &outer));
    }

    #[test]
    fn a_recording_holds_each_query_and_its_outer_one_holds_the_inner_ones() {
        let registry = Registry::new();
        let ((), outer) = Registry::recording(|| {
            let ((), inner) = Registry::recording(|| {
                let _ = registry.type_("shapes::Square");
            });
            assert_eq!(format!("{inner:?}"), "Reads(1, 0 nested)");
        });
        assert_eq!(
            format!("{outer:?}"),
            "Reads(0, 1 nested)",
            "the outer recording holds the inner one"
        );
        assert!(registry.answers_same(&Registry::new(), &outer));
    }
}
