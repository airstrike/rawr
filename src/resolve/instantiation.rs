//! A program's generic members at the types a use gives them (D629): each
//! instance is added beside its template under its template's name and a
//! suffix, with its signature at those types, and an opaque output is
//! revealed once its body names the hidden type.

use super::item;
use super::{Program, BUILTIN_METHOD_IDS};
use crate::method;
use rawr_runtime::resolved;
use rawr_runtime::ImmutableString;
use std::collections::{BTreeMap, BTreeSet};

/// A function item or a method of a program: a function item by its index
/// among the program's items, a method by its id. Function items order
/// before methods, and the program's own methods before those of impls for
/// builtin and crate types, which number apart.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Member {
    Function(usize),
    Method(method::Id),
}

/// The instance of a generic member at the types its generic parameters
/// take, which [`Program::instantiate`] adds.
pub(crate) struct Instantiation {
    template: Member,
    /// What follows the template's name and `#` in the instance's.
    suffix: ImmutableString,
    /// Each generic parameter of the template by name, at its type.
    types: Box<[(ImmutableString, resolved::Type)]>,
}

impl Instantiation {
    /// The instance of `template` named by `suffix` after the template's
    /// name, whose generic parameters take `types`.
    pub(crate) const fn new(
        template: Member,
        suffix: ImmutableString,
        types: Box<[(ImmutableString, resolved::Type)]>,
    ) -> Self {
        Self {
            template,
            suffix,
            types,
        }
    }

    /// The instance of the method `definition`, numbered `id`, and its key.
    fn method(
        &self,
        definition: &method::Definition,
        id: method::Id,
    ) -> (method::Definition, rawr_runtime::item::Key) {
        let template = definition.key();
        let name: ImmutableString = format!("{}#{}", template.name(), self.suffix).into();
        let key = template.renamed(name.clone());
        let instance = definition.instance(id, key.clone(), name, |ty| {
            resolved::substitute_parameters(ty, &self.types)
        });
        (instance, key)
    }
}

/// An instance [`Program::instantiate`] added: where it is, and its key.
pub(crate) struct Instantiated {
    member: Member,
    key: rawr_runtime::item::Key,
}

impl Instantiated {
    /// Where the program has the instance.
    pub(crate) const fn member(&self) -> Member {
        self.member
    }

    /// The instance's key.
    pub(crate) const fn key(&self) -> &rawr_runtime::item::Key {
        &self.key
    }
}

impl Program {
    /// Where the program declares each of `keys`: its first method of an
    /// impl for a builtin or crate type of the key, else its first method,
    /// else its first function item, as an instance is placed beside its
    /// template. One walk of the program finds them all.
    pub(crate) fn places<'k>(
        &self,
        keys: impl IntoIterator<Item = &'k rawr_runtime::item::Key>,
    ) -> BTreeMap<rawr_runtime::item::Key, Member> {
        let wanted: BTreeSet<&rawr_runtime::item::Key> = keys.into_iter().collect();
        let mut placed = BTreeMap::new();
        if wanted.is_empty() {
            return placed;
        }
        let builtin = self
            .builtin_methods
            .iter()
            .enumerate()
            .map(|(at, definition)| {
                let id = method::Id::from_index(BUILTIN_METHOD_IDS + at);
                (definition.key(), Member::Method(id))
            });
        let methods =
            self.methods.iter().enumerate().map(|(at, definition)| {
                (definition.key(), Member::Method(method::Id::from_index(at)))
            });
        let functions = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(at, shell)| Some((shell.key.as_ref()?, Member::Function(at))));
        for (key, member) in builtin.chain(methods).chain(functions) {
            if wanted.contains(key) {
                placed.entry(key.clone()).or_insert(member);
            }
        }
        placed
    }

    /// The method numbered `id`, among the program's methods or those of
    /// its impls for builtin and crate types, which number apart.
    ///
    /// # Panics
    ///
    /// Panics if the program has no method numbered `id`.
    pub(crate) fn method(&self, id: method::Id) -> &method::Definition {
        self.get_method(id)
            .expect("a member's id numbers one of the program's methods")
    }

    /// The method numbered `id`, if the program has one: a default body
    /// checked at its trait is no method of the program.
    pub(crate) fn get_method(&self, id: method::Id) -> Option<&method::Definition> {
        match id.index().checked_sub(BUILTIN_METHOD_IDS) {
            Some(index) => self.builtin_methods.get(index),
            None => self.methods.get(id.index()),
        }
    }

    /// Add the instance each of `wanted` asks for, and give back where each
    /// is and its key, in the order asked. Methods of impls for builtin and
    /// crate types are added first, then the program's own methods, then
    /// function items, each kind in the order asked: a method takes the
    /// next id among its kind, and a function item the next item id. An
    /// instance's key is its template's, renamed `{template}#{suffix}`.
    ///
    /// # Panics
    ///
    /// Panics if a request's template is not a function item or a method of
    /// the program.
    pub(crate) fn instantiate(&mut self, wanted: Vec<Instantiation>) -> Vec<Instantiated> {
        let mut added: Vec<Option<Instantiated>> = wanted.iter().map(|_| None).collect();
        let mut builtin_methods = std::mem::take(&mut self.builtin_methods).into_vec();
        for (at, request) in wanted.iter().enumerate() {
            let Member::Method(template) = request.template else {
                continue;
            };
            let Some(index) = template.index().checked_sub(BUILTIN_METHOD_IDS) else {
                continue;
            };
            let id = method::Id::from_index(BUILTIN_METHOD_IDS + builtin_methods.len());
            let (instance, key) = request.method(&builtin_methods[index], id);
            builtin_methods.push(instance);
            added[at] = Some(Instantiated {
                member: Member::Method(id),
                key,
            });
        }
        self.builtin_methods = builtin_methods.into_boxed_slice();
        let mut methods = std::mem::take(&mut self.methods).into_vec();
        for (at, request) in wanted.iter().enumerate() {
            let Member::Method(template) = request.template else {
                continue;
            };
            if template.index() >= BUILTIN_METHOD_IDS {
                continue;
            }
            let id = method::Id::from_index(methods.len());
            let (instance, key) = request.method(&methods[template.index()], id);
            methods.push(instance);
            added[at] = Some(Instantiated {
                member: Member::Method(id),
                key,
            });
        }
        self.methods = methods.into_boxed_slice();
        let mut items = std::mem::take(&mut self.items).into_vec();
        let next = items
            .iter()
            .map(|shell| shell.id.index())
            .max()
            .map_or(0, |index| index + 1);
        let first = items.len();
        for (at, request) in wanted.iter().enumerate() {
            let Member::Function(index) = request.template else {
                continue;
            };
            let shell = items[index].clone();
            let item::Kind::Function(definition) = &shell.kind else {
                unreachable!("templates are function items");
            };
            let template = shell
                .key
                .as_ref()
                .expect("resolved functions retain stable item keys");
            let name: ImmutableString =
                format!("{}#{}", definition.name.text, request.suffix).into();
            let key = rawr_runtime::item::Key::new(
                template.package().into(),
                template.modules().to_vec().into_boxed_slice(),
                name.clone(),
                rawr_runtime::item::Kind::Function,
            );
            let instance = definition.instance(name, &request.types);
            let id = rawr_runtime::item::Id::from_index(next + items.len() - first);
            items.push(item::Shell {
                id,
                key: Some(key.clone()),
                kind: item::Kind::Function(instance),
                ..shell
            });
            added[at] = Some(Instantiated {
                member: Member::Function(items.len() - 1),
                key,
            });
        }
        self.items = items.into_boxed_slice();
        added
            .into_iter()
            .map(|added| added.expect("each template is a function item or a method"))
            .collect()
    }

    /// Name the hidden type of `member`'s opaque output, `hidden`, as its
    /// body revealed it; the signature keeps the output it writes.
    ///
    /// # Panics
    ///
    /// Panics if `member` is not a function item or a method whose output
    /// is opaque.
    pub(crate) fn reveal_output(&mut self, member: Member, hidden: resolved::Type) {
        match member {
            Member::Function(index) => {
                let item::Kind::Function(definition) = &mut self.items[index].kind else {
                    unreachable!("a revealed function is a function item");
                };
                assert!(
                    definition
                        .output
                        .as_ref()
                        .is_some_and(resolved::Type::has_opaque),
                    "only an opaque output is revealed, and once"
                );
                if let Some(written) = definition.output.replace(hidden) {
                    definition.lifetimes.written_output = Some(Box::new(written));
                }
            }
            Member::Method(id) => {
                let definition = match id.index().checked_sub(BUILTIN_METHOD_IDS) {
                    Some(index) => &mut self.builtin_methods[index],
                    None => &mut self.methods[id.index()],
                };
                assert!(
                    definition.output().has_opaque(),
                    "only an opaque output is revealed, and once"
                );
                definition.reveal_output(hidden);
            }
        }
    }
}
