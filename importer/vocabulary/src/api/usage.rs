//! The count of what a graph retains: the items and bytes each part of it
//! owns, charged once for what several parts share.

use std::sync::Arc;

use super::{identity, ledger};

/// An account's charge: items and bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Usage {
    /// The items charged.
    pub items: usize,
    /// The bytes charged.
    pub bytes: usize,
}

/// Allocation-free recursive ownership audit for an immutable Graph.
///
/// Fixed-size values are charged by the containing slice or box. Every
/// semantic node and owned string is one retained item; dynamically owned
/// storage contributes its exact byte length. A compiler unit is charged
/// once, where an identity first names it: every identity of one unit
/// shares it, as a stored graph's identities read back share each unit of
/// its table (#2166). A re-export hop is charged once the same way, where
/// an export first names it (#2169).
pub struct Retained {
    items: usize,
    bytes: usize,
    category: RetainedCategory,
    categories: [Usage; RetainedCategory::COUNT],
    /// The allocations of the units charged so far.
    allocations: std::collections::BTreeSet<*const identity::Unit>,
    /// The units charged so far. Two allocations of one unit are one
    /// unit, so a graph is charged the same whichever its identities share.
    units: std::collections::BTreeSet<Arc<identity::Unit>>,
    /// The allocations of the re-export hops charged so far.
    hop_allocations: std::collections::BTreeSet<*const ledger::Hop>,
    /// The re-export hops charged so far, each once, as for units.
    hops: std::collections::BTreeSet<Arc<ledger::Hop>>,
}

/// The part of a graph a charge counts toward.
#[derive(Clone, Copy)]
pub enum RetainedCategory {
    Context,
    Invocation,
    Definition,
    Kind,
    Type,
    Predicate,
    Generic,
    Instantiation,
    Export,
    Implementation,
    Support,
    Anonymous,
    Canonical,
}

impl RetainedCategory {
    const COUNT: usize = 13;

    const fn index(self) -> usize {
        self as usize
    }
}

impl Retained {
    /// An audit that has charged nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            items: 0,
            bytes: 0,
            category: RetainedCategory::Context,
            categories: [Usage { items: 0, bytes: 0 }; RetainedCategory::COUNT],
            allocations: std::collections::BTreeSet::new(),
            units: std::collections::BTreeSet::new(),
            hop_allocations: std::collections::BTreeSet::new(),
            hops: std::collections::BTreeSet::new(),
        }
    }

    /// Charge `unit` the first time an identity names it.
    pub fn unit(&mut self, unit: &Arc<identity::Unit>) -> Option<()> {
        if !self.allocations.insert(Arc::as_ptr(unit)) || !self.units.insert(Arc::clone(unit)) {
            return Some(());
        }
        unit.retain(self)
    }

    /// Charge `hop` the first time an export names it.
    pub fn hop(&mut self, hop: &Arc<ledger::Hop>) -> Option<()> {
        if !self.hop_allocations.insert(Arc::as_ptr(hop)) || !self.hops.insert(Arc::clone(hop)) {
            return Some(());
        }
        hop.retain(self)
    }

    /// Charge one item.
    pub fn node(&mut self) -> Option<()> {
        self.items = self.items.checked_add(1)?;
        let category = &mut self.categories[self.category.index()];
        category.items = category.items.checked_add(1)?;
        Some(())
    }

    /// Charge `bytes` bytes.
    pub fn bytes(&mut self, bytes: usize) -> Option<()> {
        self.bytes = self.bytes.checked_add(bytes)?;
        let category = &mut self.categories[self.category.index()];
        category.bytes = category.bytes.checked_add(bytes)?;
        Some(())
    }

    /// Charge what `retain` charges to `category`.
    pub fn category<T>(
        &mut self,
        category: RetainedCategory,
        retain: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        let previous = self.category;
        self.category = category;
        let result = retain(self);
        self.category = previous;
        result
    }

    /// Charge an owned string: one item and its bytes.
    pub fn string(&mut self, value: &str) -> Option<()> {
        self.node()?;
        self.bytes(value.len())
    }

    /// Charge the bytes `values` holds in place.
    pub fn slice<T>(&mut self, values: &[T]) -> Option<()> {
        self.bytes(std::mem::size_of_val(values))
    }

    /// Charge one boxed `T`'s bytes.
    pub fn boxed<T>(&mut self) -> Option<()> {
        self.bytes(std::mem::size_of::<T>())
    }

    /// What has been charged in all.
    #[must_use]
    pub const fn usage(&self) -> Usage {
        Usage {
            items: self.items,
            bytes: self.bytes,
        }
    }

    /// What has been charged to `category`.
    #[must_use]
    pub const fn charged(&self, category: RetainedCategory) -> Usage {
        self.categories[category.index()]
    }

    /// The sum of every category's charge, which is [`Self::usage`] when
    /// each charge counted toward one category.
    #[must_use]
    pub fn categories_sum(&self) -> Option<Usage> {
        self.categories
            .iter()
            .try_fold(Usage { items: 0, bytes: 0 }, |sum, category| {
                Some(Usage {
                    items: sum.items.checked_add(category.items)?,
                    bytes: sum.bytes.checked_add(category.bytes)?,
                })
            })
    }
}

impl Default for Retained {
    fn default() -> Self {
        Self::new()
    }
}
