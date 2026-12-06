//! The account the API graph's transformations charge.

use super::{Error, Result};

/// What the API graph's transformations hold and allocate, in items and
/// bytes, with the work they sort and convert along the way.
///
/// A charge never refuses for its size: no figure caps a graph. Only a
/// genuine failure, an allocator failure or a count that overflows, latches
/// the account, and a latched account refuses every later charge.
#[derive(Debug, Default)]
pub struct Account {
    items: usize,
    bytes: usize,
    sort_keys: usize,
    conversions: usize,
    refused: bool,
}

impl Account {
    /// What a latched account names as the charge it refuses.
    pub const REFUSED: &'static str = "canonical allocation account";

    /// An empty account.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            items: 0,
            bytes: 0,
            sort_keys: 0,
            conversions: 0,
            refused: false,
        }
    }

    /// An empty account for one worker of this one, latched when this one
    /// is: [`Self::absorb`] gives its charges back.
    #[must_use]
    pub const fn worker(&self) -> Self {
        Self {
            refused: self.refused,
            ..Self::new()
        }
    }

    /// The items and bytes charged.
    #[must_use]
    pub const fn usage(&self) -> (usize, usize) {
        (self.items, self.bytes)
    }

    /// The sort keys and temporary conversions counted.
    #[must_use]
    pub const fn work(&self) -> (usize, usize) {
        (self.sort_keys, self.conversions)
    }

    /// Whether a genuine failure has latched this account.
    #[must_use]
    pub const fn is_refused(&self) -> bool {
        self.refused
    }

    /// Latch this account, as a genuine failure would.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn refuse(&mut self) {
        self.refused = true;
    }

    /// Admit more work: a latched account does none.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] once the account is latched.
    pub const fn admit(&self) -> Result<()> {
        if self.refused {
            Err(Error::Refused {
                operation: Self::REFUSED,
            })
        } else {
            Ok(())
        }
    }

    /// Charge `amount` items.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when the account is latched, or when the count
    /// overflows, which latches it.
    pub fn items(&mut self, amount: usize) -> Result<()> {
        self.charge(amount, 0)
    }

    /// Charge `amount` bytes.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when the account is latched, or when the count
    /// overflows, which latches it.
    pub fn bytes(&mut self, amount: usize) -> Result<()> {
        self.charge(0, amount)
    }

    /// Charge `items` and `bytes` together: neither is charged when either
    /// count overflows.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when the account is latched, or when a count
    /// overflows, which latches it.
    pub fn charge(&mut self, items: usize, bytes: usize) -> Result<()> {
        self.admit()?;
        let Some(items) = self.items.checked_add(items) else {
            return Err(self.overflow("canonical allocation items"));
        };
        let Some(bytes) = self.bytes.checked_add(bytes) else {
            return Err(self.overflow("canonical allocation bytes"));
        };
        self.items = items;
        self.bytes = bytes;
        Ok(())
    }

    /// Charge `amount` items and reserve room for them in `values`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] as [`Self::items`] does, or
    /// [`Error::Allocation`] when the allocator fails, which latches the
    /// account.
    pub fn reserve<T>(&mut self, values: &mut Vec<T>, amount: usize) -> Result<()> {
        self.items(amount)?;
        values
            .try_reserve_exact(amount)
            .map_err(|source| self.allocation_failure("owned container allocation", source))
    }

    /// A copy of `value`, charged one item and its length.
    ///
    /// # Errors
    ///
    /// As [`Self::reserve`].
    pub fn owned(&mut self, value: &str) -> Result<Box<str>> {
        self.items(1)?;
        self.bytes(value.len())?;
        let mut owned = String::new();
        owned
            .try_reserve_exact(value.len())
            .map_err(|source| self.allocation_failure("owned string allocation", source))?;
        owned.push_str(value);
        Ok(owned.into_boxed_str())
    }

    /// An allocator failure while allocating `operation`: it latches the
    /// account.
    pub fn allocation_failure(
        &mut self,
        operation: &'static str,
        source: std::collections::TryReserveError,
    ) -> Error {
        self.refused = true;
        Error::Allocation { operation, source }
    }

    /// Count `amount` keys sorted.
    pub const fn sort_keys(&mut self, amount: usize) {
        self.sort_keys = self.sort_keys.saturating_add(amount);
    }

    /// Count `amount` temporary conversions.
    pub const fn temporary_conversions(&mut self, amount: usize) {
        self.conversions = self.conversions.saturating_add(amount);
    }

    /// Add what a [`worker`](Self::worker) of this account charged, as
    /// though this account had charged it, and its latch.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when a count overflows, which latches the account.
    pub fn absorb(&mut self, worker: Self) -> Result<()> {
        self.refused |= worker.refused;
        let Some(items) = self.items.checked_add(worker.items) else {
            return Err(self.overflow("canonical allocation items"));
        };
        let Some(bytes) = self.bytes.checked_add(worker.bytes) else {
            return Err(self.overflow("canonical allocation bytes"));
        };
        self.items = items;
        self.bytes = bytes;
        self.sort_keys(worker.sort_keys);
        self.temporary_conversions(worker.conversions);
        Ok(())
    }

    /// A count that overflowed: a genuine failure, which latches the
    /// account.
    fn overflow(&mut self, operation: &'static str) -> Error {
        self.refused = true;
        Error::Refused { operation }
    }
}
