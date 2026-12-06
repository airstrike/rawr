//! The names a facade declares the opaque `impl Trait` types a crate's
//! functions give under: Rust code can't write such a type, so each has a
//! name of its own beside its function.

/// The start of the name of each opaque type a facade declares.
pub const PREFIX: &str = "__rawr_opaque_";

/// Whether the facade path `path` names an opaque type a function gives.
#[must_use]
pub fn declared(path: &str) -> bool {
    path.rsplit("::")
        .next()
        .is_some_and(|name| name.starts_with(PREFIX))
}
