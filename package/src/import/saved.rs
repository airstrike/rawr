//! The installs a check keeps on disk, under its project's `target/rawr`,
//! so a check in a later process against the same API loads the crates'
//! facades rather than converting every item again (#2735), as Cargo
//! loads a dependency's `.rmeta` as it is.
//!
//! An install is a function of the contract, the API it classifies, the
//! registry it is installed over and the build of rawr that installs it,
//! and its file is named for their digest (`Key`). The file holds each
//! facade as it was installed, in order, with the digest its proof seals
//! (`host::facade::Stored`), the table that holds each crate type, what
//! installing them charged the check, and what the install reported. The
//! facades name each relation's and projection's case list by its place
//! among those the file wrote whole (`stored::cases`), so a list every
//! signature of a trait shares is written once and read as one allocation.
//! A load reads one facade at a time, builds it again, installs it as
//! the install did and links them by the same homes (D1212.2), so the
//! registry is the one the install made. A file that is missing, of another format or
//! key, cut short or whose facade seals another digest is a miss, and the
//! check installs afresh.
//!
//! A file is retired by the install made in its place: each fresh install
//! removes the project's other files, but for those its owner's checks
//! read or wrote, so the last process's installs are the ones kept.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import_model::contract::Allocation;
use rawr_import_vocabulary::written;
use rawr_runtime::{host, stored, Shared};
use sha2::{Digest as _, Sha256};

use super::{runner, Error};

const MAGIC: &[u8; 4] = b"RINS";

/// Bumped when what a file holds changes in a way the build doesn't show.
const FORMAT: u32 = 3;

const EXTENSION: &str = "install";

/// The installs one project's checks keep.
pub struct Saved {
    directory: PathBuf,
    /// The installs its owner's checks read or wrote, which a fresh
    /// install keeps.
    reached: BTreeSet<Key>,
}

/// What an install is made of: the build of rawr, the contract and the API
/// it classifies, and the registry it is installed over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key([u8; 32]);

impl Key {
    fn new(
        host: &host::Registry,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    ) -> Self {
        let mut digest = Sha256::new();
        let mut field = |bytes: &[u8]| {
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        };
        field(b"rawr.install");
        field(&FORMAT.to_le_bytes());
        field(super::BUILD.as_bytes());
        field(contract.fingerprint().as_bytes());
        field(contract.raw_fingerprint().as_bytes());
        field(&host.declared());
        Self(digest.finalize().into())
    }

    fn file_name(self) -> String {
        let mut name = String::with_capacity(72);
        for byte in self.0 {
            name.push_str(&format!("{byte:02x}"));
        }
        name.push('.');
        name.push_str(EXTENSION);
        name
    }
}

/// A registry with a contract's facades installed, and the lines its
/// install reports under `RAWR_VERBOSE=1`.
pub(super) struct Installed {
    pub(super) registry: host::Registry,
    pub(super) reports: Box<[Box<str>]>,
}

/// One install as its file holds it: what it charged, what it reported,
/// each facade, encoded apart, in the order it was installed, and the
/// root of the table that holds each crate type, by its identity. A facade
/// names the case lists the facades before it wrote, so each is read in
/// that order.
#[derive(Debug, PartialEq)]
struct File {
    charged: (u64, u64),
    reports: Box<[Box<str>]>,
    facades: Box<[Box<[u8]>]>,
    homes: Box<[([u8; 32], Box<str>)]>,
}

impl Saved {
    /// The installs kept in `directory`.
    pub(super) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            reached: BTreeSet::new(),
        }
    }

    /// Whether these are the installs kept in `directory`.
    pub(super) fn is_in(&self, directory: &Path) -> bool {
        self.directory == directory
    }

    /// `contract`'s facades installed over `host`, and what the install
    /// reported: loaded from the install kept for them, else installed
    /// afresh and kept. Only a fresh install's failure is an error.
    pub(super) fn installed(
        &mut self,
        host: &Shared<host::Registry>,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
        allocation: &mut Allocation,
    ) -> Result<Installed, Error> {
        let key = Key::new(host, contract);
        self.reached.insert(key);
        // Why the file kept for this key is not loaded: none when no file
        // is kept, as before the first install.
        let mut missed = None;
        if let Ok(file) = std::fs::File::open(self.directory.join(key.file_name())) {
            let mut loading = allocation.fork();
            let kept = Kept::open(std::io::BufReader::new(file), key)
                .and_then(|kept| kept.installed(host, &mut loading));
            match kept {
                Ok(installed) => {
                    allocation.join(loading)?;
                    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                        eprintln!(
                            "rawr: the dependency APIs are loaded as an earlier check installed them"
                        );
                    }
                    return Ok(installed);
                }
                Err(miss) => missed = Some(miss),
            }
        }
        let mut registry =
            host.clone_for_import(&mut runner::account::Contract::new(allocation))?;
        let before = allocation.retained_usage();
        // Each facade is encoded before it moves into the registry, which
        // a copy kept for the write would make copy it whole.
        let known = stored::Known::new(host.linked(), std::iter::empty(), None);
        // One table for the file: a facade names the lists the facades
        // before it wrote.
        let mut lists = stored::cases::Table::default();
        let mut facades = Some(Vec::new());
        let reports = super::install(
            contract,
            &mut registry,
            allocation,
            super::converted::workers(),
            &mut |facade| {
                let encoded = facades.as_mut().and_then(|facades| {
                    let storing = facade.storing()?;
                    let bytes = lists
                        .within(|| known.within(|| written::whole(|| rmp_serde::to_vec(&storing))))
                        .ok()?;
                    facades.push(bytes.into_boxed_slice());
                    Some(())
                });
                if encoded.is_none() {
                    facades = None;
                }
            },
        )?;
        let after = allocation.retained_usage();
        if let Some(facades) = facades {
            let file = File {
                charged: ((after.0 - before.0) as u64, (after.1 - before.1) as u64),
                reports: reports.clone(),
                facades: facades.into_boxed_slice(),
                homes: registry
                    .homes()
                    .map(|(identity, root)| (*identity.as_bytes(), Box::from(&**root)))
                    .collect(),
            };
            file.write(&self.directory, key);
            self.retire();
        }
        // The install's own lines are kept; why the kept one was passed
        // over is this check's to say, after them.
        let reports = match missed {
            Some(miss) => reports.into_iter().chain([miss.report()]).collect(),
            None => reports,
        };
        Ok(Installed { registry, reports })
    }

    /// Remove each kept install but those its owner's checks reached.
    fn retire(&self) {
        let Ok(entries) = std::fs::read_dir(&self.directory) else {
            return;
        };
        let reached = self
            .reached
            .iter()
            .map(|key| key.file_name())
            .collect::<BTreeSet<_>>();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.ends_with(EXTENSION) && !reached.contains(name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Each partial file this process writes, numbered: two checks writing one
/// file at once never write the same partial file.
static PARTIALS: AtomicU64 = AtomicU64::new(0);

impl File {
    /// Write the bytes of the file at `key` to `out` part by part, never
    /// the whole file at once beside the facades it holds.
    fn encode(&self, key: Key, out: &mut impl std::io::Write) -> std::io::Result<()> {
        out.write_all(MAGIC)?;
        out.write_all(&FORMAT.to_le_bytes())?;
        out.write_all(&key.0)?;
        out.write_all(&self.charged.0.to_le_bytes())?;
        out.write_all(&self.charged.1.to_le_bytes())?;
        out.write_all(&(self.reports.len() as u64).to_le_bytes())?;
        for report in &self.reports {
            out.write_all(&(report.len() as u64).to_le_bytes())?;
            out.write_all(report.as_bytes())?;
        }
        out.write_all(&(self.facades.len() as u64).to_le_bytes())?;
        for facade in &self.facades {
            out.write_all(&(facade.len() as u64).to_le_bytes())?;
            out.write_all(facade)?;
        }
        out.write_all(&(self.homes.len() as u64).to_le_bytes())?;
        for (identity, root) in &self.homes {
            out.write_all(identity)?;
            out.write_all(&(root.len() as u64).to_le_bytes())?;
            out.write_all(root.as_bytes())?;
        }
        Ok(())
    }

    /// Write the file at `key` in `directory` whole: to a partial file
    /// renamed over it, so a reader never finds part of it. A failure only
    /// costs the next check a fresh install.
    fn write(&self, directory: &Path, key: Key) {
        let path = directory.join(key.file_name());
        let partial = path.with_extension(format!(
            "{}-{}.partial",
            std::process::id(),
            PARTIALS.fetch_add(1, Ordering::Relaxed)
        ));
        let written = std::fs::create_dir_all(directory)
            .and_then(|()| {
                let mut out = std::io::BufWriter::new(std::fs::File::create(&partial)?);
                self.encode(key, &mut out)?;
                std::io::Write::flush(&mut out)
            })
            .and_then(|()| std::fs::rename(&partial, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
    }
}

/// Why a kept install is not loaded, so the check installs afresh.
#[derive(Debug, thiserror::Error)]
enum Miss {
    /// Another format of file, or the file of another contract, API,
    /// registry or build of rawr.
    #[error("it is of another format or key")]
    Foreign,
    /// The file ends before its parts do, or holds more after them.
    #[error("it is cut short or holds more than its parts")]
    Length,
    /// A facade's bytes are not a facade, or its contents give another
    /// digest than the one stored with them.
    #[error("its facade {index} doesn't read back: {reason}")]
    Facade { index: usize, reason: Box<str> },
    /// The registry refuses a facade, the facades' homes or the charge.
    #[error("the registry refuses it: {reason}")]
    Refused { reason: Box<str> },
}

impl Miss {
    fn refused(error: impl std::fmt::Display) -> Self {
        Self::Refused {
            reason: error.to_string().into_boxed_str(),
        }
    }

    /// The line an install made in the file's place reports.
    fn report(&self) -> Box<str> {
        format!("rawr: the dependency APIs an earlier check installed are installed afresh: {self}")
            .into_boxed_str()
    }
}

/// A kept install being read from its file, a part at a time, past what
/// it charged and reported: its facades come next. A large workspace's
/// file is hundreds of megabytes, so no more than one facade's bytes are
/// held at once.
struct Kept<R> {
    input: Parts<R>,
    charged: (u64, u64),
    reports: Box<[Box<str>]>,
    /// How many facades the file holds.
    facades: usize,
}

impl<R: std::io::Read> Kept<R> {
    /// The install `input` holds, when it opens as a file of this format
    /// at `key`.
    fn open(input: R, key: Key) -> Result<Self, Miss> {
        let mut input = Parts(input);
        let header = (|| Some((input.array()?, input.array()?, input.array()?)))();
        let (magic, format, held): ([u8; 4], [u8; 4], [u8; 32]) = header.ok_or(Miss::Length)?;
        if magic != *MAGIC || format != FORMAT.to_le_bytes() || held != key.0 {
            return Err(Miss::Foreign);
        }
        let head = (|| {
            let charged = (input.number()?, input.number()?);
            let reports = (0..input.count()?)
                .map(|_| input.text())
                .collect::<Option<_>>()?;
            Some((charged, reports, input.count()?))
        })();
        let (charged, reports, facades) = head.ok_or(Miss::Length)?;
        Ok(Self {
            input,
            charged,
            reports,
            facades,
        })
    }

    /// The registry the install made over `host`, and what it reported:
    /// each facade read, built again and installed in the order it was,
    /// its bytes dropped before the next is read, then all linked by their
    /// homes and charged to `allocation` as the install was. A [`Miss`]
    /// says why not: the file is cut short or holds more, a facade doesn't
    /// decode or its contents give another digest, or the registry refuses
    /// it.
    fn installed(
        mut self,
        host: &Shared<host::Registry>,
        allocation: &mut Allocation,
    ) -> Result<Installed, Miss> {
        // A facade names the facades installed before it, and the case
        // lists they wrote, so each decodes knowing those.
        let mut known = stored::Known::new(host.linked(), host.facades(), None);
        let mut lists = stored::cases::Table::default();
        let mut registry = host
            .clone_for_import(&mut runner::account::Contract::new(allocation))
            .map_err(Miss::refused)?;
        let mut families = Vec::new();
        let mut bytes = Vec::new();
        for index in 0..self.facades {
            let unread = |error: &dyn std::fmt::Display| Miss::Facade {
                index,
                reason: error.to_string().into_boxed_str(),
            };
            self.input.part(&mut bytes).ok_or(Miss::Length)?;
            let stored = lists
                .within(|| known.within(|| rmp_serde::from_slice::<host::facade::Stored>(&bytes)))
                .map_err(|error| unread(&error))?;
            let (definition, pending) = stored.into_definition().map_err(|error| unread(&error))?;
            known = known.with_facade(&host::facade::Dependency::new(
                definition.root_path(),
                definition.fingerprint().clone(),
            ));
            registry.install(definition).map_err(Miss::refused)?;
            families.extend(pending);
        }
        drop(bytes);
        let homes = (|| {
            let homes = (0..self.input.count()?)
                .map(|_| {
                    let identity = host::type_def::import::Identity::new(self.input.array()?);
                    let root = rawr_runtime::ImmutableString::from(&*self.input.text()?);
                    Some((identity, root))
                })
                .collect::<Option<Vec<_>>>()?;
            self.input.ended()?;
            Some(homes)
        })();
        registry
            .link_imported(homes.ok_or(Miss::Length)?, families)
            .map_err(Miss::refused)?;
        let charge = |amount: u64| usize::try_from(amount).map_err(Miss::refused);
        allocation
            .retain(charge(self.charged.0)?, charge(self.charged.1)?)
            .map_err(Miss::refused)?;
        Ok(Installed {
            registry,
            reports: self.reports,
        })
    }
}

/// A file's parts, read in order.
struct Parts<R>(R);

impl<R: std::io::Read> Parts<R> {
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.0.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }

    fn number(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }

    fn count(&mut self) -> Option<usize> {
        usize::try_from(self.number()?).ok()
    }

    /// The next part read into `bytes` in place of what it held, its
    /// length first. A length the file doesn't hold reads what is left
    /// and is `None`, so a corrupt length reserves nothing.
    fn part(&mut self, bytes: &mut Vec<u8>) -> Option<()> {
        let length = self.number()?;
        bytes.clear();
        let read = self.0.by_ref().take(length).read_to_end(bytes).ok()?;
        (u64::try_from(read).ok()? == length).then_some(())
    }

    /// The next part, a text.
    fn text(&mut self) -> Option<Box<str>> {
        let mut bytes = Vec::new();
        self.part(&mut bytes)?;
        Some(String::from_utf8(bytes).ok()?.into_boxed_str())
    }

    /// `Some` when nothing is left to read.
    fn ended(&mut self) -> Option<()> {
        let mut next = [0];
        (self.0.read(&mut next).ok()? == 0).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::{File, Installed, Kept, Key, Saved};
    use rawr_import_model::test_fixture;
    use rawr_runtime::{host, Shared};
    use std::path::PathBuf;

    fn contract(
        graph: rawr_import_model::api::Graph,
    ) -> rawr_import_model::Contract<rawr_import_model::Classified> {
        graph
            .classify(
                &rawr_import_model::classify::Policy::standard(),
                &rawr_import_vocabulary::limits::Limits::standard(),
            )
            .expect("the fixture classifies")
    }

    fn allocation(
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    ) -> rawr_import_model::contract::Allocation {
        contract
            .allocation(&rawr_import_vocabulary::limits::Limits::standard())
            .expect("the contract's allocation")
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/tmp/i2735")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory
    }

    /// What an install gives that a check reads: the registry, what it
    /// declares, what installing it charged and what it reported.
    fn read(installed: Installed, allocation: &rawr_import_model::contract::Allocation) -> Read {
        Read {
            registry: format!("{:?}", installed.registry),
            declared: installed.registry.declared(),
            charged: allocation.retained_usage(),
            reports: installed.reports,
        }
    }

    /// What `read` gives.
    #[derive(Debug, PartialEq)]
    struct Read {
        registry: String,
        declared: [u8; 32],
        charged: (usize, usize),
        reports: Box<[Box<str>]>,
    }

    /// The fixtures' facades installed, kept and loaded in a later process
    /// are the registry a fresh install makes, charged as much and
    /// reporting the same.
    #[test]
    fn a_kept_install_loads_as_a_fresh_one() {
        for (index, graph) in [
            test_fixture::graph(),
            test_fixture::support_outcomes(),
            test_fixture::captured_support_outcomes(),
            test_fixture::future_closure_functions(),
        ]
        .into_iter()
        .enumerate()
        {
            let directory = scratch(&format!("loads-{index}"));
            let contract = contract(graph);
            let host = Shared::new(host::Registry::default());
            let fresh = {
                let mut allocation = allocation(&contract);
                let mut registry = host
                    .clone_for_import(&mut super::runner::account::Contract::new(&mut allocation))
                    .expect("the registry copies");
                let reports = super::super::install(
                    &contract,
                    &mut registry,
                    &mut allocation,
                    1,
                    &mut |_| {},
                )
                .expect("the fixture installs");
                assert!(!registry.facades().is_empty(), "the fixture has a facade");
                read(Installed { registry, reports }, &allocation)
            };
            let mut first = allocation(&contract);
            let installed = Saved::new(directory.clone())
                .installed(&host, &contract, &mut first)
                .expect("the fixture installs");
            assert_eq!(read(installed, &first), fresh);
            let key = Key::new(&host, &contract);
            let whole =
                std::fs::read(directory.join(key.file_name())).expect("the install is kept");
            // Loaded straight from the file, never installed again.
            let mut loaded = allocation(&contract);
            let installed = Kept::open(&whole[..], key)
                .expect("the install opens")
                .installed(&host, &mut loaded)
                .expect("the kept install loads");
            assert_eq!(read(installed, &loaded), fresh);
            // And as a later process's check takes it.
            let mut later = allocation(&contract);
            let installed = Saved::new(directory.clone())
                .installed(&host, &contract, &mut later)
                .expect("the kept install loads");
            assert_eq!(read(installed, &later), fresh);
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    /// The file `bytes` hold, when they are a whole file of this format
    /// at `key`.
    fn file(bytes: &[u8], key: Key) -> Option<File> {
        let mut kept = Kept::open(bytes, key).ok()?;
        let facades = (0..kept.facades)
            .map(|_| {
                let mut facade = Vec::new();
                kept.input.part(&mut facade)?;
                Some(facade.into_boxed_slice())
            })
            .collect::<Option<_>>()?;
        let homes = (0..kept.input.count()?)
            .map(|_| Some((kept.input.array()?, kept.input.text()?)))
            .collect::<Option<_>>()?;
        kept.input.ended()?;
        Some(File {
            charged: kept.charged,
            reports: kept.reports,
            facades,
            homes,
        })
    }

    /// A file written part by part reads back, part by part, as the file
    /// it was, and one cut short or holding more is no file.
    #[test]
    fn a_written_file_reads_back_whole() {
        let key = Key([7; 32]);
        let file = File {
            charged: (3, 40),
            reports: Box::from([Box::from("installed")]),
            facades: Box::from([Box::<[u8]>::from(&[1, 2, 3][..]), Box::from(&[][..])]),
            homes: Box::from([([9; 32], Box::from("crate"))]),
        };
        let mut written = Vec::new();
        file.encode(key, &mut written).expect("a file encodes");
        assert_eq!(self::file(&written, key), Some(file));
        assert_eq!(self::file(&written[..written.len() - 1], key), None);
        written.push(0);
        assert_eq!(self::file(&written, key), None);
    }

    /// Another contract, or another registry to install over, is another
    /// key, and a file read at another key than its own is a miss.
    #[test]
    fn a_changed_input_misses() {
        let directory = scratch("misses");
        let kept = contract(test_fixture::captured_support_outcomes());
        let other = contract(test_fixture::graph());
        let host = Shared::new(host::Registry::default());
        let mut over = host::Registry::default();
        super::super::install(&other, &mut over, &mut allocation(&other), 1, &mut |_| {})
            .expect("the fixture installs");
        let key = Key::new(&host, &kept);
        assert_ne!(Key::new(&host, &other), key);
        assert_ne!(Key::new(&over, &kept), key);
        Saved::new(directory.clone())
            .installed(&host, &kept, &mut allocation(&kept))
            .expect("the fixture installs");
        let path = directory.join(key.file_name());
        let whole = std::fs::read(&path).expect("the install is kept");
        assert!(Kept::open(&whole[..], key).is_ok(), "the install opens");
        for other in [Key::new(&host, &other), Key::new(&over, &kept)] {
            assert!(matches!(
                Kept::open(&whole[..], other),
                Err(super::Miss::Foreign)
            ));
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    /// A kept install cut short, or one whose facade's contents changed,
    /// is installed afresh and kept again whole, and the install reports
    /// why the kept one was passed over, after its own lines.
    #[test]
    fn a_corrupt_file_installs_afresh_and_says_why() {
        let directory = scratch("corrupt");
        let contract = contract(test_fixture::captured_support_outcomes());
        let host = Shared::new(host::Registry::default());
        let mut allocation_fresh = allocation(&contract);
        let fresh = Saved::new(directory.clone())
            .installed(&host, &contract, &mut allocation_fresh)
            .expect("the fixture installs");
        let fresh = read(fresh, &allocation_fresh);
        let key = Key::new(&host, &contract);
        let path = directory.join(key.file_name());
        let whole = std::fs::read(&path).expect("the install is kept");
        let file = file(&whole, key).expect("the file decodes");
        // A facade's last byte changed: its content no longer reads back,
        // or reads back as another facade.
        let mut changed = file.facades.to_vec();
        let facade = changed
            .iter_mut()
            .max_by_key(|facade| facade.len())
            .expect("the fixture keeps a facade");
        let last = facade.len() - 1;
        facade[last] ^= 0xff;
        let changed = File {
            charged: file.charged,
            reports: file.reports.clone(),
            facades: changed.into_boxed_slice(),
            homes: file.homes.clone(),
        };
        let mut encoded = Vec::new();
        changed.encode(key, &mut encoded).expect("a file encodes");
        for (bytes, why) in [
            (&whole[..whole.len() / 2], "it is cut short"),
            (&encoded[..], "doesn't read back"),
        ] {
            std::fs::write(&path, bytes).unwrap();
            let mut allocation = allocation(&contract);
            let installed = Saved::new(directory.clone())
                .installed(&host, &contract, &mut allocation)
                .expect("a corrupt file installs afresh");
            let mut installed = read(installed, &allocation);
            let mut reports = std::mem::take(&mut installed.reports).into_vec();
            let said = reports.pop().expect("the install says why");
            assert!(
                said.starts_with("rawr: the dependency APIs an earlier check installed")
                    && said.contains(why),
                "{said}"
            );
            installed.reports = reports.into_boxed_slice();
            assert_eq!(installed, fresh);
            assert_eq!(std::fs::read(&path).unwrap(), whole, "kept again whole");
        }
        let _ = std::fs::remove_dir_all(directory);
    }
}
