//! The items of an outcome one path rejects (D1208.1). An item and the
//! ledgers under it are classified once, at no path. A path Rawr code
//! can't name rejects the item and each item under it as unnameable, read
//! by its place: the item is place 0, and each associated item follows in
//! order, each before the items under it.

use super::{Error, ImplementationRecord, OutcomeRecord};
use rawr_import_vocabulary::api::model::Span;
use rawr_import_vocabulary::classify::representability::{self, Representability};

/// The items of an outcome one path rejects as unnameable, each by its
/// place and with its rejection.
#[derive(Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Rejections(Box<[Rejection]>);

/// One item of an outcome a path rejects: its place and its rejection.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Rejection {
    pub(super) place: u32,
    pub(super) representability: Representability,
}

impl Rejections {
    /// The rejection of the item at `place`, if it is rejected.
    pub(super) fn get(&self, place: u32) -> Option<&Representability> {
        self.0
            .binary_search_by_key(&place, |rejection| rejection.place)
            .ok()
            .map(|found| &self.0[found].representability)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The rejections of `rejected`, each place with its rejection, in
    /// order of place.
    pub(super) fn new(mut rejected: Vec<Rejection>) -> Self {
        rejected.sort_unstable_by_key(|rejection| rejection.place);
        Self(rejected.into_boxed_slice())
    }
}

/// The rejection of an item whose types Rawr code can't name, declared at
/// `span`.
pub(super) fn unnameable(span: &Span) -> Representability {
    Representability::Rejected(representability::reject::Reason::classification(
        representability::reject::Kind::UnnameableType,
        span.clone(),
    ))
}

/// Give `visit` each associated item of `set` with its place, in order,
/// each before the items under it; `place` is the place before the first.
pub(super) fn walk(
    set: &[ImplementationRecord],
    place: &mut u32,
    visit: &mut impl FnMut(u32, &OutcomeRecord) -> Result<(), Error>,
) -> Result<(), Error> {
    for implementation in set {
        for item in &implementation.associated {
            *place = place.checked_add(1).ok_or(Error::IndexOverflow)?;
            visit(*place, item)?;
            walk(&item.implementations, place, visit)?;
        }
    }
    Ok(())
}

/// How many places `item` and the items under it take.
pub(super) fn places(item: &OutcomeRecord) -> u32 {
    item.implementations
        .iter()
        .flat_map(|implementation| implementation.associated.iter())
        .map(places)
        .fold(1, u32::saturating_add)
}

/// The source of an item at no path: its view places it at the binding
/// that reaches it.
pub(super) fn nowhere_source() -> Span {
    Span::new(Box::default(), 0, 0, 0, 0, 0, 0)
}
