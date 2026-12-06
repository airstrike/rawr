//! Native metadata carriers for the tests here and those of the crates
//! above (D1176.5).

use rawr_import_model::runner::manifest::Carrier;

/// Versioned empty metadata fixture, never a live native admission.
pub fn carrier() -> Carrier {
    carrier_entries(&[])
}

pub fn carrier_entries(entries: &[([u8; 32], [u8; 32], u32)]) -> Carrier {
    Carrier::transform(&carrier_bytes(entries)).unwrap()
}

pub fn carrier_bytes(entries: &[([u8; 32], [u8; 32], u32)]) -> Vec<u8> {
    rawr_import_model::runner::manifest::carrier_fixture(entries)
}
