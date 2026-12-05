//! A call site's own resolution (D1148.1 step 6). A call resolves its
//! function by hashing its name with its arguments' types and probing the
//! evaluation's cache. A site keeps what it resolved to with the
//! generation it resolved in and its arguments' types, so the next call
//! from it in that generation, with arguments of those types, reuses it
//! without hashing or probing.
//!
//! The generation is the engine and the modules of script functions the
//! call sees. A save gives the program new modules (D553), so a call
//! from a body the save kept, as a cell whose inputs changed, resolves
//! again.
//!
//! The first resolution a site completes is settled: read without a lock
//! and lent, not copied, to each call that matches it. A later
//! generation's resolution is kept under the lock.

use super::FnResolutionCacheEntry;
use crate::func::{Locked, Shared};
use crate::{Engine, FnArgsVec, Module, SharedModule, StaticVec};
use std::any::TypeId;
use std::borrow::Cow;
use std::sync::{OnceLock, Weak};

/// What one call site resolved to, and where (the module's doc).
#[derive(Debug, Default)]
pub struct Site {
    /// The first resolution the site completed: a script function, or a
    /// native one where it names no script function.
    settled: OnceLock<Resolution>,
    /// The latest resolution, complete or not.
    kept: Locked<Option<Resolution>>,
}

/// A site's resolution in one generation.
#[derive(Debug, Clone)]
struct Resolution {
    generation: Generation,
    /// The script function the call names, once looked up, with its
    /// receiver's type for a method call: `None` when it names none.
    script: Option<(Option<TypeId>, Option<FnResolutionCacheEntry>)>,
    /// The native function, with the arguments' types it was resolved for.
    native: Option<(FnArgsVec<TypeId>, Option<FnResolutionCacheEntry>)>,
}

/// The engine and the modules of script functions a call sees. Each
/// module is held weakly, so no other module takes its address while the
/// site remembers it.
#[derive(Debug, Clone)]
struct Generation {
    engine: usize,
    lib: StaticVec<Weak<Module>>,
    imports: usize,
}

impl Generation {
    fn new(engine: &Engine, lib: &[SharedModule], imports: usize) -> Self {
        Self {
            engine: std::ptr::from_ref(engine) as usize,
            lib: lib.iter().map(Shared::downgrade).collect(),
            imports,
        }
    }

    fn is(&self, engine: &Engine, lib: &[SharedModule], imports: usize) -> bool {
        self.engine == std::ptr::from_ref(engine) as usize
            && self.imports == imports
            && self.lib.len() == lib.len()
            && self
                .lib
                .iter()
                .zip(lib)
                .all(|(kept, module)| std::ptr::eq(kept.as_ptr(), Shared::as_ptr(module)))
    }
}

/// Where a call runs: its engine, the modules of script functions it
/// sees, and how many modules are imported.
#[derive(Clone, Copy)]
pub(crate) struct Seen<'a> {
    pub(crate) engine: &'a Engine,
    pub(crate) lib: &'a [SharedModule],
    pub(crate) imports: usize,
}

impl Site {
    /// The script function this site resolved to where `seen`, for a
    /// method call's receiver of type `receiver`, if it has looked one up
    /// there: `Some(None)` when it names none. A method resolves by its
    /// receiver's type name, which its type fixes.
    pub(crate) fn script(
        &self,
        seen: Seen<'_>,
        receiver: Option<TypeId>,
    ) -> Option<Option<Cow<'_, FnResolutionCacheEntry>>> {
        if let Some(settled) = self.settled(seen)
            && let Some((kept, entry)) = &settled.script
            && *kept == receiver
        {
            return Some(entry.as_ref().map(Cow::Borrowed));
        }
        let kept = self.kept.read().ok()?;
        let resolution = kept.as_ref()?;
        if !resolution
            .generation
            .is(seen.engine, seen.lib, seen.imports)
        {
            return None;
        }
        match &resolution.script {
            Some((kept, entry)) if *kept == receiver => Some(entry.clone().map(Cow::Owned)),
            _ => None,
        }
    }

    /// The settled resolution, if it is of the generation `seen`.
    fn settled(&self, seen: Seen<'_>) -> Option<&Resolution> {
        self.settled
            .get()
            .filter(|settled| settled.generation.is(seen.engine, seen.lib, seen.imports))
    }

    /// Keep `entry`, the script function this site resolved to where
    /// `seen` for a receiver of type `receiver`.
    pub(crate) fn keep_script(
        &self,
        seen: Seen<'_>,
        receiver: Option<TypeId>,
        entry: Option<FnResolutionCacheEntry>,
    ) {
        self.update(seen, |resolution| {
            resolution.script = Some((receiver, entry))
        });
    }

    /// The native function this site resolved to where `seen`, for
    /// arguments of `types`, if it has looked one up for them there.
    pub(crate) fn native(
        &self,
        seen: Seen<'_>,
        types: &[TypeId],
    ) -> Option<Option<Cow<'_, FnResolutionCacheEntry>>> {
        if let Some(settled) = self.settled(seen)
            && let Some((kept, entry)) = &settled.native
            && kept.as_slice() == types
        {
            return Some(entry.as_ref().map(Cow::Borrowed));
        }
        let kept = self.kept.read().ok()?;
        let resolution = kept.as_ref()?;
        if !resolution
            .generation
            .is(seen.engine, seen.lib, seen.imports)
        {
            return None;
        }
        match &resolution.native {
            Some((kept, entry)) if kept.as_slice() == types => Some(entry.clone().map(Cow::Owned)),
            _ => None,
        }
    }

    /// The native function this site settled on where `seen`, for
    /// arguments of `types`, when the call reaches it: the site names no
    /// script function for a receiver of type `receiver`, or `named` is
    /// false, the call naming native functions only.
    pub(crate) fn settled_native(
        &self,
        seen: Seen<'_>,
        named: bool,
        receiver: Option<TypeId>,
        types: impl Iterator<Item = TypeId>,
    ) -> Option<&FnResolutionCacheEntry> {
        let settled = self.settled(seen)?;
        if named && !matches!(settled.script, Some((kept, None)) if kept == receiver) {
            return None;
        }
        match &settled.native {
            Some((kept, Some(entry))) if kept.iter().copied().eq(types) => Some(entry),
            _ => None,
        }
    }

    /// Keep `entry`, the native function this site resolved to where
    /// `seen` for arguments of `types`.
    pub(crate) fn keep_native(
        &self,
        seen: Seen<'_>,
        types: FnArgsVec<TypeId>,
        entry: Option<FnResolutionCacheEntry>,
    ) {
        self.update(seen, |resolution| resolution.native = Some((types, entry)));
    }

    /// Change this site's resolution where `seen` with `change`, starting
    /// it anew when it was another generation's, and settle it once it is
    /// complete, when no resolution is settled yet.
    fn update(&self, seen: Seen<'_>, change: impl FnOnce(&mut Resolution)) {
        let Ok(mut kept) = self.kept.write() else {
            return;
        };
        let current = kept.as_ref().is_some_and(|resolution| {
            resolution
                .generation
                .is(seen.engine, seen.lib, seen.imports)
        });
        if !current {
            *kept = Some(Resolution {
                generation: Generation::new(seen.engine, seen.lib, seen.imports),
                script: None,
                native: None,
            });
        }
        if let Some(resolution) = kept.as_mut() {
            change(resolution);
            let complete =
                resolution.native.is_some() || matches!(resolution.script, Some((_, Some(_))));
            if complete && self.settled.get().is_none() {
                let _ = self.settled.set(resolution.clone());
            }
        }
    }
}

/// A copy of a site starts with nothing resolved.
impl Clone for Site {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// What a site resolved to is no part of the call's identity.
impl std::hash::Hash for Site {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

#[cfg(test)]
mod tests {
    use crate::{Engine, Scope};

    /// A save that changes the function a kept body calls: the body's call
    /// site resolved to the old function, and the next call, in the new
    /// generation, runs the new one.
    #[test]
    fn a_save_changes_what_a_kept_call_resolves_to() {
        let engine = Engine::new();
        let first = crate::package::Compiler::new(&engine)
            .compile("fn helper() -> i64 { 1 } fn run() -> i64 { helper() }")
            .unwrap();
        for _ in 0..3 {
            let ran = engine.call_fn::<i64>(&mut Scope::new(), &first, "run", ());
            assert_eq!(ran.unwrap(), 1);
        }
        let saved = first.merge(
            &crate::package::Compiler::new(&engine)
                .compile("fn helper() -> i64 { 2 }")
                .unwrap(),
        );
        let ran = engine.call_fn::<i64>(&mut Scope::new(), &saved, "run", ());
        assert_eq!(ran.unwrap(), 2);
        let ran = engine.call_fn::<i64>(&mut Scope::new(), &first, "run", ());
        assert_eq!(ran.unwrap(), 1);
    }

    /// One method site whose receivers are of two types: the site settles
    /// on the first, and a call with the other resolves its own method
    /// each time, before and after the first's again.
    #[test]
    fn a_settled_method_site_resolves_another_receivers_method() {
        let engine = Engine::new();
        let ast = crate::package::Compiler::new(&engine)
            .compile(
                "struct A { n: i64 } struct B { n: i64 } \
                 trait Area { fn area(&self) -> i64; } \
                 impl Area for A { fn area(&self) -> i64 { self.n } } \
                 impl Area for B { fn area(&self) -> i64 { self.n * 2 } } \
                 fn of<T: Area>(t: &T) -> i64 { t.area() } \
                 fn run() -> i64 { of(&A { n: 1 }) + of(&B { n: 10 }) + of(&A { n: 100 }) + of(&B { n: 1000 }) }",
            )
            .unwrap();
        for _ in 0..3 {
            let ran = engine.call_fn::<i64>(&mut Scope::new(), &ast, "run", ());
            assert_eq!(ran.unwrap(), 2121);
        }
    }

    /// A save that changes a struct's fields: the next construction and
    /// method call check against the new schema, not one an earlier
    /// generation's calls found.
    #[test]
    fn a_save_that_changes_a_structs_fields_is_checked_against_them() {
        let engine = Engine::new();
        let first = crate::package::Compiler::new(&engine)
            .compile(
                "struct Size { width: i64 } \
                 impl Size { fn area(&self) -> i64 { self.width } } \
                 fn run() -> i64 { Size { width: 3 }.area() }",
            )
            .unwrap();
        for _ in 0..3 {
            let ran = engine.call_fn::<i64>(&mut Scope::new(), &first, "run", ());
            assert_eq!(ran.unwrap(), 3);
        }
        let saved = first.merge(
            &crate::package::Compiler::new(&engine)
                .compile(
                    "struct Size { width: i64, height: i64 } \
                     impl Size { fn area(&self) -> i64 { self.width * self.height } } \
                     fn run() -> i64 { Size { width: 3, height: 4 }.area() }",
                )
                .unwrap(),
        );
        for _ in 0..3 {
            let ran = engine.call_fn::<i64>(&mut Scope::new(), &saved, "run", ());
            assert_eq!(ran.unwrap(), 12);
        }
    }
}
