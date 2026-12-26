//! Case lists converted once for each distinct list.
//!
//! A relation's cases are every impl of its trait, and every signature that
//! names the trait holds the same list ([`super::cases`]). Converted for
//! each signature, a facade's or a host registry's relations held one copy
//! of the list per signature: nom's 6,866 relations named 25 distinct
//! lists. A [`Converted`] converts a list once for each naming of the
//! signature parameters the list names, which is all a conversion reads of
//! its signature, and gives each later signature that result again.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::convert::Type;
use super::signature::{Case, Parameter};

/// One projection case: a type the projected type may be, with the
/// associated type there.
pub type Pair = (Type, Type);

/// An element of a case list, whose types may name a signature's
/// parameters.
pub trait Named {
    /// Push each parameter index the element names onto `found`.
    fn named_parameters(&self, found: &mut Vec<u32>);
}

impl Named for Case {
    fn named_parameters(&self, found: &mut Vec<u32>) {
        self.this().named_parameters(found);
        for argument in self.arguments() {
            argument.named_parameters(found);
        }
        for projection in self.projections() {
            projection.ty().named_parameters(found);
            projection.value().named_parameters(found);
            for pair in projection.cases() {
                pair.named_parameters(found);
            }
        }
    }
}

impl Named for Pair {
    fn named_parameters(&self, found: &mut Vec<u32>) {
        self.0.named_parameters(found);
        self.1.named_parameters(found);
    }
}

/// Each case list's conversions, by the list and the names its
/// signature gives the parameters it names. A list is found by its
/// allocation, and an equal list in another allocation is the same list.
pub struct Converted<S, T> {
    by_allocation: HashMap<usize, usize>,
    by_value: BTreeMap<Arc<[S]>, usize>,
    lists: Vec<List<T>>,
    /// Each allocation `by_allocation` names, so none is freed and its
    /// address reused while the conversions live.
    held: Vec<Arc<[S]>>,
}

/// One distinct list's conversions.
struct List<T> {
    /// The parameter indices the list names, each once, in order.
    named: Box<[u32]>,
    /// Each conversion, by the names its signature gave `named`.
    conversions: Vec<Conversion<T>>,
}

/// One conversion of a list, under the names a signature gave the
/// parameters it names.
struct Conversion<T> {
    /// The name of each of the list's `named`, or `None` where the
    /// signature declares none.
    names: Box<[Option<Box<str>>]>,
    converted: T,
}

impl<S, T> Default for Converted<S, T> {
    fn default() -> Self {
        Self {
            by_allocation: HashMap::new(),
            by_value: BTreeMap::new(),
            lists: Vec::new(),
            held: Vec::new(),
        }
    }
}

impl<S: Named + Ord, T: Clone> Converted<S, T> {
    /// `source` as `convert` converts it under `parameters`, converted at
    /// the first signature that gives its parameters these names.
    ///
    /// # Errors
    ///
    /// When `convert` fails, whose error is given and whose list is
    /// converted again at the next call.
    pub fn convert<E>(
        &mut self,
        source: &Arc<[S]>,
        parameters: &[Parameter],
        convert: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let index = self.list(source);
        let name = |index: u32| {
            parameters
                .iter()
                .find(|parameter| parameter.index() == index)
                .map(Parameter::name)
        };
        let list = &mut self.lists[index];
        let found = list.conversions.iter().find(|conversion| {
            list.named
                .iter()
                .zip(&conversion.names)
                .all(|(index, given)| name(*index) == given.as_deref())
        });
        if let Some(conversion) = found {
            return Ok(conversion.converted.clone());
        }
        let converted = convert()?;
        let names = list
            .named
            .iter()
            .map(|index| name(*index).map(Box::from))
            .collect();
        list.conversions.push(Conversion {
            names,
            converted: converted.clone(),
        });
        Ok(converted)
    }

    /// The index of `source`'s list, added at its first.
    fn list(&mut self, source: &Arc<[S]>) -> usize {
        let address = Arc::as_ptr(source).cast::<S>().addr();
        if let Some(index) = self.by_allocation.get(&address) {
            return *index;
        }
        let index = match self.by_value.get(&**source) {
            Some(index) => *index,
            None => {
                let mut named = Vec::new();
                for element in source.iter() {
                    element.named_parameters(&mut named);
                }
                named.sort_unstable();
                named.dedup();
                self.lists.push(List {
                    named: named.into_boxed_slice(),
                    conversions: Vec::new(),
                });
                self.by_value
                    .insert(Arc::clone(source), self.lists.len() - 1);
                self.lists.len() - 1
            }
        };
        self.held.push(Arc::clone(source));
        self.by_allocation.insert(address, index);
        index
    }
}
