//! Rawr's canonical copies of registry and git packages, which it writes
//! under its home and the importer shares per machine (D1126.1).

/// The file a canonical copy's package directory holds its pin in: the
/// copy's format and the original's checksum or commit (D1126.1).
pub const PIN_FILE: &str = ".rawr-pinned";
