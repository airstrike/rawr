//! A bound, authorized program as the runtime's native islands reach it.

use std::collections::BTreeSet;

use super::{model, schema, Error, GenerationId};
use crate::{host, item, Dynamic, EvalAltResult, ImmutableString, Shared, SharedModule};

/// A bound, authorized program's reads and calls, as `island` uses them:
/// its generation, its items and model, the native runtime it is bound to,
/// and calls of its items against that runtime. Every result is runtime
/// data.
///
/// The compiler tier implements it for the program it bound. Implementing
/// it makes no executable and confers no authority: a program reached
/// through one runs whatever its implementor runs.
pub trait Bound: crate::func::SendSync {
    /// The program's generation.
    fn generation(&self) -> GenerationId;

    /// The name of the package the program's root is.
    fn package(&self) -> &str;

    /// The runtime model of the program's script types.
    fn model(&self) -> &model::Model;

    /// The stable schema of each of the program's nominal types.
    fn schemas(&self) -> &schema::Manifest;

    /// The program's items, lifted closures among them.
    fn items(&self) -> Box<dyn ExactSizeIterator<Item = &item::Value> + '_>;

    /// The native runtime the program is bound to, whose witnesses its
    /// values carry.
    fn runtime(&self) -> &Shared<host::runtime::Registry>;

    /// The libraries a call of the program's functions runs with: its
    /// script functions, and the compiler's support for them.
    fn libraries(&self) -> [&SharedModule; 2];

    /// The keys of the statics the program keeps a value of (#2519).
    fn kept_statics(&self) -> BTreeSet<ImmutableString>;

    /// The body hash of the async function `key` names, as its state
    /// machine has it: `None` for one that never awaits, or one the
    /// program doesn't have.
    fn machine_body(&self, key: &item::Key) -> Option<u64>;

    /// Whether the closure `step` names is written by an `async fn` or
    /// method of the program.
    fn in_async_fn(&self, step: &item::Key) -> bool;

    /// `retained`, an item of an earlier generation, rebound to this one
    /// once every stable part of it is checked.
    ///
    /// # Errors
    ///
    /// Returns which part of the item this generation has otherwise, or
    /// that it has no such item.
    fn rebind(&self, retained: &item::Value) -> Result<item::Value, Error>;

    /// Call `item` with `arguments` against the bound runtime. A receiver
    /// or a `&mut` parameter the call changes is changed in `arguments`.
    ///
    /// # Errors
    ///
    /// Returns why the item can't be called with them, or the error the
    /// call stopped at.
    fn invoke(&self, item: &item::Value, arguments: &mut [Dynamic]) -> Result<Dynamic, Error>;

    /// The next item of `value`, a runtime iterator of the program's
    /// native code pulls from, its step run against the bound runtime.
    ///
    /// # Errors
    ///
    /// Returns the error the step stopped at.
    fn next_item(&self, value: &mut Dynamic) -> Result<Option<Dynamic>, Box<EvalAltResult>>;
}
