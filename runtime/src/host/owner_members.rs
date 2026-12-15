//! The paths of an imported type that hold an associated item by its
//! name, remembered for as long as the registry is unchanged.

use super::path;
use super::type_def::import::Identity;
use crate::ImmutableString;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// For each imported type and member name already asked, the paths of the
/// type, in the order the registry lists them, under which the member is
/// held. A program's bodies ask the same member of the same type again
/// and again, and each answer reads every path of the type in every
/// facade. A registry that changes forgets them all ([`Self::forget`]).
#[derive(Default)]
pub(super) struct OwnerMembers(Mutex<BTreeMap<(Identity, ImmutableString), Box<[path::Path]>>>);

impl OwnerMembers {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    /// The paths of `identity` that hold `member`, as `find` gives them
    /// the first time they are asked.
    pub(super) fn holding(
        &self,
        identity: Identity,
        member: &ImmutableString,
        find: impl FnOnce() -> Box<[path::Path]>,
    ) -> Box<[path::Path]> {
        let key = (identity, member.clone());
        if let Some(found) = self.remembered().get(&key) {
            return found.clone();
        }
        let found = find();
        self.remembered().insert(key, found.clone());
        found
    }

    /// Drop every answer, as the registry they were read from changes.
    pub(super) fn forget(&mut self) {
        self.0
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn remembered(
        &self,
    ) -> std::sync::MutexGuard<'_, BTreeMap<(Identity, ImmutableString), Box<[path::Path]>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A copy of a registry asks its own questions again.
impl Clone for OwnerMembers {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for OwnerMembers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("OwnerMembers")
    }
}
