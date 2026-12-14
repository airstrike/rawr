//! Canonical pre-link runner manifest and generated files.

use crate::bridge::BuildRequestKey;
use sha2::{Digest as _, Sha256};

/// Source-location-independent native inventory metadata.
pub mod coverage;

const SCHEMA: u32 = 7;
const WIRE_VERSION: u32 = 2;
const RUNTIME_VERSION: u32 = 10;
/// The generator's word among the five that end a carrier.
const GENERATOR_WORD: usize = 2;
/// The generator a fixture's manifest and carrier name: a carrier is read
/// whatever generator wrote it.
#[cfg(any(test, feature = "test-fixtures"))]
const FIXTURE_GENERATOR: crate::generator::Version = crate::generator::Version::new(0, 0);

/// One normalized generated file.
#[derive(Clone)]
pub struct File {
    path: Box<str>,
    bytes: Box<[u8]>,
    digest: [u8; 32],
}

/// One ordered runtime-table entry sealed before linking.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Entry {
    identity: [u8; 32],
    signature: [u8; 32],
    arguments: u32,
}

/// Exact generated evidence compiled into the runner.
pub struct GeneratedManifest {
    build: BuildRequestKey,
    files: Box<[FileRecord]>,
    entries: Box<[Entry]>,
    coverage: coverage::Inventory,
    source_map: Box<[u8]>,
    source_map_digest: [u8; 32],
    schema: u32,
    wire: u32,
    generator: u32,
    runtime: u32,
    profile: u32,
}

/// Opaque authentication of one exact manifest carrier embedded in a runner.
pub struct Carrier {
    identity: [u8; 32],
    entries: Box<[Entry]>,
    coverage: coverage::Inventory,
}

/// One generated file as a manifest records it: its path, its length and
/// its digest.
#[derive(Clone)]
pub struct FileRecord {
    pub(crate) path: Box<str>,
    pub(crate) bytes: usize,
    pub(crate) digest: [u8; 32],
}

impl FileRecord {
    /// The record of the file at `path` of `bytes` bytes whose digest is
    /// `digest`. It proves nothing: the manifest it joins hashes what it
    /// records.
    #[must_use]
    pub fn new(path: impl Into<Box<str>>, bytes: usize, digest: [u8; 32]) -> Self {
        Self {
            path: path.into(),
            bytes,
            digest,
        }
    }

    /// The file's digest.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

impl File {
    pub fn new(path: impl Into<Box<str>>, bytes: Box<[u8]>, digest: [u8; 32]) -> Self {
        Self {
            path: path.into(),
            bytes,
            digest,
        }
    }

    /// Return the portable relative path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Borrow the exact normalized bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Borrow the exact content digest.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

impl Entry {
    /// The row of the operation `identity`, whose generated call has
    /// `signature` and takes `arguments` positional values. A row alone
    /// holds no invariant: the manifest that holds it is validated whole.
    #[must_use]
    pub const fn new(identity: [u8; 32], signature: [u8; 32], arguments: u32) -> Self {
        Self {
            identity,
            signature,
            arguments,
        }
    }

    /// Borrow the stable semantic operation identity.
    #[must_use]
    pub const fn identity(&self) -> &[u8; 32] {
        &self.identity
    }

    /// Borrow the exact generated-call signature digest.
    #[must_use]
    pub const fn signature(&self) -> &[u8; 32] {
        &self.signature
    }

    /// Return the exact positional argument count accepted by the thunk.
    #[must_use]
    pub const fn arguments(&self) -> u32 {
        self.arguments
    }
}

impl GeneratedManifest {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn new(
        build: BuildRequestKey,
        files: Box<[FileRecord]>,
        entries: Box<[Entry]>,
        source_map: Box<[u8]>,
        source_map_digest: [u8; 32],
    ) -> Self {
        Self::with_coverage(
            build,
            files,
            entries,
            coverage::Inventory::empty(),
            source_map,
            source_map_digest,
            FIXTURE_GENERATOR,
        )
    }

    /// The manifest of the files `generator` wrote, which its carrier names.
    #[allow(clippy::too_many_arguments)]
    pub fn with_coverage(
        build: BuildRequestKey,
        files: Box<[FileRecord]>,
        entries: Box<[Entry]>,
        coverage: coverage::Inventory,
        source_map: Box<[u8]>,
        source_map_digest: [u8; 32],
        generator: crate::generator::Version,
    ) -> Self {
        Self {
            build,
            files,
            entries,
            coverage,
            source_map,
            source_map_digest,
            schema: SCHEMA,
            wire: WIRE_VERSION,
            generator: generator.get(),
            runtime: RUNTIME_VERSION,
            profile: crate::profile::version(),
        }
    }

    /// Return the exact cache lookup key.
    #[must_use]
    pub const fn build_request_key(&self) -> BuildRequestKey {
        self.build
    }

    /// Iterate exact ordered table entries.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> {
        self.entries.iter()
    }

    /// Borrow the canonical source map.
    #[must_use]
    pub fn source_map(&self) -> &[u8] {
        &self.source_map
    }

    pub fn digest(&self) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(b"rawr.import.generated-manifest/v2");
        digest.update(self.build.as_bytes());
        for file in &self.files {
            digest.update(
                u64::try_from(file.path.len())
                    .unwrap_or(u64::MAX)
                    .to_le_bytes(),
            );
            digest.update(file.path.as_bytes());
            digest.update(u64::try_from(file.bytes).unwrap_or(u64::MAX).to_le_bytes());
            digest.update(file.digest);
        }
        for entry in &self.entries {
            digest.update(entry.identity);
            digest.update(entry.signature);
            digest.update(entry.arguments.to_le_bytes());
        }
        digest.update(self.coverage.digest());
        digest.update(self.schema.to_le_bytes());
        digest.update(self.wire.to_le_bytes());
        digest.update(self.generator.to_le_bytes());
        digest.update(self.runtime.to_le_bytes());
        digest.update(self.profile.to_le_bytes());
        digest.finalize().into()
    }

    /// Encode the exact derived bytes compiled into the runner.
    pub fn carrier(&self) -> Result<Box<[u8]>, Error> {
        let mut bytes = Vec::new();
        let estimated = self
            .files
            .iter()
            .try_fold(8_usize + 32 + 8, |size, file| {
                size.checked_add(8 + 8 + 32)?.checked_add(file.path.len())
            })
            .and_then(|size| size.checked_add(8))
            .and_then(|size| size.checked_add(self.entries.len().checked_mul(68)?))
            .and_then(|size| size.checked_add(8 + self.coverage.bytes().len()))
            .and_then(|size| size.checked_add(8 + 5 * 4))
            .ok_or(Error::Carrier)?;
        bytes
            .try_reserve_exact(estimated)
            .map_err(|_| Error::Carrier)?;
        bytes.extend_from_slice(b"RAWRGM01");
        bytes.extend_from_slice(self.build.as_bytes());
        push_length(&mut bytes, self.files.len())?;
        for file in &self.files {
            push_length(&mut bytes, file.path.len())?;
            bytes.extend_from_slice(file.path.as_bytes());
            push_length(&mut bytes, file.bytes)?;
            bytes.extend_from_slice(&file.digest);
        }
        push_length(&mut bytes, self.entries.len())?;
        for entry in &self.entries {
            bytes.extend_from_slice(&entry.identity);
            bytes.extend_from_slice(&entry.signature);
            bytes.extend_from_slice(&entry.arguments.to_le_bytes());
        }
        push_length(&mut bytes, self.coverage.bytes().len())?;
        bytes.extend_from_slice(self.coverage.bytes());
        push_length(&mut bytes, 0)?;
        bytes.extend_from_slice(&self.schema.to_le_bytes());
        bytes.extend_from_slice(&self.wire.to_le_bytes());
        bytes.extend_from_slice(&self.generator.to_le_bytes());
        bytes.extend_from_slice(&self.runtime.to_le_bytes());
        bytes.extend_from_slice(&self.profile.to_le_bytes());
        if bytes.len() != estimated {
            return Err(Error::Carrier);
        }
        Ok(bytes.into_boxed_slice())
    }

    /// Validate every manifest/file/table invariant before cache publication.
    /// The generator is the request's, which its keys hold, so only the
    /// model's versions are checked.
    pub fn validate(&self, files: &[File]) -> Result<(), Error> {
        if self.schema != SCHEMA
            || self.wire != WIRE_VERSION
            || self.runtime != RUNTIME_VERSION
            || self.profile != crate::profile::version()
        {
            return Err(Error::Schema);
        }
        if self.files.len() != files.len() {
            return Err(Error::FileCardinality);
        }
        for (expected, actual) in self.files.iter().zip(files) {
            if expected.path != actual.path
                || expected.bytes != actual.bytes.len()
                || expected.digest != actual.digest
            {
                return Err(Error::FileDrift);
            }
        }
        if self
            .files
            .windows(2)
            .any(|pair| pair[0].path >= pair[1].path)
        {
            return Err(Error::FileOrder);
        }
        if repeats_identity(&self.entries) {
            return Err(Error::EntryOrder);
        }
        self.coverage.validate(&self.entries)?;
        let source_map_digest: [u8; 32] = Sha256::digest(&self.source_map).into();
        if source_map_digest != self.source_map_digest {
            return Err(Error::SourceMap);
        }
        Ok(())
    }
}

/// The model's versions a carrier ends with, in order: schema, wire,
/// runtime and profile. The generator's word sits between wire and runtime
/// ([`GENERATOR_WORD`]); it is part of the carrier's identity, and no reader
/// compares it, since the keys that found the runner hold it.
#[must_use]
pub const fn carrier_versions() -> [u32; 4] {
    [
        SCHEMA,
        WIRE_VERSION,
        RUNTIME_VERSION,
        crate::profile::version(),
    ]
}

/// The canonical carrier of a manifest with no files, these entries, an
/// empty inventory and no source map, as the current versions write it.
#[cfg(any(test, feature = "test-fixtures"))]
#[must_use]
pub fn carrier_fixture(entries: &[([u8; 32], [u8; 32], u32)]) -> Vec<u8> {
    carrier_fixture_covering(entries, &[])
}

/// [`carrier_fixture`], its inventory covering each of `covered`: a use
/// bound to the entry at its index, as a runner built with that use
/// carries it.
#[cfg(any(test, feature = "test-fixtures"))]
#[must_use]
pub fn carrier_fixture_covering(
    entries: &[([u8; 32], [u8; 32], u32)],
    covered: &[(usize, coverage::Use<'_>)],
) -> Vec<u8> {
    let coverage = coverage::Inventory::covering(covered);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RAWRGM01");
    bytes.extend_from_slice(&[3; 32]);
    bytes.extend_from_slice(&0_u64.to_le_bytes());
    bytes.extend_from_slice(&(entries.len() as u64).to_le_bytes());
    for (identity, signature, arguments) in entries {
        bytes.extend_from_slice(identity);
        bytes.extend_from_slice(signature);
        bytes.extend_from_slice(&arguments.to_le_bytes());
    }
    bytes.extend_from_slice(&(coverage.bytes().len() as u64).to_le_bytes());
    bytes.extend_from_slice(coverage.bytes());
    bytes.extend_from_slice(&0_u64.to_le_bytes());
    let mut versions = carrier_versions().to_vec();
    versions.insert(GENERATOR_WORD, FIXTURE_GENERATOR.get());
    for version in versions {
        bytes.extend_from_slice(&version.to_le_bytes());
    }
    bytes
}

pub fn carrier_identity(bytes: &[u8]) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"rawr.import.generated-carrier/v2");
    digest.update(bytes);
    digest.finalize().into()
}

impl Carrier {
    /// Authenticate the canonical manifest carrier compiled into a runner.
    /// It is a file the runner includes, never an IPC frame, so its counts
    /// are bound by its own bytes alone: the native universe's carrier
    /// passes the 16 MiB a frame holds.
    pub fn transform(mut bytes: &[u8]) -> Result<Self, Error> {
        let original = bytes;
        if take(&mut bytes, 8)? != b"RAWRGM01" {
            return Err(Error::Carrier);
        }
        // The versions end the carrier: one in another model's format says
        // so before its body is read in a format it may not share. Its
        // generator's word is not a format.
        let versions = original
            .rchunks_exact(4)
            .take(5)
            .rev()
            .enumerate()
            .filter(|(word, _)| *word != GENERATOR_WORD)
            .map(|(_, version)| {
                u32::from_le_bytes([version[0], version[1], version[2], version[3]])
            });
        if original.len() < 8 + 20 || !versions.eq(carrier_versions()) {
            return Err(Error::Schema);
        }
        let _build = take(&mut bytes, 32)?;
        let files = take_length(&mut bytes)?;
        if files > bytes.len() {
            return Err(Error::Carrier);
        }
        for _ in 0..files {
            let path = take_length(&mut bytes)?;
            let _ = take(&mut bytes, path)?;
            let _file_bytes = take_length(&mut bytes)?;
            let _digest = take(&mut bytes, 32)?;
        }
        let entry_count = take_length(&mut bytes)?;
        if entry_count > bytes.len() / 68 {
            return Err(Error::Carrier);
        }
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(entry_count)
            .map_err(|_| Error::Carrier)?;
        for _ in 0..entry_count {
            let identity = take(&mut bytes, 32)?
                .try_into()
                .map_err(|_| Error::Carrier)?;
            let signature = take(&mut bytes, 32)?
                .try_into()
                .map_err(|_| Error::Carrier)?;
            let arguments = u32::from_le_bytes(
                take(&mut bytes, 4)?
                    .try_into()
                    .map_err(|_| Error::Carrier)?,
            );
            entries.push(Entry::new(identity, signature, arguments));
        }
        let coverage_length = take_length(&mut bytes)?;
        let coverage = coverage::Inventory::decode(take(&mut bytes, coverage_length)?, &entries)?;
        let source_map = take_length(&mut bytes)?;
        let _ = take(&mut bytes, source_map)?;
        let schema = take_u32(&mut bytes)?;
        let wire = take_u32(&mut bytes)?;
        let _generator = take_u32(&mut bytes)?;
        let runtime = take_u32(&mut bytes)?;
        let profile = take_u32(&mut bytes)?;
        if !bytes.is_empty()
            || schema != SCHEMA
            || wire != WIRE_VERSION
            || runtime != RUNTIME_VERSION
            || profile != crate::profile::version()
            || repeats_identity(&entries)
        {
            return Err(Error::Carrier);
        }
        Ok(Self {
            identity: carrier_identity(original),
            entries: entries.into_boxed_slice(),
            coverage,
        })
    }

    /// Borrow the exact manifest-carrier identity.
    #[must_use]
    pub const fn identity(&self) -> &[u8; 32] {
        &self.identity
    }

    /// Match compiler-derived use facts to exact generated metadata only.
    /// A successful match does not establish live-process or admission authority.
    pub fn cover<'c, 'u, F, M>(
        &'c self,
        used: coverage::Use<'u>,
        functions: F,
        mappers: M,
    ) -> Option<coverage::Matched<'c>>
    where
        F: ExactSizeIterator<Item = coverage::Function<'u>> + Clone,
        M: ExactSizeIterator<Item = coverage::Mapper<'u>> + Clone,
    {
        coverage::cover(self, used, functions, mappers)
    }

    /// The positions of `used`'s types at which the carrier holds the item
    /// `used` names at a trait's stand-in where `used` gives a type of its
    /// own, the same use at every other fact (D1156.2, D1156.3). It is no
    /// match: the use runs native once the values of those types cross as
    /// the stand-in. `None` when the carrier holds it at no stand-in.
    pub fn stands_in<'u, F, M>(
        &self,
        used: coverage::Use<'u>,
        functions: F,
        mappers: M,
    ) -> Option<Box<[usize]>>
    where
        F: ExactSizeIterator<Item = coverage::Function<'u>> + Clone,
        M: ExactSizeIterator<Item = coverage::Mapper<'u>> + Clone,
    {
        coverage::stands_in(self, used, functions, mappers)
    }

    /// Whether the carrier holds the row its stand-in `stand_in` holds a
    /// native value of `hidden` by (D1200.2). A save whose callable gives
    /// a native type the runner holds no row of is refused (D1157.3).
    #[must_use]
    pub fn holds_row(
        &self,
        stand_in: &rawr_import_vocabulary::classify::representability::convert::Type,
        hidden: &rawr_import_vocabulary::classify::representability::convert::Type,
    ) -> bool {
        coverage::holds_row(self, Some(stand_in), hidden)
    }

    /// Whether the carrier holds a row any of its stand-ins holds a native
    /// value of `hidden` by ([`Self::holds_row`]).
    #[must_use]
    pub fn holds_hidden(
        &self,
        hidden: &rawr_import_vocabulary::classify::representability::convert::Type,
    ) -> bool {
        coverage::holds_row(self, None, hidden)
    }

    /// Whether the carrier holds the item `selector` names at any instance,
    /// at a trait's stand-in included. A generic it holds at no instance
    /// has no native code in the runner, so each use of it runs from source
    /// (D1156.4). `None` for a selector that names no item.
    #[must_use]
    pub fn holds(&self, selector: &rawr_identity::Selector) -> Option<bool> {
        coverage::holds(self, selector)
    }

    /// Borrow the canonical inventory digest; this is metadata, not authority.
    #[must_use]
    pub const fn coverage_digest(&self) -> &[u8; 32] {
        self.coverage.digest()
    }

    /// Prove that the manifest contains one exact generated adapter row.
    #[must_use]
    pub fn contains(&self, identity: &[u8; 32], signature: &[u8; 32], arguments: u32) -> bool {
        self.entries.iter().any(|entry| {
            entry.identity() == identity
                && entry.signature() == signature
                && entry.arguments() == arguments
        })
    }

    /// Prove that the manifest contains each of `rows`, exact generated
    /// adapter rows, as [`Self::contains`] proves one, with one pass over
    /// its entries for them all.
    #[must_use]
    pub fn contains_all<'r>(
        &self,
        rows: impl IntoIterator<Item = (&'r [u8; 32], &'r [u8; 32], u32)>,
    ) -> bool {
        // Each identity is one entry's (`repeats_identity`).
        let entries = self
            .entries
            .iter()
            .map(|entry| (entry.identity(), entry))
            .collect::<std::collections::HashMap<_, _>>();
        rows.into_iter().all(|(identity, signature, arguments)| {
            entries.get(identity).is_some_and(|entry| {
                entry.signature() == signature && entry.arguments() == arguments
            })
        })
    }
}

/// Deterministic generated-manifest drift.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("generated manifest schema or component version changed")]
    Schema,
    #[error("generated file is missing or extra")]
    FileCardinality,
    #[error("generated file path, length, or digest changed")]
    FileDrift,
    #[error("generated file order is not canonical")]
    FileOrder,
    #[error("generated table entry is duplicate, colliding, or reordered")]
    EntryOrder,
    #[error("generated source map digest changed")]
    SourceMap,
    #[error("generated manifest carrier exceeded its deterministic bound")]
    Carrier,
}

/// Whether two of `entries` share an identity.
fn repeats_identity(entries: &[Entry]) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(entries.len());
    entries.iter().any(|entry| !seen.insert(&entry.identity))
}

fn push_length(bytes: &mut Vec<u8>, value: usize) -> Result<(), Error> {
    let value = u64::try_from(value).map_err(|_| Error::Carrier)?;
    bytes.extend_from_slice(&value.to_le_bytes());
    Ok(())
}

fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Result<&'a [u8], Error> {
    if length > bytes.len() {
        return Err(Error::Carrier);
    }
    let (value, remaining) = bytes.split_at(length);
    *bytes = remaining;
    Ok(value)
}

fn take_length(bytes: &mut &[u8]) -> Result<usize, Error> {
    let value = u64::from_le_bytes(take(bytes, 8)?.try_into().map_err(|_| Error::Carrier)?);
    usize::try_from(value).map_err(|_| Error::Carrier)
}

fn take_u32(bytes: &mut &[u8]) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        take(bytes, 4)?.try_into().map_err(|_| Error::Carrier)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::{carrier_fixture, Carrier};

    /// The floor's `boxed` at `Widget`'s stand-in serves a use of `boxed`
    /// at a crate type of its own, and no use that differs elsewhere. The
    /// carrier holds `boxed` at some instance, and an item it has no row
    /// of at none.
    #[test]
    fn a_use_at_a_type_of_its_own_stands_in_where_the_floor_holds_the_stand_in() {
        use super::coverage::Use;
        use rawr_identity::{Definition, Selector};
        use rawr_import_vocabulary::classify::representability::{convert::Type, object};
        let nominal = |byte| Type::Nominal {
            definition: Definition::authenticated([byte; 32]),
            arguments: Box::default(),
        };
        let stand_in = Type::Object(Box::new(object::Object::new(
            rawr_identity::object::Pointer::StandIn,
            Definition::authenticated([9; 32]),
            Box::new([nominal(1)]),
            Vec::new(),
        )));
        let selector = Selector::Function {
            item: Definition::authenticated([41; 32]),
        };
        let used = |types: &'static [Type]| Use {
            path: "widgets::boxed",
            definition: None,
            selector: &selector,
            endpoint: None,
            types,
            constants: &[],
            slots: &[],
            impls: &[],
        };
        let held: &'static [Type] = Box::leak(Box::new([nominal(1), stand_in]));
        let bytes = super::carrier_fixture_covering(&[([42; 32], [43; 32], 1)], &[(0, used(held))]);
        let carrier = Carrier::transform(&bytes).expect("the fixture's carrier reads");
        let stands_in =
            |types| carrier.stands_in(used(types), std::iter::empty(), std::iter::empty());
        assert_eq!(
            stands_in(Box::leak(Box::new([nominal(1), nominal(2)]))).as_deref(),
            Some(&[1][..])
        );
        assert!(stands_in(Box::leak(Box::new([nominal(3), nominal(2)]))).is_none());
        assert!(stands_in(held).is_none());
        assert_eq!(carrier.holds(&selector), Some(true));
        let other = Selector::Function {
            item: Definition::authenticated([40; 32]),
        };
        assert_eq!(carrier.holds(&other), Some(false));
    }

    /// A carrier that holds many items at `Widget`'s stand-in gives a use
    /// the stand-in of its own item alone: by its selector where that names
    /// the item, whatever path reached it, and by its path where it doesn't.
    #[test]
    fn a_use_stands_in_only_where_its_own_item_is_held() {
        use super::coverage::Use;
        use rawr_identity::{Definition, Selector};
        use rawr_import_vocabulary::classify::representability::{convert::Type, object};
        let nominal = |byte| Type::Nominal {
            definition: Definition::authenticated([byte; 32]),
            arguments: Box::default(),
        };
        let stand_in = Type::Object(Box::new(object::Object::new(
            rawr_identity::object::Pointer::StandIn,
            Definition::authenticated([9; 32]),
            Box::default(),
            Vec::new(),
        )));
        let function = |byte| Selector::Function {
            item: Definition::authenticated([byte; 32]),
        };
        fn used<'u>(path: &'u str, selector: &'u Selector, types: &'u [Type]) -> Use<'u> {
            Use {
                path,
                definition: None,
                selector,
                endpoint: None,
                types,
                constants: &[],
                slots: &[],
                impls: &[],
            }
        }
        // Each item, and the position the carrier holds it at the stand-in
        // at, if any.
        let items = [
            ("widgets::boxed", function(41), Some(0)),
            ("widgets::paired", function(40), Some(1)),
            ("widgets::plain", function(42), None),
            ("widgets::Framed", Selector::Declaration, Some(0)),
            ("widgets::Frame", Selector::Declaration, Some(1)),
        ];
        let held = items.each_ref().map(|(_, _, position)| {
            let mut types = [nominal(1), nominal(1)];
            if let Some(position) = *position {
                types[position] = stand_in.clone();
            }
            types
        });
        let entries = [1, 2, 3, 4, 5].map(|byte| ([byte; 32], [0; 32], 0));
        let covered = items
            .iter()
            .zip(&held)
            .enumerate()
            .map(|(at, ((path, selector, _), types))| (at, used(path, selector, types)))
            .collect::<Vec<_>>();
        let bytes = super::carrier_fixture_covering(&entries, &covered);
        let carrier = Carrier::transform(&bytes).expect("the fixture's carrier reads");
        for (path, selector, position) in &items {
            for given in 0..2 {
                let mut types = [nominal(1), nominal(1)];
                types[given] = nominal(2);
                let stands_in = |path| {
                    carrier.stands_in(
                        used(path, selector, &types),
                        std::iter::empty(),
                        std::iter::empty(),
                    )
                };
                let expected = (*position == Some(given)).then(|| Box::from([given]));
                assert_eq!(stands_in(path), expected, "{path} at {given}");
                let elsewhere = match selector {
                    Selector::Declaration => None,
                    _ => expected,
                };
                assert_eq!(stands_in("facade::other"), elsewhere, "{path} at {given}");
            }
        }
    }

    #[test]
    fn generated_carrier_authenticates_only_exact_rows_and_rejects_duplicate_or_tamper() {
        let bytes = carrier_fixture(&[([5; 32], [7; 32], 2)]);
        let proof = Carrier::transform(&bytes).expect("canonical carrier authenticates");
        assert!(proof.contains(&[5; 32], &[7; 32], 2));
        assert!(!proof.contains(&[6; 32], &[7; 32], 2));
        assert!(!proof.contains(&[5; 32], &[8; 32], 2));
        assert!(!proof.contains(&[5; 32], &[7; 32], 3));

        let duplicate = carrier_fixture(&[([5; 32], [7; 32], 2), ([5; 32], [8; 32], 3)]);
        assert!(Carrier::transform(&duplicate).is_err());

        let mut tampered = bytes;
        *tampered.last_mut().expect("carrier is nonempty") ^= 1;
        assert!(Carrier::transform(&tampered).is_err());
    }

    #[test]
    fn prior_manifest_schema_and_inventory_versions_fail_closed() {
        let mut bytes = carrier_fixture(&[]);
        let schema = bytes.len() - 20;
        bytes[schema..schema + 4].copy_from_slice(&6_u32.to_le_bytes());
        assert!(matches!(
            Carrier::transform(&bytes),
            Err(super::Error::Schema)
        ));

        let mut bytes = carrier_fixture(&[]);
        let wire = bytes.len() - 16;
        bytes[wire] ^= 1;
        assert!(matches!(
            Carrier::transform(&bytes),
            Err(super::Error::Schema)
        ));

        let mut bytes = carrier_fixture(&[]);
        // Header, build, file count, entry count, inventory byte count.
        let inventory = 8 + 32 + 8 + 8 + 8;
        bytes[inventory..inventory + 4].copy_from_slice(&0_u32.to_le_bytes());
        assert!(Carrier::transform(&bytes).is_err());
    }

    /// A carrier another generator wrote authenticates, under an identity
    /// of its own: the keys that found its runner hold the generator, and
    /// the carrier's format is the model's (D1179).
    #[test]
    fn a_carrier_of_another_generator_authenticates_under_its_own_identity() {
        let bytes = carrier_fixture(&[([5; 32], [7; 32], 2)]);
        let mut other = bytes.clone();
        let generator = other.len() - 12;
        other[generator] ^= 1;
        let current = Carrier::transform(&bytes).expect("the fixture's carrier authenticates");
        let other = Carrier::transform(&other).expect("another generator's carrier authenticates");
        assert!(other.contains(&[5; 32], &[7; 32], 2));
        assert_ne!(current.identity(), other.identity());
    }
}
