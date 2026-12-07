//! A kept lowering's, reading's or check's source and impl ids, read
//! against the compile that reuses it (D1167.4, #2698).
//!
//! A source's id is its place in one compile's load order, and an impl
//! item's index its place among the program's items, so a module opened
//! before them moves both. What a compile keeps records which source and
//! which impl each id it holds named ([`Origins`]); a later compile finds
//! each by its identity ([`Identities`]) and rewrites the ids to its own
//! through a [`Rebase`] before it reads the result. An id the result's
//! compiled code writes into its generated text, as an opaque output's
//! source in a hidden type's witness, is no id a reuse rewrites: it is a
//! read of the source's place, and the result is reused only while the
//! source is there.

use super::entry::Lowered;
use super::kept::Found;
use super::naming::HIDDEN_DISPATCHER;
use super::ty::{Parameter, Ty};
use rawr_resolve::imported_use::ImportedUse;
use rawr_resolve::{item, Program};
use rawr_runtime::program::source;
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// The sources and impls a kept result's ids named in the compile that
/// made it, each by its id there and its identity.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub(super) struct Origins {
    /// Each source whose id the result holds where a reuse rewrites it:
    /// a native use's source.
    sources: Box<[(usize, Box<str>)]>,
    /// Each source whose id the result's compiled code writes, which no
    /// reuse rewrites: an opaque output's.
    placed: Box<[(usize, Box<str>)]>,
    /// Each impl item the result names by its index (`impl_name`).
    impls: Box<[(usize, [u8; 32])]>,
}

/// The ids the current compile gives each source and impl an earlier
/// compile's result named that moved, made only by [`Origins::onto`],
/// which finds every one: an id it doesn't map didn't move.
pub(super) struct Rebase {
    sources: BTreeMap<source::Id, source::Id>,
    impls: BTreeMap<usize, usize>,
}

/// The current compile's sources by their identities, and its impls by
/// their names once a rebase asks.
pub(super) struct Identities {
    /// Each source's name (`naming::source_names`), at its id's index.
    sources: Box<[Box<str>]>,
    ids: HashMap<Box<str>, source::Id>,
    /// Each impl item's index by its name, `None` for a name two impls
    /// share.
    impls: std::cell::OnceCell<HashMap<[u8; 32], Option<usize>>>,
}

impl Identities {
    /// The identities of `program`'s sources.
    pub(super) fn new(program: &Program) -> Self {
        let sources = super::naming::source_names(program);
        let ids = sources
            .iter()
            .enumerate()
            .map(|(index, identity)| (identity.clone(), source::Id::from_index(index)))
            .collect();
        Self {
            sources,
            ids,
            impls: std::cell::OnceCell::new(),
        }
    }

    /// The identity of the current compile's `source`.
    pub(super) fn identity(&self, source: source::Id) -> &str {
        self.sources
            .get(source.index())
            .map_or("", |identity| identity)
    }

    fn id(&self, identity: &str) -> Option<source::Id> {
        self.ids.get(identity).copied()
    }

    /// The index of the impl item named `name` in `program`, the current
    /// compile's.
    fn impl_index(&self, program: Option<&Program>, name: &[u8; 32]) -> Option<usize> {
        let impls = match (self.impls.get(), program) {
            (Some(impls), _) => impls,
            (None, Some(program)) => self.impls.get_or_init(|| {
                let mut impls = HashMap::<[u8; 32], Option<usize>>::new();
                for index in 0..program.items().len() {
                    if let Some(name) = impl_name(program, self, index) {
                        impls
                            .entry(name)
                            .and_modify(|shared| *shared = None)
                            .or_insert(Some(index));
                    }
                }
                impls
            }),
            (None, None) => return None,
        };
        impls.get(name).copied().flatten()
    }
}

/// The name of `program`'s impl item `index`, which an earlier compile's
/// result finds it by: its source's identity, its methods' keys, its
/// trait and its owner. `None` for an item that is no impl.
fn impl_name(program: &Program, identities: &Identities, index: usize) -> Option<[u8; 32]> {
    let shell = program.items().get(index)?;
    let item::Kind::Impl(implementation) = &shell.kind else {
        return None;
    };
    let mut digest = Sha256::new();
    digest.update(identities.identity(shell.source));
    digest.update([0]);
    // A key's, a trait's and a type's `Debug` can't fail to write.
    let mut written = String::new();
    let _ = write!(
        written,
        "{:?}|{:?}|{:?}",
        super::demand::impl_methods(program, implementation),
        implementation.trait_,
        implementation.owner,
    );
    digest.update(written);
    Some(digest.finalize().into())
}

impl Origins {
    /// What a result of the current compile holds, whose sources are
    /// `identities`: the native uses `uses`, and the sources its compiled
    /// code writes, `placed`.
    pub(super) fn new<'u>(
        identities: &Identities,
        uses: impl IntoIterator<Item = &'u ImportedUse>,
        placed: impl IntoIterator<Item = source::Id>,
    ) -> Self {
        let named = |sources: BTreeSet<source::Id>| {
            sources
                .into_iter()
                .map(|source| (source.index(), identities.identity(source).into()))
                .collect()
        };
        Self {
            sources: named(uses.into_iter().map(|using| using.source).collect()),
            placed: named(placed.into_iter().collect()),
            impls: Box::default(),
        }
    }

    /// Whether the compiled code writes a source's place, which no move of
    /// its body moves (an opaque output's witness).
    pub(super) fn writes_places(&self) -> bool {
        !self.placed.is_empty()
    }

    /// These, holding `program`'s impl items `impls` too; `None` when one
    /// of them is no impl.
    pub(super) fn with_impls(
        self,
        (program, identities): (&Program, &Identities),
        impls: impl IntoIterator<Item = usize>,
    ) -> Option<Self> {
        let impls = impls
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|index| Some((index, impl_name(program, identities, index)?)))
            .collect::<Option<_>>()?;
        Some(Self { impls, ..self })
    }

    /// The rebase of the ids these name to `now`'s, the current
    /// compile's, whose program is `program` when an impl is asked;
    /// `None` when a source or an impl they name is gone, or a source
    /// whose place the compiled code writes moved.
    pub(super) fn onto(&self, now: &Identities, program: Option<&Program>) -> Option<Rebase> {
        let mut sources = BTreeMap::new();
        for (index, identity) in &*self.sources {
            let id = now.id(identity)?;
            if id.index() != *index {
                sources.insert(source::Id::from_index(*index), id);
            }
        }
        let placed = self
            .placed
            .iter()
            .all(|(index, identity)| now.id(identity).is_some_and(|id| id.index() == *index));
        if !placed {
            return None;
        }
        let mut impls = BTreeMap::new();
        for (index, name) in &*self.impls {
            let now = now.impl_index(program, name)?;
            if now != *index {
                impls.insert(*index, now);
            }
        }
        Some(Rebase { sources, impls })
    }
}

impl Rebase {
    fn source(&self, source: source::Id) -> source::Id {
        self.sources.get(&source).copied().unwrap_or(source)
    }

    fn impl_index(&self, index: usize) -> usize {
        self.impls.get(&index).copied().unwrap_or(index)
    }
}

/// A kept value whose ids an earlier compile gave.
pub(super) trait Rebased {
    /// Rewrite its ids to the current compile's.
    fn rebase(&mut self, rebase: &Rebase);
}

impl Rebased for ImportedUse {
    fn rebase(&mut self, rebase: &Rebase) {
        self.source = rebase.source(self.source);
    }
}

impl<T: Rebased> Rebased for [T] {
    fn rebase(&mut self, rebase: &Rebase) {
        for value in self {
            value.rebase(rebase);
        }
    }
}

impl<T: Rebased> Rebased for Vec<T> {
    fn rebase(&mut self, rebase: &Rebase) {
        self.as_mut_slice().rebase(rebase);
    }
}

impl Rebased for Origins {
    fn rebase(&mut self, rebase: &Rebase) {
        for (index, _) in &mut self.sources {
            *index = rebase.source(source::Id::from_index(*index)).index();
        }
        for (index, _) in &mut self.impls {
            *index = rebase.impl_index(*index);
        }
    }
}

impl Rebased for Found {
    fn rebase(&mut self, rebase: &Rebase) {
        for (index, ..) in &mut self.impl_uses {
            *index = rebase.impl_index(*index);
        }
        if let Some(demand) = &mut self.demand {
            demand.uses_mut().rebase(rebase);
        }
        self.ahead.rebase(rebase);
        self.natives.rebase(rebase);
    }
}

/// Each source whose opaque output `ty` holds, into `placed`.
fn opaques(ty: &Ty, placed: &mut BTreeSet<source::Id>) {
    let found = std::cell::RefCell::new(BTreeSet::new());
    super::ty::contains(ty, &|ty| {
        if let Ty::Param(_, Parameter::Opaque(captured)) = ty {
            found.borrow_mut().insert(captured.opaque.function().0);
        }
        false
    });
    placed.append(&mut found.into_inner());
}

/// Each source an opaque output's witness in `text` names by its index
/// (`Parser::witness`).
fn witnessed(text: &str, placed: &mut BTreeSet<source::Id>) {
    for (at, _) in text.match_indices(HIDDEN_DISPATCHER) {
        let rest = &text[at + HIDDEN_DISPATCHER.len()..];
        let digits = rest
            .strip_prefix('(')
            .map(|rest| rest.split(',').next().unwrap_or_default());
        if let Some(index) = digits.and_then(|digits| digits.trim().parse().ok()) {
            placed.insert(source::Id::from_index(index));
        }
    }
}

/// Each source whose place `lowered`'s compiled code writes: an opaque
/// output's, in a witness its text writes or a type it keeps.
pub(super) fn placed(lowered: &[Lowered]) -> BTreeSet<source::Id> {
    let mut placed = BTreeSet::new();
    for lowered in lowered {
        witnessed(&lowered.source, &mut placed);
        for closure in &lowered.closures {
            for fragment in closure
                .captures
                .iter()
                .chain([&closure.body, &closure.held])
            {
                witnessed(fragment.as_str(), &mut placed);
            }
        }
        for filled in &lowered.hidden.filled {
            placed.insert(filled.opaque.function().0);
            opaques(&filled.hidden, &mut placed);
            for argument in &filled.arguments {
                opaques(argument, &mut placed);
            }
        }
        for witnessed in &lowered.hidden.witnessed {
            placed.insert(witnessed.opaque.function().0);
        }
        for sent in &lowered.hidden.sends {
            opaques(&sent.ty, &mut placed);
        }
        for declared in &lowered.declared {
            if let Some(ty) = &declared.ty {
                opaques(ty, &mut placed);
            }
        }
        for demand in &lowered.instances.demands {
            for ty in &demand.types {
                opaques(ty, &mut placed);
            }
        }
    }
    placed
}

/// Each source whose opaque output a type `found` keeps holds.
pub(super) fn found_placed(found: &Found) -> BTreeSet<source::Id> {
    let mut placed = BTreeSet::new();
    for (_, types, _) in &found.calls {
        for ty in types {
            opaques(ty, &mut placed);
        }
    }
    for (_, fixed, arguments) in &found.impl_uses {
        for ty in fixed.iter().map(|(_, ty)| ty).chain(arguments) {
            opaques(ty, &mut placed);
        }
    }
    for seed in &found.seeds {
        for (_, ty) in &seed.fixed {
            opaques(ty, &mut placed);
        }
    }
    if let Some(demand) = &found.demand {
        for ty in demand.types() {
            opaques(ty, &mut placed);
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::witnessed;
    use rawr_runtime::program::source;
    use std::collections::BTreeSet;

    /// A hidden type's witness names its opaque output's source by its
    /// index, which a kept lowering reads as the source's place.
    #[test]
    fn a_witness_in_generated_text_names_its_opaque_output_s_source() {
        let mut placed = BTreeSet::new();
        let text = format!(
            "let a = {0}(3,4,5,0,[]); let b = {0}(12,1,1,1,[()]);",
            super::HIDDEN_DISPATCHER
        );
        witnessed(&text, &mut placed);
        assert_eq!(
            placed,
            BTreeSet::from([source::Id::from_index(3), source::Id::from_index(12)])
        );
    }
}
