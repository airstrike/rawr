//! A method a crate type misses, looked up as rustc looks it up (D1190):
//! the type's inherent items first, then each trait in scope at the call,
//! then the type's `Deref` target. Only a fact the lookup can't read asks
//! the crates for more; a name nothing can give is rustc's E0599, which
//! asks for nothing.

use super::*;

/// What the lookup of a method of a crate type finds, once the facade
/// holds no item of the name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lookup {
    /// No inherent item, no trait in scope and no `Deref` step can give
    /// it: rustc's E0599, and nothing is demanded.
    Absent,
    /// A fact the lookup needs is unread. The member at the type's path
    /// is demanded, which reads the type's inherent items and its impls'
    /// items of the name.
    Missing(Missing),
}

/// The fact a [`Lookup::Missing`] lacks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Missing {
    /// A trait in scope declares the name: whether it is implemented for
    /// the type, which the type's impls say.
    Impl,
    /// A trait in scope whose functions were never read whole: one a glob
    /// reaches, one an import names that no facade holds, or one whose
    /// list is partial.
    Trait,
    /// Whether the type derefs, or what it derefs to (#762).
    Deref,
}

/// What one import in scope at the call binds, for the lookup.
enum Bound {
    /// No trait of a crate: a type, a function, a module, a std path or
    /// the program's own item.
    Other,
    /// A crate trait that gives the type no method of the name: none of
    /// its functions, read whole, has it, or no crate of the program can
    /// implement it for the type ([`unimplemented`]).
    Nothing,
    /// A crate trait that declares the name and may be implemented for
    /// the type.
    Declares,
    /// Possibly a crate trait whose functions are unread.
    Unread,
}

impl Parser<'_> {
    /// The lookup of `member`, a method the crate type `definition` has no
    /// facade item of, called at `at`. Its inherent names are whole
    /// (D1127.2), so an inherent name is the inherent miss before this.
    pub(super) fn member_lookup(
        &self,
        definition: &rawr_runtime::host::type_def::Definition,
        member: &str,
        at: Span,
    ) -> Lookup {
        let member = rawr_runtime::tokenizer::unraw(member);
        if definition.inherent(member) {
            return Lookup::Missing(Missing::Impl);
        }
        // A std trait of the name may be in scope, by the prelude or an
        // import, and std's impls for a crate type are its crate's.
        if !rawr_runtime::std_table::trait_functions(member).is_empty() {
            return Lookup::Missing(Missing::Impl);
        }
        // The program's own trait in scope that declares it: rawr's own
        // impls decide it, and the crates are asked for nothing new.
        let program = self.models.traits.iter().any(|(name, (_, declared))| {
            declared
                .functions
                .iter()
                .any(|function| function.name.text == member)
                && self.models.crate_trait_in_scope(name)
        });
        if program {
            return Lookup::Missing(Missing::Trait);
        }
        let mut unread = false;
        for bound in self.bound_in_scope(definition, at, member) {
            match bound {
                Bound::Declares => return Lookup::Missing(Missing::Impl),
                Bound::Unread => unread = true,
                Bound::Nothing | Bound::Other => {}
            }
        }
        if unread {
            return Lookup::Missing(Missing::Trait);
        }
        match definition.implemented().map(|own| own.deref()) {
            Some(rawr_runtime::host::type_def::implemented::Deref::Absent) => Lookup::Absent,
            Some(_) | None => Lookup::Missing(Missing::Deref),
        }
    }

    /// What each import in scope at `at` binds, for a lookup of `member`
    /// on the crate type `definition`: the module's and those of the
    /// blocks around `at`.
    fn bound_in_scope(
        &self,
        definition: &rawr_runtime::host::type_def::Definition,
        at: Span,
        member: &str,
    ) -> Vec<Bound> {
        let Some(imports) = self.models.lexical.get(&self.models.context) else {
            return Vec::new();
        };
        let mut bound = Vec::new();
        for used in imports.iter() {
            if used
                .scope
                .is_some_and(|scope| !(scope.start() <= at.start() && at.end() <= scope.end()))
            {
                continue;
            }
            // A glob's traits are unknown unless they were read: the
            // registry lists no module's traits (#2754's glob gap). std's
            // are weighed by name.
            if let rawr_runtime::item::UseTree::Glob { prefix, .. } = &used.tree {
                let std = prefix
                    .segments
                    .first()
                    .is_some_and(|root| std_root(&root.name.text));
                bound.push(if std { Bound::Other } else { Bound::Unread });
                continue;
            }
            for (name, written) in used.bindings() {
                bound.push(self.bound(definition, &name.text, &written, member));
            }
        }
        bound
    }

    /// The one crate trait an import in scope at `at` binds that declares
    /// `member`, by its path, for a method call on Rawr's string that no
    /// method of `str` answers: rustc's probe finds no method of `String`
    /// and goes through its `Deref` to `str`, where a trait in scope gives
    /// it by its impl for `str` or `&str`, as iced_core's `value.graphemes(true)`
    /// reaches unicode_segmentation's `UnicodeSegmentation` on a `String`.
    /// `None` unless exactly one does.
    #[cfg(feature = "rust-import")]
    pub(super) fn text_scoped_trait(&self, member: &str, at: Span) -> Option<ImmutableString> {
        let member = rawr_runtime::tokenizer::unraw(member);
        let imports = self.models.lexical.get(&self.models.context)?;
        let mut found = Vec::<ImmutableString>::new();
        for used in imports.iter() {
            if used
                .scope
                .is_some_and(|scope| !(scope.start() <= at.start() && at.end() <= scope.end()))
            {
                continue;
            }
            for (name, written) in used.bindings() {
                let qualified = self
                    .models
                    .imports
                    .get(&(self.models.context, name.text.clone()))
                    .map_or_else(
                        || written.join("::"),
                        |binding| binding.qualified.to_string(),
                    );
                if qualified.split("::").next().is_none_or(std_root) {
                    continue;
                }
                let declares = rawr_runtime::host::path::Path::parse(qualified.as_str())
                    .ok()
                    .and_then(|path| self.models.host.trait_header(&path))
                    .and_then(|header| header.methods())
                    .is_some_and(|methods| methods.iter().any(|name| name.as_str() == member));
                if declares && !found.iter().any(|known| known.as_str() == qualified) {
                    found.push(qualified.into());
                }
            }
        }
        match <[_; 1]>::try_from(found) {
            Ok([trait_path]) => Some(trait_path),
            Err(_) => None,
        }
    }

    /// What the import of `written` as `name` binds, for a lookup of
    /// `member` on the crate type `definition`.
    fn bound(
        &self,
        definition: &rawr_runtime::host::type_def::Definition,
        name: &ImmutableString,
        written: &[ImmutableString],
        member: &str,
    ) -> Bound {
        use rawr_resolve::item::Import;
        let binding = self
            .models
            .imports
            .get(&(self.models.context, name.clone()));
        let qualified = binding.map_or_else(
            || written.join("::"),
            |binding| binding.qualified.to_string(),
        );
        let root = qualified.split("::").next().unwrap_or_default();
        if std_root(root) {
            return Bound::Other;
        }
        if let Ok(path) = rawr_runtime::host::path::Path::parse(qualified.as_str())
            && let Some(header) = self.models.host.trait_header(&path)
        {
            return match header.methods() {
                Some(methods) if !methods.iter().any(|name| name.as_str() == member) => {
                    Bound::Nothing
                }
                Some(_) if unimplemented(header, definition, &self.models.host) => Bound::Nothing,
                Some(_) => Bound::Declares,
                None => Bound::Unread,
            };
        }
        // The program's own trait, which the lookup weighs apart.
        if self.models.traits.contains_key(name) {
            return Bound::Other;
        }
        let Some(binding) = binding else {
            return Bound::Unread;
        };
        // A crate trait the program names is a module of its facade, header
        // or not: a crate's module with nothing in it may be one, unread.
        // A path that holds only macros may be a trait's too.
        let crate_path = self.models.host.entry(root).is_some();
        match &binding.target {
            Import::Module if crate_path && self.models.host.children(&qualified).is_empty() => {
                Bound::Unread
            }
            Import::Item { definitions, .. } | Import::ModuleItem { definitions, .. }
                if definitions
                    .iter()
                    .all(|definition| definition.kind().is_macro()) =>
            {
                Bound::Unread
            }
            _ => Bound::Other,
        }
    }
}

/// Whether no crate of the program can implement the trait `header` heads
/// for the crate type `definition`, so it gives the type no method. The
/// orphan rule lets only the type's crate and the trait's crate implement
/// a trait with no type parameters, and both lists are read whole and
/// lack it. A trait with type parameters may also be implemented in any
/// crate that names a type of its own as an argument, whose impls are
/// unread (#2760), so it may be implemented. The type's own list holds its
/// crate's impls alone, and another crate's impl for it is in that
/// crate's table, which the registry's index finds (D1209.4).
fn unimplemented(
    header: &rawr_runtime::host::facade::TraitHeader,
    definition: &rawr_runtime::host::type_def::Definition,
    host: &rawr_runtime::host::Registry,
) -> bool {
    let rawr_runtime::host::type_def::Identity::Imported(ty) = definition.identity() else {
        return false;
    };
    let identity = header.identity();
    header.parameters().is_empty()
        && definition
            .implemented()
            .is_some_and(|own| !own.implements(&identity))
        && header
            .implementors()
            .is_some_and(|implementors| !implementors.may_implement(ty.as_bytes()))
        && !host.implemented_elsewhere(ty.as_bytes(), &identity)
}

/// Whether `root` is the first segment of a std path, whose traits the
/// lookup weighs by name ([`rawr_runtime::std_table::trait_functions`]).
fn std_root(root: &str) -> bool {
    matches!(root, "std" | "core" | "alloc")
}
