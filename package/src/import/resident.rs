//! Native-covered compiler output, which still needs live-owner admission.
//!
//! These types do not grant reuse authority. The generated runner must bind the
//! output to its admitted artifact, original request, epoch and publication
//! gate. Native runtime binding remains mandatory before installation.

use crate::reload;
use rawr_runtime::{Engine, Shared};

use super::runner::account;
use crate::compile::captured;

/// Shared bounded wire codec for generated owners; metadata is not admission.
#[doc(hidden)]
pub use rawr_import_model::protocol::resident as wire;

#[cfg(test)]
mod tests;

/// What a runner's compiler keeps from one compile of its program to the
/// next (#1604, #1646): each source's parse, and each lowering and reading
/// by what it read. The thread that compiles the program again on each save
/// owns it and lends it to each compile; the engine holds none of it, and
/// code a debugger evaluates compiles without it.
pub struct Cache {
    parses: crate::Cells,
    lowerings: rawr_lower::Lowerings,
    /// What its compiles resolved of each unit (#1876).
    resolutions: crate::resolution::Resolutions,
    /// What Cargo answered its compiles' loads, for as long as the runner
    /// holds the cache.
    answers: rawr_resolve::project::cargo::Answers,
    /// What the runner's successful compiles ran from source, which each
    /// later compile runs from source too (D1165.1): in memory alone, so a
    /// new runner starts from its program's own reach (D1165.2).
    carried: crate::crate_source::Carried,
    /// What the last compile's load ran from source, carried once that
    /// compile succeeds.
    loaded: Option<crate::crate_source::Carried>,
    /// Each piece the runner's successful compiles joined, in order, which
    /// each later compile joins before its reveal (D1165.1, D1165.4,
    /// D1186 (d)).
    #[cfg(not(target_arch = "wasm32"))]
    pieces: Vec<crate::crate_source::interpreted::Joined>,
    /// Those the last compile joined, carried once that compile succeeds.
    #[cfg(not(target_arch = "wasm32"))]
    joined: Vec<crate::crate_source::interpreted::Joined>,
    /// The running build a compile's rounds are for, whose carrier their
    /// loads read the first uses of crate types against (D1187.5), lent
    /// for those rounds alone.
    native: Option<account::Native>,
    /// The last load of the program's own sources, which the next save's
    /// load patches where it changes only their texts (D1152.1).
    graph: Option<crate::graph::kept::Kept>,
    /// What the start's compile found on its thread, which the next
    /// compile's thread takes rather than finding it again (#2698).
    held: Option<Held>,
}

/// What a compile found on its thread and keeps there for the thread's
/// next compiles: what its loads made of the crates' modules, and, for a
/// Cargo package, each crate graph Cargo described and the module texts
/// read from it, and the prepared sets read and bound. A runner's start
/// compiles on the owner thread and each save on another, which takes
/// this from the start rather than finding it all again (#2698).
struct Held {
    made: crate::graph::made::Held,
    #[cfg(not(target_arch = "wasm32"))]
    graphs: crate::crate_source::located::Graphs,
    #[cfg(not(target_arch = "wasm32"))]
    prepared: crate::crate_source::prepared::Sets,
}

impl Held {
    /// Take what this thread's compiles found off it.
    fn take() -> Self {
        Self {
            made: crate::graph::made::take(),
            #[cfg(not(target_arch = "wasm32"))]
            graphs: crate::crate_source::located::take(),
            #[cfg(not(target_arch = "wasm32"))]
            prepared: crate::crate_source::prepared::take(),
        }
    }

    /// Give it to this thread's compiles.
    fn give(self) {
        self.made.give();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.graphs.give();
            self.prepared.give();
        }
    }
}

/// A runner's compiler: the engine its generated bindings were installed
/// in, shared with every program it compiles, and the native metadata
/// they were installed from, which every compile lowers against.
///
/// Its existence is the pairing: the engine and the native come in
/// together and never apart. It doesn't prove artifact admission or a
/// live owner.
#[derive(Clone, Debug)]
pub struct Owner {
    engine: Shared<Engine>,
    native: account::Native,
}

/// The same compiled candidate and its child-derived native evidence.
pub struct Compiled {
    candidate: reload::Candidate,
    carrier: [u8; 32],
    coverage: [u8; 32],
}

/// Closed result of one actual compilation against the retained native surface.
// Boxing `Compiled` would change this public, exhaustively matched contract.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    /// Every captured native requirement matched the compiler's own carrier.
    Compiled(Compiled),
    /// A proven native lookup missed, or exact compiled requirements were not covered.
    /// The caller may prepare once; this does not assert the source will compile.
    /// A save's compile never answers it (D1157.3): the generated runner's
    /// profile and its protocol fixtures still name it.
    NeedsPreparation,
}

/// Failures are not generic instructions to invoke Cargo again.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The actual source failed parsing, resolution, typing or semantic checks.
    #[error(transparent)]
    Source(#[from] crate::Error),
    /// The shared child metadata account refused this attempt.
    #[error(transparent)]
    Resource(#[from] rawr_import_model::surface::Error),
}

impl Owner {
    /// The compiler of `engine`, whose generated bindings were installed
    /// from `native`, the runner's decoded native metadata.
    #[must_use]
    pub fn new(engine: Engine, native: account::Native) -> Self {
        Self {
            engine: Shared::new(engine),
            native,
        }
    }

    /// Its engine, which every program it compiles runs on.
    #[must_use]
    pub const fn engine(&self) -> &Shared<Engine> {
        &self.engine
    }

    /// Its engine to configure, while no program shares it.
    pub fn engine_mut(&mut self) -> Option<&mut Engine> {
        Shared::get_mut(&mut self.engine)
    }

    /// Its native metadata.
    #[must_use]
    pub const fn native(&self) -> &account::Native {
        &self.native
    }

    /// The compiler its compiles go through: its engine, lending its
    /// native metadata.
    #[must_use]
    pub fn compiler(&self) -> crate::Compiler<'_> {
        crate::Compiler::new(&self.engine).lending(Some(&self.native))
    }

    /// Compile a save's immutable snapshot once against its carrier. A use
    /// the carrier lacks runs from source in the save's rounds where it
    /// has a source form; one left is the save's refusal at its operation,
    /// never a preparation (D1152.4, D1157.3). Any program, a plain one
    /// included. The compile reads what `cache` kept of earlier compiles
    /// and keeps its own work there.
    ///
    /// # Errors
    ///
    /// Returns the program's error, a use its carrier lacks among them,
    /// or the native account's refusal.
    #[doc(hidden)]
    pub fn compile_resident(
        &self,
        snapshot: &crate::snapshot::Snapshot,
        cache: &mut Cache,
    ) -> Result<Outcome, Error> {
        match self.covered(snapshot, Some(cache))? {
            Ok(compiled) => Ok(Outcome::Compiled(compiled)),
            // A save never prepares (D1152.4, D1157.3). Its rounds ran each
            // miss with a source form from source already, so what is left
            // is refused at its operation and the previous generation keeps
            // running: a miss at a type the running build holds natively,
            // and a new crate item with no source form alike.
            Err(unbound) => {
                // Under `RAWR_VERBOSE=1`, which use the running build lacks,
                // at its types.
                if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                    let held = if unbound.is_resident() {
                        " of a type the running build holds"
                    } else {
                        ""
                    };
                    eprintln!(
                        "rawr runner: not covered{held}: {}",
                        unbound.describe(self.engine.host_registry())
                    );
                }
                Err(Error::Source(unbound.refused()))
            }
        }
    }

    /// Compile the snapshot against its carrier alone, as a universe
    /// runner compiles a snippet: it prepares nothing, so a native use the
    /// carrier doesn't cover is the program's own error, reported where
    /// the program makes it.
    ///
    /// # Errors
    ///
    /// Returns the program's error, a use its carrier lacks among them,
    /// or the native account's refusal.
    #[doc(hidden)]
    pub fn compile_covered(&self, snapshot: &crate::snapshot::Snapshot) -> Result<Compiled, Error> {
        self.covered(snapshot, None)?
            .map_err(|unbound| Error::Source(unbound.error()))
    }

    /// The compiled program, or the first native miss: a lookup with
    /// native provenance, or a use the carrier doesn't cover. A compile
    /// lent `cache` reads and keeps there. A crate use the carrier doesn't
    /// hold whose item runs from source joins this compile as a piece
    /// (D1186 (e), D1187.3): no round grows it and compiles again.
    pub fn covered(
        &self,
        snapshot: &crate::snapshot::Snapshot,
        mut cache: Option<&mut Cache>,
    ) -> Result<Result<Compiled, captured::Unbound>, Error> {
        let native = &self.native;
        let mut attempt = account::support::Pending::transform(native.attempt()?);
        // Lent to the compile's load alone, so the cache holds no share of
        // the account past it.
        if let Some(cache) = cache.as_deref_mut() {
            cache.native = Some(native.clone());
        }
        let output = captured::Output::transform_plain(
            self.compiler(),
            snapshot,
            &mut attempt,
            cache.as_deref_mut(),
        );
        if let Some(cache) = cache.as_deref_mut() {
            cache.native = None;
        }
        let output = match output {
            Ok(output) => output,
            Err(captured::Error::NativeMiss(error)) => {
                return Ok(Err(captured::Unbound::missed(error)));
            }
            Err(captured::Error::ResidentMiss { error, what }) => {
                return Ok(Err(captured::Unbound::resident(error, what)));
            }
            Err(captured::Error::Source(error)) => return Err(Error::Source(error)),
            Err(captured::Error::Resource(error)) => return Err(Error::Resource(error)),
        };
        let covered = match output.cover(native.carrier()) {
            captured::Coverage::Uncovered(unbound) => return Ok(Err(*unbound)),
            captured::Coverage::Matched(covered) => *covered,
        };
        if let Some(cache) = cache {
            cache.carry();
        }
        let (output, carrier, coverage) = covered.into_parts();
        // Complete the one contribution retained by this exact executable and
        // every copy of its closure-captured compiler support before publication.
        let candidate = output.candidate.retain_imported(attempt.finish());
        Ok(Ok(Compiled {
            candidate,
            carrier,
            coverage,
        }))
    }
}

impl Default for Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl Cache {
    /// A cache in memory alone.
    #[must_use]
    pub fn new() -> Self {
        Self {
            parses: crate::Cells::in_memory(),
            lowerings: rawr_lower::Lowerings::new(),
            resolutions: crate::resolution::Resolutions::new(),
            answers: rawr_resolve::project::cargo::Answers::new(),
            carried: crate::crate_source::Carried::default(),
            loaded: None,
            #[cfg(not(target_arch = "wasm32"))]
            pieces: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            joined: Vec::new(),
            native: None,
            graph: None,
            held: None,
        }
    }

    /// A cache that also keeps its compiles in `directory`, the project's
    /// `target/rawr`, for the next runner: each source's lowering and
    /// reveal's readings of its bodies. Its first compile reuses what an
    /// earlier runner kept there under the same keys, and reads each
    /// source `rawr` parsed from the parse `rawr` kept there (#1638).
    #[must_use]
    pub fn in_directory(directory: &std::path::Path) -> Self {
        let mut lowerings = rawr_lower::Lowerings::new();
        let mut disk = rawr_lower::Disk::new(directory.join("lowered"), crate::import::BUILD);
        disk.collect_later();
        lowerings.store(disk);
        Self {
            parses: crate::Cells::new(directory.join("parse")).remember(),
            lowerings,
            resolutions: crate::resolution::Resolutions::new(),
            answers: rawr_resolve::project::cargo::Answers::new(),
            carried: crate::crate_source::Carried::default(),
            loaded: None,
            #[cfg(not(target_arch = "wasm32"))]
            pieces: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            joined: Vec::new(),
            native: None,
            graph: None,
            held: None,
        }
    }

    /// How many sources its compiles parsed so far, rather than reading
    /// them from an earlier compile's parse.
    #[must_use]
    pub fn parsed(&self) -> usize {
        self.parses.counts().parsed
    }

    /// How many sources its compiles lowered so far, rather than reusing
    /// an earlier compile's lowering (#1646).
    #[must_use]
    pub fn lowered(&self) -> usize {
        self.lowerings.lowered()
    }

    /// How many bodies its compiles lowered so far, rather than reusing
    /// an earlier compile's lowering of the body (D1152.2).
    #[must_use]
    pub fn bodies_lowered(&self) -> usize {
        self.lowerings.bodies_lowered()
    }

    /// How many times its compiles walked the program's declarations for
    /// what each source reads of the program, rather than reusing an
    /// earlier compile's walks (D1152.2).
    #[must_use]
    pub fn walks_made(&self) -> usize {
        self.lowerings.walks_made()
    }

    /// How many crate trait instances the compiles on this thread bound
    /// rather than reading the cells an earlier compile made (D1152.1).
    #[must_use]
    pub fn instances_bound(&self) -> usize {
        rawr_lower::instances_bound()
    }

    /// How many sources' bodies its compiles read again to reveal what
    /// their calls instantiate, rather than reusing an earlier compile's
    /// reading (#1646).
    #[must_use]
    pub fn revealed(&self) -> usize {
        self.lowerings.revealed()
    }

    /// The package graph of `snapshot`: the last load's program sources,
    /// each whose text the save changed read again, when the save changed
    /// only their texts (D1152.1), else each source whose text an earlier
    /// compile parsed read from that parse, so only the sources whose text
    /// changed are parsed (#1604). It runs from source what the program's
    /// records reach joined with what the runner carries (D1165.1).
    pub(crate) fn load_snapshot(
        &mut self,
        engine: &Engine,
        snapshot: &crate::snapshot::Snapshot,
    ) -> Result<crate::Graph, crate::Error> {
        if let Some(held) = self.held.take() {
            held.give();
        }
        let (graph, kept) = crate::graph::kept::Kept::load(
            self.graph.as_ref(),
            snapshot,
            crate::graph::kept::Lent {
                engine,
                cells: &self.parses,
                answers: &mut self.answers,
                carried: &self.carried,
                carrier: self.native.as_ref().map(account::Native::carrier),
            },
        )?;
        self.graph = Some(kept);
        self.loaded = Some(graph.crate_source_used());
        Ok(graph)
    }

    /// [`Cache::load_snapshot`] for a compile `native` lends, the running
    /// build: a runner's start loads against its carrier as each save's
    /// rounds do (D1187.5), so a crate type the build holds nowhere, as
    /// iced_widget's `combo_box::State` a save first used, runs from source
    /// from its first use in a start that follows the save too, where the
    /// build has no row to read its private fields natively with. The
    /// cache holds no share of the account past the load.
    pub(crate) fn load_snapshot_lent(
        &mut self,
        engine: &Engine,
        snapshot: &crate::snapshot::Snapshot,
        native: Option<&account::Native>,
    ) -> Result<crate::Graph, crate::Error> {
        let lent = self.native.is_none() && native.is_some();
        if lent {
            self.native = native.cloned();
        }
        let graph = self.load_snapshot(engine, snapshot);
        if lent {
            self.native = None;
        }
        graph
    }

    /// Each piece the runner's successful compiles joined, in order: a
    /// later compile joins each before its reveal, where it ran and in
    /// the form it ran in, as a live value of a type it declares needs
    /// (D1165.1, D1165.4).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub(crate) fn pieces(&self) -> &[crate::crate_source::interpreted::Joined] {
        &self.pieces
    }

    /// Keep `pieces`, those the last compile joined, to carry once the
    /// compile succeeds (D1165.1).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn joined(&mut self, pieces: Vec<crate::crate_source::interpreted::Joined>) {
        self.joined = pieces;
    }

    /// The pieces the last compile joined in its reveal (#2698).
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn joined_pieces(&self) -> &[crate::crate_source::interpreted::Joined] {
        &self.joined
    }

    /// Carry what the last compile's load ran from source to the
    /// runner's next compiles, now that the compile succeeded (D1165.1).
    pub(crate) fn carry(&mut self) {
        self.lowerings.carry();
        #[cfg(not(target_arch = "wasm32"))]
        crate::crate_source::interpreted::Joined::carry(&mut self.pieces, &self.joined);
        if let Some(loaded) = self.loaded.take() {
            let carried = std::mem::take(&mut self.carried);
            self.carried = carried.union(&loaded);
        }
    }

    /// Hold what the compile that just ended on this thread found there,
    /// for the next compile, which may run on another thread, as a
    /// runner's start compiles on the owner thread and each save on the
    /// save thread (#2698).
    pub(crate) fn hold(&mut self) {
        self.held = Some(Held::take());
    }

    /// The parses its compiles read and made, shared: what the generation
    /// its last compile made holds for a debugger.
    pub(crate) fn parses(&self) -> Option<crate::Parses> {
        self.parses.parses()
    }

    /// Its lowerings, which a compile reuses and keeps its own in.
    pub(crate) fn lowerings(&mut self) -> &mut rawr_lower::Lowerings {
        &mut self.lowerings
    }

    /// Its resolutions of each unit, which a compile reuses while what a
    /// unit's read is as it was, and keeps its own in (#1876).
    pub(crate) fn resolutions(&mut self) -> &mut crate::resolution::Resolutions {
        &mut self.resolutions
    }
}

impl Compiled {
    /// The same compiled program's top level, for a runner that evaluates
    /// it when it installs the candidate. Nothing is compiled again.
    #[must_use]
    pub fn with_top_level(mut self) -> (Self, rawr_runtime::AST) {
        let (candidate, ast) = self.candidate.with_top_level();
        self.candidate = candidate;
        (self, ast)
    }

    /// Consume the one-shot candidate and the evidence derived from that exact
    /// compilation. No second compile is needed for the eventual installation.
    pub fn into_parts(self) -> (reload::Candidate, [u8; 32], [u8; 32]) {
        (self.candidate, self.carrier, self.coverage)
    }
}

// The generated runner moves its kept state onto the thread that serves
// each entry (`Live` in importer/generate), so everything a save keeps
// across compiles must be Send. A kept table holding an `Rc` fails here,
// not in a runner build.
const _: fn() = || {
    fn sendable<T: Send>() {}
    sendable::<Cache>();
    sendable::<Owner>();
};
