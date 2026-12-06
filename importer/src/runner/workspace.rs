//! The generated runner's workspace, as the generator writes it and the
//! runner's build, its pieces and the store read it: where its files are,
//! its member crates, and the items of its sources.

pub mod item;
pub mod member;
mod sources;

pub use sources::{
    is_build_script, is_crate_root, is_generated_source, is_member_manifest, sync_sources,
    BINDINGS_PATH, BUILD_PATH, DIGESTS_EXTENSION, LIBRARY_PATH, LOCK_PATH, MANIFEST_PATH,
    PROGRAM_DIRECTORY, SOURCE_PATH, TABLES_PATH, TABLE_DIGESTS_PATH,
};
