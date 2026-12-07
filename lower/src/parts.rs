//! A kept lowering's, check's or reading's key by its named inputs
//! (D1167.1): each input is digested on its own, and the key is the digest
//! of them all, so a key that misses says which input differed first.

use sha2::{Digest as _, Sha256};
use std::fmt;

/// One named input of a kept result's key.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(super) enum Input {
    /// The identity of the source at the result's place.
    Identity,
    /// The source's text.
    Text,
    /// The source's bodies the result lowers, each by its key and place.
    Bodies,
    /// A body's own text, with what of it is elided and where it is.
    Body,
    /// The text of a body's part outside its bodies.
    Outline,

    /// The level the compile optimizes at.
    Level,
    /// Which part of its source the result is.
    Part,
    /// The function or method a reading reads.
    Item,
    /// What a reading reads the body for.
    Purpose,
    /// The instance each of the body's calls takes.
    BodyCalls,
    /// The body's calls the verdict runs from source, each with the
    /// declaration it lowers to (D1186.2).
    Sourced,
    /// How many facades the compiling engine holds (`Interface::every`).
    Registrations,
    /// The compiler's options: access, features and std traits.
    Options,
    /// Each registry crate's facade, by its proof.
    RegistryFacades,
    /// What no name reaches of the native surface's outline.
    NativeOutline,
    /// The program's package, entry crate and crates.
    Crates,
    /// The source's own statements outside its items, and the module it
    /// is.
    Scripts,
    /// What every macro lookup reads: the recursion limit and each
    /// module's parent.
    MacroLookup,
    /// The program's `IndexMut` bodies.
    IndexMut,
    /// What calls whose body isn't one of the program's resolved.
    UnownedCalls,
    /// The declarations every source reads: the impls of a type parameter,
    /// and what the program holds of no item.
    UnnamedDeclarations,
    /// The declarations of the program's own sources a source's names
    /// reach.
    ProgramDeclarations,
    /// The declarations of the crate-source modules a source's names
    /// reach.
    CrateSourceDeclarations,
    /// The facade entries and mirrors a source's names reach.
    NativeDeclarations,
    /// What the program resolved of the source's own names.
    Resolved,
    /// What the source's calls resolved to.
    Calls,
    /// The crate types the program marks, which a demand read's trait
    /// cells bind against.
    Marks,
    /// The template's selections, which a demand read reads.
    Selections,
    /// The declarations and impls of the program's types among a demand
    /// read's fixed types.
    FixedTypeDeclarations,
    /// The declarations and impls of the program's types a crate-source
    /// module's templates are instanced at, or a reading's instance's
    /// types name.
    InstanceTypeDeclarations,
    /// The declarations of the std traits a source's names reach.
    StdTraitDeclarations,
}

impl fmt::Display for Input {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Identity => "the source at its place",
            Self::Text => "its source's text",
            Self::Bodies => "its bodies",
            Self::Body => "its own text",
            Self::Outline => "its part's text outside its bodies",
            Self::Level => "the optimization level",
            Self::Part => "which part it is",
            Self::Item => "its item",
            Self::Purpose => "what it is read for",
            Self::BodyCalls => "the instances its calls take",
            Self::Sourced => "the calls it runs from source",
            Self::Registrations => "the facades the engine holds",
            Self::Options => "the compiler's options",
            Self::RegistryFacades => "the registry crates' facades",
            Self::NativeOutline => "the native outline no name reaches",
            Self::Crates => "the program's package and crates",
            Self::Scripts => "its statements outside items or its module",
            Self::MacroLookup => "what macro lookups read",
            Self::IndexMut => "the IndexMut bodies",
            Self::UnownedCalls => "the calls of no program body",
            Self::UnnamedDeclarations => "the declarations no name reaches",
            Self::ProgramDeclarations => "the program's declarations it reaches",
            Self::CrateSourceDeclarations => "the crate-source declarations it reaches",
            Self::NativeDeclarations => "the facade entries and mirrors it reaches",
            Self::Resolved => "what its own names resolved to",
            Self::Calls => "what its calls resolved to",
            Self::Marks => "the marked crate types",
            Self::Selections => "the template's selections",
            Self::FixedTypeDeclarations => "its fixed types' declarations",
            Self::InstanceTypeDeclarations => "its instances' types' declarations",
            Self::StdTraitDeclarations => "the std trait declarations it reaches",
        })
    }
}

/// A key's inputs, each with its digest, in the order the key writes them.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub(super) struct Parts(Vec<(Input, [u8; 32])>);

impl Parts {
    /// No input yet.
    pub(super) const fn new() -> Self {
        Self(Vec::new())
    }

    /// These with `input`, digested to `digest`.
    pub(super) fn with(mut self, input: Input, digest: [u8; 32]) -> Self {
        self.0.push((input, digest));
        self
    }

    /// These with `input`, whose digest is what `write` writes.
    pub(super) fn written(self, input: Input, write: impl FnOnce(&mut Sha256)) -> Self {
        let mut digest = Sha256::new();
        write(&mut digest);
        self.with(input, digest.finalize().into())
    }

    /// These with each of `other`'s inputs after them.
    pub(super) fn and(mut self, other: &Self) -> Self {
        self.0.extend_from_slice(&other.0);
        self
    }

    /// Only these of `input`.
    pub(super) fn only(&self, input: Input) -> Self {
        Self(
            self.0
                .iter()
                .filter(|(at, _)| *at == input)
                .copied()
                .collect(),
        )
    }

    /// These but those of `input`.
    pub(super) fn without(&self, input: Input) -> Self {
        Self(
            self.0
                .iter()
                .filter(|(at, _)| *at != input)
                .copied()
                .collect(),
        )
    }

    /// The key these make, tagged `tag`.
    pub(super) fn key(&self, tag: &[u8]) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(tag);
        self.write(&mut digest);
        digest.finalize().into()
    }

    /// Write each input's digest into `digest`.
    pub(super) fn write(&self, digest: &mut Sha256) {
        for (input, part) in &self.0 {
            digest.update([*input as u8]);
            digest.update(part);
        }
    }

    /// The first of `now`'s inputs that these don't hold as `now` does;
    /// `None` when they hold each.
    pub(super) fn first_difference(&self, now: &Self) -> Option<Input> {
        now.0
            .iter()
            .enumerate()
            .find(|(at, part)| self.0.get(*at) != Some(part))
            .map(|(_, (input, _))| *input)
            .or_else(|| self.0.get(now.0.len()).map(|(input, _)| *input))
    }

    /// How many of `now`'s inputs, from the first, these hold as `now`
    /// does.
    pub(super) fn shared(&self, now: &Self) -> usize {
        self.0
            .iter()
            .zip(&now.0)
            .take_while(|(kept, now)| kept == now)
            .count()
    }
}
