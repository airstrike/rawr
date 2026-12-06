//! The paths whose changes can invalidate a native proof.

use std::path::PathBuf;

/// One filesystem identity whose changes can invalidate a native proof.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Watch {
    /// Observe one exact file or currently absent path through its parent.
    Exact(PathBuf),
    /// Observe a recursively captured package or declared-input tree.
    Tree(PathBuf),
}
