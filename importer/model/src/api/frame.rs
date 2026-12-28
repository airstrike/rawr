//! A graph framed by another build's context and invocations.
//!
//! A graph's canonical encoding is a head that names its context and its
//! invocations, `{"schema":3,"context":…,"invocations":…,`, then the body
//! its ledgers were encoded into. A native edit that changes no crate's API,
//! such as a private field, gives a new build whose sidecars canonicalize to
//! the same semantic content: the ledgers and the body are the last graph's,
//! and only the head is this build's. Framing the kept graph with the new
//! head copies the body once and decodes nothing (#1786).

#[cfg(not(target_arch = "wasm32"))]
use super::{selected, semantic, Account, Graph, Raw};
use super::{Context, Error, Invocation, Result};
use serde::Serialize;

/// Where a canonical encoding's body begins, and the schema its head names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Head {
    schema: Option<u32>,
    length: usize,
}

#[derive(Serialize)]
struct Framing<C, I> {
    #[serde(skip_serializing_if = "Option::is_none")]
    schema: Option<u32>,
    context: C,
    invocations: I,
}

impl Head {
    /// The head of an encoding whose first `length` bytes name its schema,
    /// context and invocations.
    pub(crate) const fn new(schema: Option<u32>, length: usize) -> Self {
        Self { schema, length }
    }

    /// The head `canonical` opens with under `context` and `invocations`,
    /// when it opens with one.
    pub(crate) fn of(
        canonical: &[u8],
        schema: Option<u32>,
        context: &Context,
        invocations: &[Invocation],
    ) -> Option<Self> {
        let head = encode(schema, context, invocations).ok()?;
        canonical.starts_with(&head).then_some(Self {
            schema,
            length: head.len(),
        })
    }
}

/// `{"schema":…,"context":…,"invocations":…,` with no closing brace: the
/// fields a body follows.
fn encode(
    schema: Option<u32>,
    context: impl Serialize,
    invocations: impl Serialize,
) -> Result<Vec<u8>> {
    let mut head = serde_json::to_vec(&Framing {
        schema,
        context,
        invocations,
    })
    .map_err(|error| Error::Extraction {
        code: "canonical-head-encoding",
        reason: error.to_string().into_boxed_str(),
    })?;
    head.pop();
    head.push(b',');
    Ok(head)
}

/// The current encoding of the stored semantic `body`, whose sections are
/// `sections`, under `context` and `invocations`, with its head: this
/// build's head before the stored body, shared and never copied, when the
/// current encoding is exactly that, as it is of every body a capture
/// wrote; else the sections encoded again.
///
/// # Errors
///
/// [`Error::Extraction`] when the stored head names another context or
/// other invocations, or what `account` or the allocator refuses.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn replayed(
    body: &super::Shared,
    sections: &semantic::Sections<'_>,
    context: &Context,
    invocations: &[Invocation],
    account: &mut Account,
) -> Result<(super::canonical::Canonical, Option<Head>)> {
    let schema = sections.schema();
    let stored = encode(
        schema,
        semantic::Context(context),
        semantic::Invocations(invocations),
    )?;
    let head = encode(schema, context, invocations)?;
    if let Some(fields) = body.strip_prefix(stored.as_slice())
        && semantic::is_current(sections, context, invocations, [&head, fields])?
    {
        semantic::admit(head.len() + fields.len(), account)?;
        let length = head.len();
        let canonical = super::canonical::Canonical::framed(head, body.after(stored.len()));
        return Ok((canonical, Some(Head::new(schema, length))));
    }
    let (canonical, schema) = semantic::current(sections, context, invocations, account)?;
    let head = Head::of(&canonical, schema, context, invocations);
    Ok((canonical.into(), head))
}

/// The schema the head of a captured graph's encodings names.
#[cfg(not(target_arch = "wasm32"))]
const SCHEMA: u32 = 3;

#[cfg(not(target_arch = "wasm32"))]
impl Raw {
    /// The raw and semantic encodings of `body`, a graph's body extraction
    /// encoded, its opening brace first, under `context` and `invocations`:
    /// each head spliced before the body, which gives the bytes encoding
    /// each whole document gives in one pass over the graph instead of
    /// four. `places` say where the ledgers extraction selects sit in the
    /// body. Each encoding is charged to `account`.
    ///
    /// # Errors
    ///
    /// [`Error::Extraction`] when `body` is no JSON object, or what
    /// `account` or the allocator refuses.
    pub fn encode(
        context: &Context,
        invocations: Vec<Invocation>,
        body: &[u8],
        places: std::sync::Arc<selected::Places>,
        account: &mut Account,
    ) -> Result<Self> {
        let Some(fields) = body.strip_prefix(b"{") else {
            return Err(Error::Extraction {
                code: "raw-canonical-encoding",
                reason: "a graph's body is a JSON object".into(),
            });
        };
        let raw = encode(Some(SCHEMA), context, &invocations)?;
        let head = Head::new(Some(SCHEMA), raw.len());
        let canonical = splice(raw, fields)?;
        account.items(1)?;
        account.bytes(canonical.len())?;
        let semantic = splice(
            encode(
                Some(SCHEMA),
                semantic::Context(context),
                semantic::Invocations(&invocations),
            )?,
            fields,
        )?;
        semantic::admit(semantic.len(), account)?;
        Ok(Self {
            universe: context.resolution_universe(),
            invocations,
            canonical,
            semantic,
            head: Some(head),
            places,
        })
    }

    /// The raw encoding: the body under its build's own head.
    #[must_use]
    pub fn canonical(&self) -> &[u8] {
        &self.canonical
    }

    /// The semantic encoding: the body under the head of what its build
    /// means.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn semantic(&self) -> &[u8] {
        &self.semantic
    }

    /// Encodings made whole, with no head a later build frames: a test's
    /// pre-policy evidence.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn of(
        invocations: Vec<Invocation>,
        canonical: Vec<u8>,
        semantic: Vec<u8>,
        universe: Option<[u8; 32]>,
    ) -> Self {
        Self {
            invocations,
            canonical,
            semantic,
            universe,
            head: None,
            places: std::sync::Arc::default(),
        }
    }
}

/// `head` followed by `fields`, a body after its opening brace.
#[cfg(not(target_arch = "wasm32"))]
fn splice(mut head: Vec<u8>, fields: &[u8]) -> Result<Vec<u8>> {
    head.try_reserve_exact(fields.len())
        .map_err(|source| Error::Allocation {
            operation: "raw canonical allocation",
            source,
        })?;
    head.extend_from_slice(fields);
    Ok(head)
}

#[cfg(not(target_arch = "wasm32"))]
impl Graph {
    /// This graph's ledgers under `context` and `invocations`: the graph a
    /// replay of its stored content gives for that build, when its semantic
    /// content is the one they name. `None` when it is not, or when this
    /// graph's encoding has no known head.
    ///
    /// # Errors
    ///
    /// [`Error::Extraction`] when the framed ledgers don't hold together,
    /// or what `account` or the allocator refuses.
    pub fn framed(
        &self,
        context: &Context,
        invocations: Vec<Invocation>,
        home: &semantic::Home,
        account: &mut super::Account,
    ) -> Result<Option<Self>> {
        let Some(head) = self.head else {
            return Ok(None);
        };
        if context.resolution_universe() != self.universe {
            return Ok(None);
        }
        let [body, rest] = self.canonical.after(head.length);
        let semantic_head = encode(
            head.schema,
            semantic::Context(context),
            semantic::Invocations(&invocations),
        )?;
        let meaning = home.fingerprint([semantic_head.as_slice(), body, rest]);
        if meaning != self.semantic_fingerprint {
            return Ok(None);
        }
        let current = encode(head.schema, context, &invocations)?;
        let length = current.len();
        // A stored body is shared with this graph, never copied.
        let canonical = self.canonical.reframed(head.length, current)?;
        account.items(1)?;
        account.bytes(canonical.len())?;
        let mut graph = Self {
            invocations: invocations.into(),
            definitions: std::sync::Arc::clone(&self.definitions),
            implementations: std::sync::Arc::clone(&self.implementations),
            scalar_predicate_proofs: std::sync::Arc::clone(&self.scalar_predicate_proofs),
            support: std::sync::Arc::clone(&self.support),
            index: std::sync::Arc::clone(&self.index),
            bindings: std::sync::Arc::clone(&self.bindings),
            roots: std::sync::Arc::clone(&self.roots),
            rejections: std::sync::Arc::clone(&self.rejections),
            exclusions: std::sync::Arc::clone(&self.exclusions),
            fingerprint: canonical.fingerprint(),
            canonical,
            semantic_fingerprint: self.semantic_fingerprint,
            head: Some(Head::new(head.schema, length)),
            stored: None,
            universe: self.universe,
            transaction: self.transaction,
            retained: self.retained,
            lookup: std::sync::Arc::clone(&self.lookup),
        };
        graph.validate_cardinality(account)?;
        graph.retained = graph
            .recount_retained()
            .ok_or(Error::Limit {
                resource: "retained graph usage",
                limit: usize::MAX,
                actual: usize::MAX,
            })?
            .usage();
        Ok(Some(graph))
    }
}
