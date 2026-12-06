//! What a sealed demand resolved under its contract: the record a warm
//! launch replays without classifying again.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};

use super::{adapter, Demand, Error, Sealed};
use crate::api;
use crate::contract::{self, Classified, Contract};

/// The record's format. Bump it when a field changes.
const SCHEMA: u32 = 1;

/// What a demand resolved under its contract: the contract's identity, the
/// raw and semantic fingerprints of the API it classified, its usage, the
/// digest of the demand's bytes and the demand's plans.
///
/// Only [`Demand::resolution`] mints one. Read back from the bytes it wrote
/// ([`Resolution::decode`]), it proves nothing alone: it is what a store held.
/// [`Demand::replay_resolved`] checks the demand bytes against it, and
/// `profile::contract::Parts::decode_resolved` the profile's API.
pub struct Resolution {
    contract: contract::fingerprint::Fingerprint,
    api: api::Fingerprint,
    semantic: api::Fingerprint,
    usage: contract::Usage,
    demand: [u8; 32],
    /// The record's encoding, its plans read back only when the demand is
    /// replayed.
    encoded: Box<[u8]>,
}

#[derive(Serialize)]
struct Encoding<'a, P: Serialize + ?Sized> {
    schema: u32,
    #[serde(with = "rawr_import_vocabulary::hex")]
    contract: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    api: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    semantic: [u8; 32],
    items: u64,
    bytes: u64,
    #[serde(with = "rawr_import_vocabulary::hex")]
    demand: [u8; 32],
    plans: &'a P,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decoding<'a> {
    schema: u32,
    #[serde(with = "rawr_import_vocabulary::hex")]
    contract: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    api: [u8; 32],
    #[serde(with = "rawr_import_vocabulary::hex")]
    semantic: [u8; 32],
    items: u64,
    bytes: u64,
    #[serde(with = "rawr_import_vocabulary::hex")]
    demand: [u8; 32],
    #[serde(borrow)]
    plans: &'a RawValue,
}

impl<B> Demand<Sealed, B> {
    /// The record of what this demand resolved under `contract`.
    ///
    /// # Errors
    ///
    /// [`Error::Encoding`] when the plans don't encode.
    ///
    /// # Panics
    ///
    /// When `contract` is not the contract this demand was sealed under: a
    /// wiring bug, as the pipeline records a demand under its own contract.
    pub fn resolution(&self, contract: &Contract<Classified>) -> Result<Resolution, Error> {
        assert!(
            self.contract == contract.fingerprint(),
            "a demand's resolution is recorded under the contract it was sealed under"
        );
        let usage = contract.usage();
        let demand: [u8; 32] = Sha256::digest(&self.canonical).into();
        let encoded = serde_json::to_vec(&Encoding {
            schema: SCHEMA,
            contract: *contract.fingerprint().as_bytes(),
            api: *contract.raw_fingerprint().as_bytes(),
            semantic: *contract.raw_graph().semantic_fingerprint().as_bytes(),
            items: u64::try_from(usage.items).unwrap_or(u64::MAX),
            bytes: u64::try_from(usage.bytes).unwrap_or(u64::MAX),
            demand,
            plans: &self.plans[..],
        })
        .map_err(|_| Error::Encoding)?;
        Ok(Resolution {
            contract: contract.fingerprint(),
            api: contract.raw_fingerprint(),
            semantic: contract.raw_graph().semantic_fingerprint(),
            usage,
            demand,
            encoded: encoded.into_boxed_slice(),
        })
    }
}

impl Resolution {
    /// The record's bytes.
    #[must_use]
    pub fn encode(&self) -> &[u8] {
        &self.encoded
    }

    /// The record `bytes` hold, when they are a record's exact encoding.
    ///
    /// # Errors
    ///
    /// [`Error::Canonical`] when they are not, or name another schema.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let decoded: Decoding<'_> = serde_json::from_slice(bytes).map_err(|_| Error::Canonical)?;
        let exact = serde_json::to_vec(&Encoding {
            schema: decoded.schema,
            contract: decoded.contract,
            api: decoded.api,
            semantic: decoded.semantic,
            items: decoded.items,
            bytes: decoded.bytes,
            demand: decoded.demand,
            plans: decoded.plans,
        })
        .map_err(|_| Error::Encoding)?;
        if exact.as_slice() != bytes || decoded.schema != SCHEMA {
            return Err(Error::Canonical);
        }
        Ok(Self {
            contract: contract::fingerprint::Fingerprint(decoded.contract),
            api: api::Fingerprint::from_bytes(decoded.api),
            semantic: api::Fingerprint::from_bytes(decoded.semantic),
            usage: contract::Usage {
                items: usize::try_from(decoded.items).map_err(|_| Error::Canonical)?,
                bytes: usize::try_from(decoded.bytes).map_err(|_| Error::Canonical)?,
            },
            demand: decoded.demand,
            encoded: Box::from(bytes),
        })
    }

    /// The contract the demand was resolved under.
    #[must_use]
    pub const fn contract(&self) -> contract::fingerprint::Fingerprint {
        self.contract
    }

    /// The raw fingerprint of the API the contract classified.
    #[must_use]
    pub const fn api(&self) -> api::Fingerprint {
        self.api
    }

    /// The semantic fingerprint of the API the contract classified.
    #[must_use]
    pub const fn semantic(&self) -> api::Fingerprint {
        self.semantic
    }

    /// The SHA-256 of the demand's canonical bytes.
    #[must_use]
    pub const fn demand(&self) -> &[u8; 32] {
        &self.demand
    }

    /// The contract's usage the demand's allocation starts from.
    pub(super) const fn usage(&self) -> contract::Usage {
        self.usage
    }

    /// The demand's plans, read back from the record.
    pub(super) fn plans(&self) -> Result<Vec<adapter::Plan>, Error> {
        let decoded: Decoding<'_> =
            serde_json::from_slice(&self.encoded).map_err(|_| Error::Canonical)?;
        serde_json::from_str(decoded.plans.get()).map_err(|_| Error::Canonical)
    }
}
