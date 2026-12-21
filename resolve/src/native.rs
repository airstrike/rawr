//! Bounded provenance for a terminal miss against retained native metadata.

use super::Error;
use rawr_runtime::{host, program, ImmutableString, Span};
use std::collections::BTreeMap;
use std::mem::{self, discriminant, size_of, Discriminant};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// One compilation's exact declared Rust roots and at most one failed lookup.
/// This is diagnostic provenance, never executable authority. Its compile
/// makes it and reads it on the one thread it runs on: what another thread
/// lowers of the program records in a capture of its own
/// ([`Capture::apart`]), which joins this one in the program's order
/// ([`Capture::join`]).
pub struct Capture {
    aliases: Arc<[ImmutableString]>,
    terminal: Mutex<Terminal>,
    /// The roots each kept resolution under way asked of `aliases`,
    /// innermost last ([`Capture::asking`]).
    askers: Mutex<Vec<Roots>>,
}

/// The roots a resolution asked whether the manifest declares, each with
/// what it found: what a kept resolution reads of the roots, rather than
/// the whole set (D1167.2, #2698).
#[derive(Clone, Default)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Roots(BTreeMap<ImmutableString, bool>);

impl Roots {
    /// These roots and `other`'s, each root `other` asked with what it
    /// found there.
    #[must_use]
    pub fn merged(mut self, other: Self) -> Self {
        self.0.extend(other.0);
        self
    }
}

/// The misses recorded so far: how many, and the last.
#[derive(Clone, Copy, Default)]
struct Terminal {
    recorded: usize,
    last: Option<Miss>,
}

/// A failed lookup's place and kind.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Miss {
    source: program::source::Id,
    span: Span,
    kind: Discriminant<Error>,
    /// What it did to a type the running build holds natively, when it
    /// missed that structural row, which a save never prepares for
    /// (D1157.3): "lending this field mutably (`&mut`)".
    resident: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub struct Site<'a> {
    capture: &'a Capture,
    source: program::source::Id,
    /// Whether the scope it is in binds a name of its own over a crate's,
    /// which a path starting at that name then names.
    shadowed: Option<&'a dyn Fn(&str) -> bool>,
}

impl Capture {
    /// The capture of a compile whose entry package's manifest names the
    /// crates `aliases`, charged to `allocation`.
    pub fn new<'a>(
        aliases: impl ExactSizeIterator<Item = &'a ImmutableString> + Clone,
        allocation: &mut impl host::ImportAllocation,
    ) -> Result<Arc<Self>, rawr_import_vocabulary::Error> {
        let bytes = aliases
            .len()
            .checked_mul(size_of::<ImmutableString>())
            .and_then(|bytes| bytes.checked_add(size_of::<Self>() + 2 * size_of::<usize>()))
            .and_then(|bytes| {
                aliases
                    .clone()
                    .try_fold(bytes, |bytes, alias| bytes.checked_add(alias.len()))
            });
        allocation
            .retain_checked(aliases.len().checked_add(1), bytes)
            .map_err(crate::imported_refusal)?;
        let mut kept = Vec::new();
        kept.try_reserve_exact(aliases.len())
            .map_err(|_| rawr_import_vocabulary::Error::Allocation)?;
        kept.extend(aliases.cloned());
        Ok(Arc::new(Self {
            aliases: kept.into(),
            terminal: Mutex::default(),
            askers: Mutex::default(),
        }))
    }

    /// A capture of the same roots that has recorded nothing: what one
    /// body's lowering records its misses in while other bodies' lowerings
    /// run beside it.
    #[must_use]
    pub fn apart(&self) -> Self {
        Self {
            aliases: Arc::clone(&self.aliases),
            terminal: Mutex::default(),
            askers: Mutex::default(),
        }
    }

    /// Record the misses `apart` recorded ([`Capture::apart`]) after this
    /// one's, as its lowering would have recorded them here.
    pub fn join(&self, apart: &Self) {
        let theirs = *apart.terminal();
        let mut terminal = self.terminal();
        terminal.recorded += theirs.recorded;
        if theirs.last.is_some() {
            terminal.last = theirs.last;
        }
    }

    /// The misses recorded so far, which a panic elsewhere leaves whole.
    fn terminal(&self) -> MutexGuard<'_, Terminal> {
        self.terminal.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The askers under way, which a panic elsewhere leaves whole.
    fn askers(&self) -> MutexGuard<'_, Vec<Roots>> {
        self.askers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn at(&self, source: program::source::Id) -> Site<'_> {
        Site {
            capture: self,
            source,
            shadowed: None,
        }
    }

    /// Only the error that actually escapes this same pass can classify a miss.
    /// Successful/speculative lookups and different diagnostics cannot inherit it.
    pub fn matches(&self, source: program::source::Id, error: &Error) -> bool {
        self.terminal()
            .last
            .is_some_and(|miss| miss.is(source, error))
    }

    /// What the error that escapes did, when it is a miss of a structural
    /// row of a resident type ([`Site::record_resident`]).
    pub fn resident(&self, source: program::source::Id, error: &Error) -> Option<&'static str> {
        self.terminal()
            .last
            .filter(|miss| miss.is(source, error))
            .and_then(|miss| miss.resident)
    }

    /// The miss recorded for `error` is the miss of `restated`, the error
    /// the pass reports for it instead: rustc names a path's unknown type
    /// at the path's last segment.
    pub fn restate(&self, source: program::source::Id, error: &Error, restated: &Error) {
        if let Some(miss) = self.terminal().last.as_mut()
            && miss.is(source, error)
        {
            miss.span = restated.primary_span();
            miss.kind = discriminant(restated);
        }
    }

    /// What `ask` gives, with each root it asked whether the manifest
    /// declares and what it found (D1167.2).
    pub fn asking<T>(&self, ask: impl FnOnce() -> T) -> (T, Roots) {
        /// Takes the asker back off, as `ask` ends or unwinds.
        struct Asker<'c>(&'c Capture);

        impl Drop for Asker<'_> {
            fn drop(&mut self) {
                self.0.askers().pop();
            }
        }

        self.askers().push(Roots::default());
        let asker = Asker(self);
        let value = ask();
        let roots = self.askers().last_mut().map(mem::take).unwrap_or_default();
        drop(asker);
        (value, roots)
    }

    /// Whether each of `roots` is declared as it was when it was asked: a
    /// resolution under way that reuses the one that asked them asks them
    /// too. Else the first root whose answer differs.
    pub fn holds<'r>(&self, roots: &'r Roots) -> Result<(), &'r ImmutableString> {
        if let Some((root, _)) = roots
            .0
            .iter()
            .find(|(root, declared)| self.declares(root) != **declared)
        {
            return Err(root);
        }
        for asker in self.askers().iter_mut() {
            for (root, declared) in &roots.0 {
                asker.0.entry(root.clone()).or_insert(*declared);
            }
        }
        Ok(())
    }

    /// Whether the manifest declares `root`, which each resolution under
    /// way that is kept notes ([`Capture::asking`]).
    fn asked(&self, root: &str) -> bool {
        let declared = self.declares(root);
        let mut askers = self.askers();
        if let Some((innermost, outer)) = askers.split_last_mut()
            && !innermost.0.contains_key(root)
        {
            let root = ImmutableString::from(root);
            for asker in outer {
                asker.0.entry(root.clone()).or_insert(declared);
            }
            innermost.0.insert(root, declared);
        }
        declared
    }

    fn declares(&self, root: &str) -> bool {
        self.aliases.iter().any(|alias| alias == root)
    }

    /// How many misses were recorded so far.
    pub fn recorded(&self) -> usize {
        self.terminal().recorded
    }

    /// The last miss, when one was recorded after the first `recorded`.
    pub fn since(&self, recorded: usize) -> Option<Miss> {
        let terminal = *self.terminal();
        terminal.last.filter(|_| terminal.recorded > recorded)
    }

    /// Record `miss` again, as the resolution that recorded it does when a
    /// later one reuses what it resolved (#1876).
    pub fn replay(&self, miss: &Miss) {
        self.record(*miss);
    }

    fn record(&self, miss: Miss) {
        let mut terminal = self.terminal();
        terminal.recorded += 1;
        terminal.last = Some(miss);
    }
}

impl Miss {
    /// The source the lookup failed in.
    pub const fn source(&self) -> program::source::Id {
        self.source
    }

    /// The same miss in `source`, the id another compile gives its source
    /// (D1167.4).
    #[must_use]
    pub const fn at(self, source: program::source::Id) -> Self {
        Self { source, ..self }
    }

    /// Whether this is the miss of `error` in `source`.
    fn is(&self, source: program::source::Id, error: &Error) -> bool {
        self.source == source
            && self.span == error.primary_span()
            && self.kind == discriminant(error)
    }
}

impl<'a> Site<'a> {
    /// This site in a scope whose own names `shadowed` holds.
    pub fn with_shadowed(mut self, shadowed: &'a dyn Fn(&str) -> bool) -> Self {
        self.shadowed = Some(shadowed);
        self
    }

    pub fn declared_root(&self, root: &str) -> bool {
        !self.shadowed.is_some_and(|shadowed| shadowed(root)) && self.capture.asked(root)
    }

    /// The input is a resolver-produced canonical binding, not source text or
    /// an error message. Its first component is an exact manifest alias.
    pub fn declared_binding(&self, qualified: &str) -> bool {
        qualified
            .split("::")
            .next()
            .is_some_and(|root| self.declared_root(root))
    }

    /// Validate the namespace route of a canonical parsed/resolved path. A
    /// present non-namespace prefix is a wrong-kind source error, not absence.
    pub fn missing_binding(&self, host: &host::Registry, qualified: &str) -> bool {
        self.declared_binding(qualified)
            && host.entry(qualified).is_none()
            && qualified.match_indices("::").all(|(end, _)| {
                matches!(
                    host.entry(&qualified[..end]),
                    None | Some(
                        host::Entry::Module | host::Entry::ModuleItem(_) | host::Entry::Type(_)
                    )
                )
            })
    }

    /// Call only at an actual terminal absence after establishing native origin.
    pub fn record(&self, error: &Error) {
        self.capture.record(Miss {
            source: self.source,
            span: error.primary_span(),
            kind: discriminant(error),
            resident: None,
        });
    }

    /// Record a miss of a structural row of a type the running build
    /// holds natively, `used` naming what the program did: its field,
    /// variant, construction or match, which only code compiled for that
    /// type does (D1157.3).
    pub fn record_resident(&self, error: &Error, used: &'static str) {
        self.capture.record(Miss {
            source: self.source,
            span: error.primary_span(),
            kind: discriminant(error),
            resident: Some(used),
        });
    }
}
