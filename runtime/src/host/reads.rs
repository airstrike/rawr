//! What a reader asked a registry and what it found (D1167.2, D1166).
//!
//! A kept result that read the registry, as a crate trait instance's cell
//! does, holds each query it made with a digest of the answer. A later
//! registry, after a growth installs more facades, keeps the result while
//! each query answers the same there.
//!
//! An answer is digested with each facade it names written by its root
//! alone (`facade::Fingerprint::rooted`): what a reader read of a facade
//! is the entries its queries found, so a growth that loads more of a
//! crate keeps a result whose queries answer the same. A query of the
//! fingerprints themselves digests them whole (`digest_whole`).
//!
//! Recording is per thread. A recording nested in another adds its reads to
//! the outer one, and so does a kept result that is read again inside one,
//! so an outer result holds what its nested results read.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;

use sha2::{Digest as _, Sha256};

use super::Registry;

/// One query a reader made, which asks it again of another registry: the
/// digest of its answer there.
type Query = Rc<dyn Fn(&Registry) -> [u8; 32]>;

/// One query and the digest of what it answered.
#[derive(Clone)]
struct Read {
    query: Query,
    answer: [u8; 32],
}

/// The queries a recording made of the registry, with what each answered.
#[derive(Clone, Default)]
pub struct Reads(Rc<[Read]>);

impl std::fmt::Debug for Reads {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Reads({})", self.0.len())
    }
}

thread_local! {
    /// The reads of each recording under way on this thread, innermost last.
    static FRAMES: RefCell<Vec<Vec<Read>>> = const { RefCell::new(Vec::new()) };
    /// How many recordings are under way, which a query reads before it
    /// borrows `FRAMES`.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Whether this thread is answering a query for a recording, whose own
    /// queries are its answer's, not the reader's.
    static ANSWERING: Cell<bool> = const { Cell::new(false) };
}

/// Puts `ANSWERING` back as it was, as an answer ends or unwinds.
struct Answering(bool);

impl Drop for Answering {
    fn drop(&mut self) {
        ANSWERING.set(self.0);
    }
}

/// `query`'s answer of `registry`, with no query it makes recorded.
fn answered(query: &Query, registry: &Registry) -> [u8; 32] {
    let _restore = Answering(ANSWERING.replace(true));
    query(registry)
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

/// Add `reads` to each recording under way on this thread.
fn add(reads: impl IntoIterator<Item = Read>) {
    FRAMES.with_borrow_mut(|frames| {
        if let Some(frame) = frames.last_mut() {
            frame.extend(reads);
        }
    });
}

impl Registry {
    /// Note that a reader asked the registry `query` of the argument
    /// `argument` gives, when a recording is under way on this thread:
    /// `query` asks it again of any registry, and gives the digest of its
    /// answer there. `argument` is made only for a recording.
    pub(super) fn ask<A: 'static>(
        &self,
        argument: impl FnOnce() -> A,
        query: fn(&Registry, &A) -> [u8; 32],
    ) {
        if DEPTH.get() == 0 || ANSWERING.get() {
            return;
        }
        let argument = argument();
        let query: Query = Rc::new(move |registry| query(registry, &argument));
        let answer = answered(&query, self);
        add([Read { query, answer }]);
    }

    /// What `read` gives, with each query it made of a registry on this
    /// thread. The queries go to any recording under way around it too.
    pub fn recording<T>(read: impl FnOnce() -> T) -> (T, Reads) {
        /// Ends the recording, as `read` ends or unwinds.
        struct Frame;

        impl Drop for Frame {
            fn drop(&mut self) {
                DEPTH.set(DEPTH.get() - 1);
            }
        }

        FRAMES.with_borrow_mut(|frames| frames.push(Vec::new()));
        DEPTH.set(DEPTH.get() + 1);
        let frame = Frame;
        let found = read();
        drop(frame);
        let reads = FRAMES
            .with_borrow_mut(Vec::pop)
            .expect("a recording ends the frame it began");
        add(reads.iter().cloned());
        (found, Reads(reads.into()))
    }

    /// Whether each of `reads` answers here what it answered where it was
    /// made. When they do, they go to any recording under way, as the
    /// reader that holds them reads again what they read.
    pub fn reads_same(&self, reads: &Reads) -> bool {
        let same = reads
            .0
            .iter()
            .all(|read| answered(&read.query, self) == read.answer);
        if same && DEPTH.get() > 0 {
            add(reads.0.iter().cloned());
        }
        same
    }

    /// `reads`, which a reader reads again where they were made, go to any
    /// recording under way.
    pub fn read_again(reads: &Reads) {
        if DEPTH.get() > 0 {
            add(reads.0.iter().cloned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Registry;

    #[test]
    fn a_recording_holds_what_each_query_answered_and_its_outer_one_holds_it_too() {
        let registry = Registry::new();
        let ((), outer) = Registry::recording(|| {
            let ((), inner) = Registry::recording(|| {
                let _ = registry.type_("shapes::Square");
            });
            assert!(registry.reads_same(&inner), "nothing changed");
        });
        assert!(registry.reads_same(&outer));
        assert!(
            format!("{outer:?}") != "Reads(0)",
            "the outer recording holds the inner one's query"
        );
        let ((), none) = Registry::recording(|| {});
        assert_eq!(format!("{none:?}"), "Reads(0)");
    }
}
