//! What a program's lowering reads of its own crate's facades, entry by
//! entry (#1725): each entry digested on its own, with the names that
//! reach it and the names it writes, and a digest of what no name reaches,
//! which every source reads. A held facade's image makes it
//! (`host::Source::outline`), and a runner keeps it on disk at its `Key`
//! for the next runner of the same image (#1755).

/// The entries of a program's own facades, and what every source reads of
/// them.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Outline {
    entries: Box<[Entry]>,
    everywhere: [u8; 32],
}

/// One entry of a facade: a type, the items at one path, a re-export, a
/// trait header or an impl.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Entry {
    digest: [u8; 32],
    /// The names that reach it.
    names: Box<[Box<str>]>,
    /// The names it writes, which a source that reaches it reaches too.
    writes: Box<[Box<str>]>,
    /// The module its paths are in, a method's owner's, when they are all
    /// in one and its paths' names reach it: a source outside that module
    /// names it only through a path or an import (#1886).
    module: Option<Box<str>>,
    /// Whether its paths' names reach it, rather than each name it writes,
    /// as an impl's do.
    declared: bool,
}

/// How a source reaches an entry.
#[derive(Clone, Copy)]
pub(crate) enum Reached {
    /// By the last segment of each of its paths.
    Declared,
    /// By each name it writes.
    Written,
}

/// What an outline is made of: its facades, in order, each by its root
/// and the digest of everything its image holds. Two sets of facades with
/// one key have one outline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key([u8; 32]);

impl Outline {
    /// The outline of `entries`, with `everywhere` the digest of what no
    /// name reaches.
    pub(crate) fn new(entries: Box<[Entry]>, everywhere: [u8; 32]) -> Self {
        Self {
            entries,
            everywhere,
        }
    }

    /// Each entry, in the facades' order.
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// What every source reads of the facades.
    pub(crate) fn everywhere(&self) -> &[u8; 32] {
        &self.everywhere
    }
}

impl Entry {
    /// The entry of `digest`, which the `names` reach as `reached` says,
    /// writing `writes`, in `module` when its paths are all in one.
    pub(crate) fn new(
        digest: [u8; 32],
        names: Box<[Box<str>]>,
        writes: Box<[Box<str>]>,
        module: Option<Box<str>>,
        reached: Reached,
    ) -> Self {
        Self {
            digest,
            names,
            writes,
            module,
            declared: matches!(reached, Reached::Declared),
        }
    }

    pub(crate) fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(AsRef::as_ref)
    }

    pub(crate) fn writes(&self) -> impl Iterator<Item = &str> {
        self.writes.iter().map(AsRef::as_ref)
    }

    /// The module its paths are in, when its paths' names reach it and
    /// they are all in one.
    pub(crate) fn module(&self) -> Option<&str> {
        self.module.as_deref()
    }

    /// Whether its paths' names reach it: an impl is reached by each name
    /// it writes.
    pub(crate) const fn declared(&self) -> bool {
        self.declared
    }
}

impl Key {
    /// The key whose digest is `digest`.
    pub(crate) const fn new(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    pub(crate) const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
