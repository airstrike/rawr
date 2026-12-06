//! What [`refusal`](super::refusal) compares of the running generation and
//! of the one a save compiled: runtime facts the compiler tier supplies.

use std::collections::HashMap;

use crate::{item, program, AST};

/// A generation as a refusal compares it: its nominal types' schemas and
/// the text of its entry source, whose `main` it reads.
pub struct Facts<'a> {
    pub(super) schemas: &'a program::schema::Manifest,
    pub(super) entry: &'a str,
}

/// The generation a save compiled, as a refusal reads it beside its
/// [`Facts`]: its lowered [`AST`], whose statics it keeps, its items, the
/// body of each of its functions lowered into a state machine, and the
/// keys of its `async fn`s and methods.
pub struct Next<'a> {
    pub(super) facts: Facts<'a>,
    pub(super) ast: &'a AST,
    pub(super) items: Box<[&'a item::Value]>,
    pub(super) machines: HashMap<&'a item::Key, u64>,
    pub(super) asynchronous: Box<[&'a item::Key]>,
}

impl<'a> Facts<'a> {
    /// The facts of a generation of `schemas` whose entry source reads
    /// `entry`.
    #[must_use]
    pub const fn new(schemas: &'a program::schema::Manifest, entry: &'a str) -> Self {
        Self { schemas, entry }
    }
}

impl<'a> Next<'a> {
    /// The generation of `facts` lowered as `ast`, with `items`: no
    /// function of it is lowered into a state machine and none is async
    /// until [`with_machines`](Self::with_machines) and
    /// [`with_asynchronous`](Self::with_asynchronous) say so.
    #[must_use]
    pub fn new(
        facts: Facts<'a>,
        ast: &'a AST,
        items: impl IntoIterator<Item = &'a item::Value>,
    ) -> Self {
        Self {
            facts,
            ast,
            items: items.into_iter().collect(),
            machines: HashMap::new(),
            asynchronous: Box::default(),
        }
    }

    /// This generation with `machines`, each function lowered into a state
    /// machine by its key and the machine's body hash.
    #[must_use]
    pub fn with_machines(self, machines: impl IntoIterator<Item = (&'a item::Key, u64)>) -> Self {
        Self {
            machines: machines.into_iter().collect(),
            ..self
        }
    }

    /// This generation with `keys`, those of its `async fn`s and methods.
    #[must_use]
    pub fn with_asynchronous(self, keys: impl IntoIterator<Item = &'a item::Key>) -> Self {
        Self {
            asynchronous: keys.into_iter().collect(),
            ..self
        }
    }
}
