//! How script code writes a whole value of each type native code lends
//! `&mut` (`scope::Writes`): one descriptor per type, shared by every site
//! that lends it, as a native place's is (`place`).

use super::request;
use std::collections::BTreeMap;

thread_local! {
    /// Each lent type's descriptor, by the type's spelling.
    static WRITTEN: std::cell::RefCell<BTreeMap<String, String>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
}

pub(super) fn clear() {
    WRITTEN.with_borrow_mut(BTreeMap::clear);
}

/// What a `Lent` of the type `rust`, lent `mutable`, takes after its
/// accessors: the type's writes. A type that names a lifetime has none: its
/// value may borrow for longer than a value script code gives, so a whole
/// write through the loan fails where it runs, naming the type.
pub(super) fn attached(rust: &str, mutable: bool) -> String {
    if !mutable || rust.contains('\'') {
        return String::new();
    }
    let name = format!("LentWrites{}", super::content_name(rust.as_bytes()));
    WRITTEN.with_borrow_mut(|written| written.insert(rust.to_owned(), name.clone()));
    format!(".with_writes({name}::WRITES)")
}

/// Each descriptor's source.
pub(super) fn render(output: &mut Vec<u8>) -> Result<(), request::Error> {
    use std::io::Write as _;

    WRITTEN.with_borrow(|written| {
        for (rust, name) in written {
            writeln!(
                output,
                "
#[allow(dead_code)]
pub struct {name};
#[allow(clippy::all)]
impl __rawr_runtime::scope::Owned for {name} {{
    type Value = {rust};
    type Proof = WrittenProof;
    fn take(value: Dynamic) -> Result<({rust}, WrittenProof), Box<__rawr_runtime::EvalAltResult>> {{
        #[allow(unused_imports)]
        use crate::__rawr_runner::{{ViaClone as _, WithoutClone as _}};
        take_written::<{rust}>(value, (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_clone()).map_err(place_error)
    }}
    fn give(value: {rust}, proof: WrittenProof) -> Result<Dynamic, Box<__rawr_runtime::EvalAltResult>> {{
        with_arena(|arena| {{
            let handle = insert_native!(arena, value)?;
            proof.prove(arena, &handle)?;
            Ok(Dynamic::from(handle))
        }})
        .map_err(place_error)
    }}
}}
impl {name} {{
    pub const WRITES: &'static __rawr_runtime::scope::Writes = &__rawr_runtime::scope::Writes::of::<Self>();
}}"
            )
            .map_err(request::unwritable)?;
        }
        Ok(())
    })
}
