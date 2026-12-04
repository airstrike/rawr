//! The classification a long-running owner keeps between saves.
//!
//! Replaying a stored classification decodes every outcome and checks its
//! support ledger against the API. It is a function of the stored
//! product and the API's semantic content alone: a save whose API and
//! classification are the last one's, as after a private field, takes the
//! parts the last replay gave, and only re-seats the API graph's usage they
//! are charged on (#1786).
//!
//! It keeps each item's record of the last classification too, and where
//! each crate's records are kept beyond the process (`records`): a later
//! classification takes an item from either where the item reads the same
//! (#1618, #271).

use super::{api, cached, ClassifiedParts, Error, Policy};
use crate::node;

/// The last classification an owner replayed, for the next save, and the
/// last one it classified item by item, for the next classification of a
/// grown or changed API (#1618).
#[derive(Default)]
pub struct Kept {
    held: Option<Held>,
    items: Option<std::sync::Arc<super::items::Items>>,
    /// Each path's facade contribution of the last plan this owner made.
    contributions: Option<std::sync::Arc<crate::surface::facade::contribution::Contributions>>,
    /// Where each crate's records are kept, and what was read of them, once
    /// a classification needs them.
    #[cfg(feature = "rustc-driver")]
    records: Option<Records>,
}

/// Where a classification's records are kept, and what was read of them.
#[cfg(feature = "rustc-driver")]
struct Records {
    sources: super::records::Sources,
    /// Whether each crate's stable crate id is read.
    resolved: bool,
    loaded: super::records::Loaded,
    /// The importer's keys of each package its classifications reached,
    /// as last kept in the project (D1153.10).
    wheel_keys: rawr_location::env::Keys,
}

#[cfg(feature = "rustc-driver")]
impl Records {
    /// The sources, each crate's stable crate id read once.
    fn sources(&mut self) -> &super::records::Sources {
        if !self.resolved {
            self.sources.resolve();
            self.resolved = true;
        }
        &self.sources
    }

    /// Read each entry a classification of `graph` may read, once.
    fn load(&mut self, graph: &api::Graph<impl api::Phase>) {
        self.sources();
        self.sources.load(&mut self.loaded, graph);
        if self.sources.wheel_keys(graph, &mut self.wheel_keys) {
            self.sources.keep_wheel_keys(&self.wheel_keys);
        }
    }
}

struct Held {
    /// The stored classification's content.
    generic: node::Digest,
    /// The semantic content of the API it classifies.
    semantic: api::Fingerprint,
    /// The API graph's usage the parts were charged on.
    seed: api::Usage,
    parts: ClassifiedParts,
}

impl Kept {
    /// The parts of the stored classification `generic`, whose content is
    /// `digest`, for `graph`: the kept ones when they are of the same
    /// content and API, else replayed and kept.
    pub(crate) fn replay(
        &mut self,
        generic: &cached::Product,
        digest: node::Digest,
        graph: &api::Graph<impl api::Phase>,
        policy: &Policy,
    ) -> Result<ClassifiedParts, Error> {
        if let Some(items) = generic.items()
            && !self
                .items
                .as_ref()
                .is_some_and(|kept| std::sync::Arc::ptr_eq(kept, items))
        {
            #[cfg(feature = "rustc-driver")]
            if let Some(records) = &mut self.records {
                records.sources();
                records.sources.publish(items, graph, &mut records.loaded);
            }
            self.items = Some(std::sync::Arc::clone(items));
        }
        let semantic = graph.semantic_fingerprint();
        if let Some(held) = self
            .held
            .as_ref()
            .filter(|held| held.generic == digest && held.semantic == semantic)
        {
            return held.parts.share(held.seed, graph.allocation());
        }
        crate::progress::replayed_classification();
        let parts = generic.replay(graph, policy)?;
        let seed = graph.allocation();
        self.held = Some(Held {
            generic: digest,
            semantic,
            seed,
            parts: parts.share(seed, seed)?,
        });
        Ok(parts)
    }
}

impl Kept {
    /// Keep each crate's records where `sources` says, and take earlier
    /// records from there, read once a classification needs them. A round
    /// whose settlement names fewer crates, as one after the tables it
    /// read are settled does, still reaches those crates: `sources` adds to
    /// the crates known, and what was read of their entries stays.
    #[cfg(feature = "rustc-driver")]
    pub fn share(&mut self, sources: super::records::Sources) {
        match &mut self.records {
            Some(records) if records.sources.covers(&sources) => {}
            Some(records) => {
                records.sources.join(sources);
                records.resolved = false;
            }
            None => {
                self.records = Some(Records {
                    sources,
                    resolved: false,
                    loaded: super::records::Loaded::default(),
                    wheel_keys: rawr_location::env::Keys::default(),
                });
            }
        }
    }

    /// Read each kept entry of records and contributions a classification
    /// of `graph` may read, once.
    #[cfg_attr(not(feature = "rustc-driver"), allow(unused_variables))]
    fn load(&mut self, graph: &api::Graph<impl api::Phase>) {
        #[cfg(feature = "rustc-driver")]
        if let Some(records) = &mut self.records {
            records.load(graph);
        }
    }

    /// Each path's facade contribution a plan of `graph` may take: the last
    /// plan's, then each crate's kept ones, read now if not yet.
    pub(crate) fn earlier_contributions(
        &mut self,
        graph: &api::Graph<impl api::Phase>,
    ) -> Vec<&crate::surface::facade::contribution::Contributions> {
        self.load(graph);
        let kept = self.contributions.as_deref().into_iter();
        #[cfg(feature = "rustc-driver")]
        let loaded = self
            .records
            .as_ref()
            .into_iter()
            .flat_map(|records| records.loaded.contributions());
        #[cfg(not(feature = "rustc-driver"))]
        let loaded = std::iter::empty();
        kept.chain(loaded).collect()
    }

    /// Keep `contributions`, a plan of `graph`'s, for the next plan, and
    /// each crate's where its records are kept.
    #[cfg_attr(not(feature = "rustc-driver"), allow(unused_variables))]
    pub(crate) fn keep_contributions(
        &mut self,
        contributions: crate::surface::facade::contribution::Contributions,
        graph: &api::Graph<impl api::Phase>,
    ) {
        #[cfg(feature = "rustc-driver")]
        if let (Some(records), Some(items)) = (&mut self.records, &self.items) {
            records.sources();
            records
                .sources
                .publish_facade(&contributions, items, graph, &mut records.loaded);
        }
        self.contributions = Some(std::sync::Arc::new(contributions));
    }

    /// Each item's record a classification of `graph` may take: the last
    /// one this owner classified, then each crate's kept records, read now
    /// if not yet.
    ///
    /// Only a classification anew asks for them, of an API whose
    /// classification is stored nowhere, so the parts the last replay kept
    /// are another classification's: they are dropped first, and a round
    /// never holds the last round's parts beside its own (#2698).
    pub(crate) fn earlier(
        &mut self,
        graph: &api::Graph<impl api::Phase>,
    ) -> Vec<&super::items::Items> {
        self.held = None;
        self.load(graph);
        let kept = self.items.as_deref().into_iter();
        #[cfg(feature = "rustc-driver")]
        let loaded = self
            .records
            .as_ref()
            .into_iter()
            .flat_map(|records| records.loaded.items());
        #[cfg(not(feature = "rustc-driver"))]
        let loaded = std::iter::empty();
        kept.chain(loaded).collect()
    }
}

impl ClassifiedParts {
    /// These parts again, sharing every ledger, charged on an API graph
    /// whose usage is `now` in place of `then`.
    pub(super) fn share(&self, then: api::Usage, now: api::Usage) -> Result<Self, Error> {
        let reseat = |charged: usize, then: usize, now: usize| {
            charged
                .checked_sub(then)
                .and_then(|own| own.checked_add(now))
                .ok_or(Error::Cardinality)
        };
        Ok(Self {
            definitions: std::sync::Arc::clone(&self.definitions),
            outcomes: std::sync::Arc::clone(&self.outcomes),
            support: std::sync::Arc::clone(&self.support),
            canonical: self.canonical,
            encoded: None,
            fingerprint: self.fingerprint,
            resolved: self.resolved.clone(),
            allocation: crate::contract::Usage {
                items: reseat(self.allocation.items, then.items, now.items)?,
                bytes: reseat(self.allocation.bytes, then.bytes, now.bytes)?,
            },
        })
    }
}
