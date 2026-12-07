//! System caches.

use crate::func::{RawrFunc, StraightHashMap};
use crate::types::BloomFilterU64;
use crate::{Dynamic, ImmutableString, Scope, StaticVec};

/// _(internals)_ An entry in a function resolution cache.
/// Exported under the `internals` feature only.
#[derive(Debug, Clone)]
pub struct FnResolutionCacheEntry {
    /// Function.
    pub func: RawrFunc,
    /// Optional source.
    pub source: Option<ImmutableString>,
}

/// _(internals)_ A function resolution cache with a bloom filter.
/// Exported under the `internals` feature only.
///
/// The [bloom filter][`BloomFilterU64`] is used to rapidly check whether a function hash has never been encountered.
/// It enables caching a hash only during the second encounter to avoid "one-hit wonders".
#[derive(Debug, Clone, Default)]
pub struct FnResolutionCache {
    /// Hash map containing cached functions.
    pub dict: StraightHashMap<Option<FnResolutionCacheEntry>>,
    /// Bloom filter to avoid caching "one-hit wonders".
    ///
    /// Default to 64 bytes (512 bits) which hopefully is enough for different function calls in a script.
    pub bloom_filter: BloomFilterU64<64>,
}

impl FnResolutionCache {
    /// Clear the [`FnResolutionCache`].
    #[inline(always)]
    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.dict.clear();
        self.bloom_filter.clear();
    }
}

/// _(internals)_ A type containing system-wide caches.
/// Exported under the `internals` feature only.
///
/// The following caches are contained inside this type:
/// * A stack of [function resolution caches][FnResolutionCache]
#[derive(Debug, Clone, Default)]
pub struct Caches {
    fn_resolution: StaticVec<FnResolutionCache>,
    kept: Kept,
}

/// How many of each container ended calls left [`Kept`] holds.
const KEPT: usize = 64;

/// The empty scopes and operand stacks ended script calls left, which the
/// evaluation's next calls take, so a call allocates neither.
#[derive(Default)]
struct Kept {
    scopes: Vec<Scope<'static>>,
    operands: Vec<Vec<Dynamic>>,
}

/// A copy of the caches keeps no containers: they are only room.
impl Clone for Kept {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Kept")
            .field("scopes", &self.scopes.len())
            .field("operands", &self.operands.len())
            .finish()
    }
}

impl Caches {
    /// Create an empty [`Caches`].
    #[inline(always)]
    #[must_use]
    pub fn new() -> Self {
        Self {
            fn_resolution: StaticVec::new(),
            kept: Kept {
                scopes: Vec::new(),
                operands: Vec::new(),
            },
        }
    }
    /// Get the number of function resolution cache(s) in the stack.
    #[inline(always)]
    #[must_use]
    pub fn fn_resolution_caches_len(&self) -> usize {
        self.fn_resolution.len()
    }
    /// Get a mutable reference to the current function resolution cache.
    ///
    /// A new function resolution cache is pushed onto the stack if the stack is empty.
    #[inline]
    #[must_use]
    pub fn fn_resolution_cache_mut(&mut self) -> &mut FnResolutionCache {
        // Push a new function resolution cache if the stack is empty
        if self.fn_resolution.is_empty() {
            self.push_fn_resolution_cache();
        }
        self.fn_resolution.last_mut().unwrap()
    }
    /// Push an empty function resolution cache onto the stack and make it current.
    #[inline(always)]
    pub fn push_fn_resolution_cache(&mut self) {
        self.fn_resolution.push(<_>::default());
    }
    /// Rewind the function resolution caches stack to a particular size.
    #[inline(always)]
    pub fn rewind_fn_resolution_caches(&mut self, len: usize) {
        self.fn_resolution.truncate(len);
    }
    /// An empty scope for a script call: one an ended call left, or a new
    /// one.
    pub(crate) fn take_scope(&mut self) -> Scope<'static> {
        self.kept.scopes.pop().unwrap_or_default()
    }
    /// Keep `scope`, which an ended call ran in, emptied, for a later
    /// call.
    pub(crate) fn keep_scope(&mut self, mut scope: Scope<'static>) {
        if self.kept.scopes.len() < KEPT {
            scope.rewind(0);
            self.kept.scopes.push(scope);
        }
    }
    /// An empty operand stack for a slot frame: one an ended frame left,
    /// or a new one.
    pub(crate) fn take_operands(&mut self) -> Vec<Dynamic> {
        self.kept
            .operands
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(16))
    }
    /// Keep `operands`, an ended slot frame's, emptied, for a later frame.
    pub(crate) fn keep_operands(&mut self, mut operands: Vec<Dynamic>) {
        if self.kept.operands.len() < KEPT {
            operands.clear();
            self.kept.operands.push(operands);
        }
    }
}
