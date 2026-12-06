//! The evidence lane's instrumentation: how often and how long each
//! command and in-process stage of one measured attempt ran.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// One allocation-free command or in-process stage observation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EvidenceStage {
    invocations: usize,
    elapsed: Duration,
}

/// Fixed private evidence cells; no collection or public protocol carries them.
#[derive(Default)]
pub struct EvidenceSession {
    build: Cell<EvidenceStage>,
    probe: Cell<EvidenceStage>,
    decode: Cell<EvidenceStage>,
    canonicalization: Cell<EvidenceStage>,
    graph_sealing: Cell<EvidenceStage>,
    classification: Cell<EvidenceStage>,
}

/// The closed in-process stages observed only by canonicalization evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceInlineStage {
    /// Decoding the compiler's sidecars.
    Decode,
    /// Canonicalizing the decoded API.
    Canonicalization,
    /// Sealing the canonical graph.
    GraphSealing,
    /// Classifying the sealed graph.
    Classification,
}

/// One fixed snapshot copied into the private canonical report.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EvidenceStages {
    /// The build commands.
    pub build: EvidenceStage,
    /// The probe commands.
    pub probe: EvidenceStage,
    /// The sidecars' decoding.
    pub decode: EvidenceStage,
    /// The API's canonicalization.
    pub canonicalization: EvidenceStage,
    /// The graph's sealing.
    pub graph_sealing: EvidenceStage,
}

impl EvidenceStage {
    fn observe(mut self, elapsed: Duration) -> Self {
        self.invocations = self.invocations.saturating_add(1);
        self.elapsed = self.elapsed.saturating_add(elapsed);
        self
    }

    /// How many times the stage ran.
    #[must_use]
    pub const fn invocations(self) -> usize {
        self.invocations
    }

    /// How long the stage ran in all.
    #[must_use]
    pub const fn elapsed(self) -> Duration {
        self.elapsed
    }
}

impl EvidenceSession {
    /// A session that has observed nothing.
    #[must_use]
    pub const fn new() -> Self {
        const EMPTY: EvidenceStage = EvidenceStage {
            invocations: 0,
            elapsed: Duration::ZERO,
        };
        Self {
            build: Cell::new(EMPTY),
            probe: Cell::new(EMPTY),
            decode: Cell::new(EMPTY),
            canonicalization: Cell::new(EMPTY),
            graph_sealing: Cell::new(EMPTY),
            classification: Cell::new(EMPTY),
        }
    }

    /// Run `operation` as one run of the in-process `stage`.
    pub fn observe_inline<T>(
        &self,
        stage: EvidenceInlineStage,
        operation: impl FnOnce() -> T,
    ) -> T {
        let started = Instant::now();
        let result = operation();
        let cell = match stage {
            EvidenceInlineStage::Decode => &self.decode,
            EvidenceInlineStage::Canonicalization => &self.canonicalization,
            EvidenceInlineStage::GraphSealing => &self.graph_sealing,
            EvidenceInlineStage::Classification => &self.classification,
        };
        cell.set(cell.get().observe(started.elapsed()));
        result
    }

    /// Observe one build command that took `elapsed`.
    pub fn observe_build(&self, elapsed: Duration) {
        self.build.set(self.build.get().observe(elapsed));
    }

    /// Observe one probe command that took `elapsed`.
    pub fn observe_probe(&self, elapsed: Duration) {
        self.probe.set(self.probe.get().observe(elapsed));
    }

    /// What the session observed of every stage but classification.
    #[must_use]
    pub fn stages(&self) -> EvidenceStages {
        EvidenceStages {
            build: self.build.get(),
            probe: self.probe.get(),
            decode: self.decode.get(),
            canonicalization: self.canonicalization.get(),
            graph_sealing: self.graph_sealing.get(),
        }
    }

    /// What the session observed of classification.
    #[must_use]
    pub const fn classification(&self) -> EvidenceStage {
        self.classification.get()
    }
}
