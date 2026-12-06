//! The stored API product's schema.

// Only the driver's store and the tests read it.
#![cfg(any(test, feature = "rustc-driver"))]

/// The stored API product's schema: its codec with the versions the action
/// key carries, so an entry an older canonicalizer or extraction protocol
/// wrote has another schema and the store evicts it (#630).
pub(crate) const SCHEMA: u32 = crate::node::reader_schema(
    4,
    &[
        rawr_import_model::api::CANONICALIZER_VERSION,
        crate::extract::protocol::SCHEMA,
    ],
);
