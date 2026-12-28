//! # rawr-resolve
//!
//! Promotion of parsed Rawr units into opaque resolved programs: name
//! resolution and checking of one program, the program model's reads of a
//! resolved program, and the compile error. Packages, imports and the
//! lowering live in the crates above it.

//
// Clippy lints.
//
// The crate line made crate-private, undocumented items public. Their docs
// are open work, and the lint stays off while it is open.
#![allow(missing_docs)]
#![warn(clippy::cargo)]
#![warn(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::used_underscore_binding)]
#![allow(clippy::inline_always)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::box_collection)]
#![allow(clippy::upper_case_acronyms)]
#![allow(clippy::match_same_arms)]
#![allow(clippy::unnecessary_box_returns)]
// Rawr's public structured error enums intentionally remain unboxed in this
// release; boxing them would change the established API and error ABI.
#![allow(clippy::result_large_err)]
// The workspace's upstream macro stacks currently require both syn 2 and syn 3.
#![allow(clippy::multiple_crate_versions)]
// The lints below are turned off to reduce signal/noise ratio
#![allow(clippy::cognitive_complexity)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::wildcard_imports)]
#![allow(clippy::enum_glob_use)]
#![allow(clippy::no_effect_underscore_binding)]
#![allow(clippy::semicolon_if_nothing_returned)]

#[cfg(feature = "rust-import")]
pub mod append;
pub mod assembly;
mod attribute;
pub mod block;
pub mod borrowck;
pub mod compile;
mod default_check;
pub mod derive;
mod error;
pub mod extern_prelude;
pub mod forced_trim;
mod forward;
#[cfg(feature = "rust-import")]
pub mod imported_use;
pub mod imports;
mod infinite;
#[cfg(feature = "rust-import")]
pub mod instantiation;
pub mod intrinsic;
pub mod item;
pub mod layer;
/// Resolved inherent method metadata.
pub mod method;
pub mod miss;
pub mod model;
#[cfg(feature = "rust-import")]
pub mod native;
pub mod outlives;
pub mod partial;
/// Canonical Rawr source and project discovery.
pub mod project;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub mod record;
pub mod report;
pub mod signature_path;
pub mod similar;
/// Code compiled into a program at one place and run on its own.
pub mod splice;
pub mod stamp;
mod std_hash;
pub mod std_path;
pub mod std_trait;
pub mod steps;
pub mod tail;
pub mod type_ref;

pub use error::{
    available_fields, derivable, no_field, unscoped_method, ArgumentCount, ArgumentSignature,
    ArrayLength, AssignTwice, CannotCompare, Described, NonExhaustive, NotFound, PatternFields,
    Qualified, Refutable, RepeatedRest, SelfOutside, SlicePattern, TypeNeeded, UnboundAlternative,
    Uninitialized, Unsatisfied, ASYNC_MAIN, IF_WITHOUT_ELSE, INHABITED_REFERENCES,
    INVALID_ASSIGNEE, RETURN_WITHOUT_VALUE,
};
pub use error::{
    Annotation, ArgumentMismatch, Arguments, Arms, Assignment, Beyond, BinaryOperation,
    BindingSite, Bound, Boxing, Callee, Category, Chain, Cloning, Detail, Error, Expansion,
    FieldHint, FieldOwner, Fields, Import, Imported, Instead, LetMismatch, Lint, MacroScope,
    Missing, MissingImpl, MoveCause, MovedPlace, MutBinding, Opaqueness, OwningParameter,
    PatternOrigin, PatternTypes, Placeholder, Private, Receiver, Referent, Required, Requirement,
    Shown, Similar, Site, Uncovered, Unexpected, UnmetBound, UnmetBounds, Unresolved, Unsupported,
};
pub use imports::{Candidate, Direct, Imports};
use rawr_runtime::eval::{BUNDLED, BUNDLE_TAG};
use rawr_runtime::macros;
use rawr_runtime::resolved;
use rawr_runtime::{host, parse, program, type_def, ImmutableString, Span};
use std::collections::BTreeMap;

pub struct LocatedError {
    primary: program::source::Id,
    secondary: Option<program::source::Id>,
    error: Error,
}

impl LocatedError {
    pub const fn primary(primary: program::source::Id, error: Error) -> Self {
        Self {
            primary,
            secondary: None,
            error,
        }
    }

    pub const fn related(
        primary: program::source::Id,
        secondary: program::source::Id,
        error: Error,
    ) -> Self {
        Self {
            primary,
            secondary: Some(secondary),
            error,
        }
    }

    fn into_error(self) -> Error {
        self.error
    }

    /// The source the failure is in.
    pub const fn source(&self) -> program::source::Id {
        self.primary
    }

    /// The failure.
    pub const fn error(&self) -> &Error {
        &self.error
    }

    pub fn into_parts(self) -> (program::source::Id, Option<program::source::Id>, Error) {
        (self.primary, self.secondary, self.error)
    }
}

/// How a whole-program pass goes on past an item's failure: `keep` takes
/// each failure the pass goes on past (`Ok`), as a check goes on past a
/// prepared binding's (D1120.4), else gives it back to fail with. A phase
/// that went past one checks its every other item before the pass stops,
/// so one check finds each failing binding of a phase, not one a round.
pub struct Past<'p> {
    keep: &'p mut dyn FnMut(LocatedError) -> Result<(), LocatedError>,
    went: bool,
}

impl<'p> Past<'p> {
    pub fn new(keep: &'p mut dyn FnMut(LocatedError) -> Result<(), LocatedError>) -> Self {
        Self { keep, went: false }
    }

    /// `checked`, one item's check, unless it failed with a failure the
    /// pass goes on past.
    fn item(&mut self, checked: Result<(), LocatedError>) -> Result<(), LocatedError> {
        match checked {
            Ok(()) => Ok(()),
            Err(failure) => {
                (self.keep)(failure)?;
                self.went = true;
                Ok(())
            }
        }
    }
}

/// The traits one source writes by one name, each by the name it is
/// known by, with the block that declares it: `None` for the module's own
/// or imported trait, which a block's of the name shadows in that block.
pub type Known = Box<[(Option<Span>, ImmutableString)]>;

/// A complete, successfully resolved Rawr compilation unit.
///
/// Fields and construction remain private so an unresolved or partially
/// resolved unit cannot masquerade as an executable candidate.
///
/// ```compile_fail
/// let _ = rawr_resolve::Program {};
/// ```
pub struct Program {
    package: ImmutableString,
    source: program::Source,
    items: Box<[item::Shell]>,
    types: Box<[type_def::Definition]>,
    methods: Box<[method::Definition]>,
    /// The functions of trait impls for builtin types (`impl Shape for
    /// i64`): lowered with the methods, but not program members.
    builtin_methods: Box<[method::Definition]>,
    /// The default bodies no impl receives, each the method of a check-only
    /// `impl<Self: Trait> Trait for Self`: checked as rustc checks them at
    /// the trait, never run, and no member of any type (#191).
    checked_defaults: Box<[method::Definition]>,
    /// The std traits the crate names, by name, from std's declarations
    /// (D711 step 2).
    std_traits: BTreeMap<ImmutableString, item::Trait>,
    qualified_functions: BTreeMap<(program::source::Id, Span), rawr_runtime::item::Key>,
    qualified_owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    /// The type alias a body's path names through a module, by the path's
    /// span.
    qualified_aliases: BTreeMap<(program::source::Id, Span), resolved::Alias>,
    qualified_pattern_owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    /// Qualified expression paths into a `.rs` module, by path span,
    /// spelled through the app's crate name.
    qualified_rust: BTreeMap<(program::source::Id, Span), Box<[ImmutableString]>>,
    /// The crate trait a body's path names through a module, by the span
    /// of the trait's path (`home::Shape` of `home::Shape::size(&x)` or
    /// `<T as home::Shape>::size(..)`), as the name the trait is known by.
    qualified_traits: BTreeMap<(program::source::Id, Span), ImmutableString>,
    /// The name each source writes a crate trait by, when another module's
    /// trait has that name too, with the path the trait is known by
    /// (`panel::IntoView`), and each name a block's trait has there.
    trait_names: BTreeMap<(program::source::Id, ImmutableString), Known>,
    /// The app crate's name, when a marked root's `async fn main` names a
    /// runtime's entry, which the shadow crate holds (D513.4).
    entry_crate: Option<ImmutableString>,
    /// The marked types of a native root that the runner holds as their
    /// mirrors in rawr's copy of the crate where a crate's generic takes
    /// one, each by its package and path, with its Rust path from the
    /// crate's name (#1249).
    #[cfg(feature = "rust-import")]
    mirrors: BTreeMap<Box<[ImmutableString]>, Box<[ImmutableString]>>,
    /// Whether the crate root is native Rust whose marked modules rawr
    /// interprets (D501), whose copy declares a stand-in for each marked
    /// type native code holds as a trait object (#1264).
    #[cfg(feature = "rust-import")]
    native_root: bool,
    /// The roots of the facades of the program's own crate and its
    /// binary's: the crate rawr builds from the program's marked sources,
    /// whose facade a save that changes what native code sees changes.
    #[cfg(feature = "rust-import")]
    own: Box<[ImmutableString]>,
    /// The crates a package's manifest names, which its paths may start
    /// with as rustc's extern prelude has them: none for a lone file.
    /// `None` for a source compiled alone, whose host decides what it
    /// reaches.
    crates: Option<extern_prelude::Prelude>,
    /// The features Cargo enables for the package: its bodies'
    /// `cfg(feature = "..")`s hold. None for a source compiled alone.
    features: rawr_runtime::features::Enabled,
    /// The edition each source's package is written in, by the source's
    /// index. Empty for a source compiled alone, which is rawr's own.
    editions: Box<[rawr_runtime::edition::Edition]>,
    /// The entry package's workspace, as Cargo described it when the
    /// graph loaded. None for a source compiled alone.
    workspace: Option<std::sync::Arc<crate::project::cargo::Workspace>>,
    /// The type aliases each source names, declared or imported, which a
    /// body reads as the item headers do.
    aliases: BTreeMap<(program::source::Id, ImmutableString), resolved::Alias>,
    scripts: Box<[Script]>,
    #[cfg(feature = "rust-import")]
    native: Option<std::sync::Arc<native::Capture>>,
    /// The instances native code calls templates at, as the generated
    /// crate's last check recorded them (D869): each is compiled with the
    /// key its trampoline calls it by.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    natives: Vec<record::Native>,
    /// Each source's original imports with their lexical scopes (D652),
    /// before hoisting: the scope a proof-backed imported call reads, and
    /// where a block's `use` is in scope.
    lexical: BTreeMap<program::source::Id, Box<[rawr_runtime::item::Use]>>,
    /// Where rustc puts a `use` it suggests in each source's module.
    placements: BTreeMap<program::source::Id, rawr_runtime::Position>,
    /// The program's own `macro_rules!` macros and their scopes.
    macros: macros::Table,
    /// Each source's resolution stamp, which moves when what the program
    /// holds of its unit may have changed (`stamp`). A source with none is
    /// one no kept resolution stamped.
    resolutions: BTreeMap<program::source::Id, stamp::Stamp>,
    /// Its items by their keys, which an append keys its batch against
    /// (`append::Keyed`).
    #[cfg(feature = "rust-import")]
    keyed: append::Keyed,
    /// A dependency's `macro_rules!` macros a piece's bodies call that no
    /// facade holds, by the program's path to each, read from the crate's
    /// source as rustc finds them: `#[macro_export]` puts one at its
    /// crate's root, as `log::trace!` of iced_widget's `scrollable`.
    #[cfg(feature = "rust-import")]
    source_macros: BTreeMap<ImmutableString, rawr_runtime::host::item::Definition>,
    /// The traits pieces declared (`Program::append_piece`), by name: no
    /// lookup made before its piece joined names one, so a later piece
    /// may bring an impl of it for any type (D1197.2).
    #[cfg(feature = "rust-import")]
    piece_traits: std::collections::BTreeSet<ImmutableString>,
    /// The sources pieces joined this compile (`Program::append_piece`),
    /// whose lookups a later piece's std impls change only where a body
    /// of one names the trait (`appended_methods`, D1187.4).
    #[cfg(feature = "rust-import")]
    piece_sources: std::collections::BTreeSet<program::source::Id>,
}

#[derive(Clone)]
pub struct Script {
    source: program::source::Id,
    /// The module the source is, whose descendants see its private items.
    namespace: Namespace,
    /// The statements outside the items, the body of `fn main` to the
    /// checker.
    text: ImmutableString,
}

impl Script {
    /// The statements outside the items of `source`, the module
    /// `namespace`.
    pub fn new(source: program::source::Id, namespace: Namespace, text: String) -> Self {
        Self {
            source,
            namespace,
            text: text.into(),
        }
    }

    /// The source the statements are in.
    pub const fn source(&self) -> program::source::Id {
        self.source
    }

    /// The module the source is.
    pub const fn namespace(&self) -> &Namespace {
        &self.namespace
    }

    /// The statements outside the source's items.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// [`Self::text`] as the program holds it, which a clone of the
    /// program shares.
    pub const fn shared_text(&self) -> &ImmutableString {
        &self.text
    }
}

pub struct LoweringFailure {
    evidence: LoweringEvidence,
    error: compile::Error,
    /// What else the same pass missed (`miss_of`): the crates are asked for
    /// it all at once (#662).
    unknowns: Vec<Error>,
    /// Each later body's own failure, at the source it is in, so a
    /// failure in each crate-source binding of the pass refuses its item
    /// in the same round (D1120.4).
    others: Vec<(program::source::Id, Error)>,
}

#[derive(Debug)]
pub enum LoweringEvidence {
    Original(program::source::Id),
    Generated {
        source: program::source::Id,
        span: Span,
    },
    Unmapped(ImmutableString),
}

impl LoweringEvidence {
    /// The source the failure is in, when it is mapped to one.
    pub const fn source(&self) -> Option<program::source::Id> {
        match self {
            Self::Original(source) | Self::Generated { source, .. } => Some(*source),
            Self::Unmapped(_) => None,
        }
    }
}

impl LoweringFailure {
    pub fn original(source: program::source::Id, error: compile::Error) -> Self {
        Self {
            evidence: LoweringEvidence::Original(source),
            error,
            unknowns: Vec::new(),
            others: Vec::new(),
        }
    }

    pub fn generated(
        source: program::source::Id,
        span: Span,
        error: rawr_runtime::ParseError,
    ) -> Self {
        Self {
            evidence: LoweringEvidence::Generated { source, span },
            error: error.into(),
            unknowns: Vec::new(),
            others: Vec::new(),
        }
    }

    pub fn unmapped(reason: impl Into<ImmutableString>, error: rawr_runtime::ParseError) -> Self {
        Self {
            evidence: LoweringEvidence::Unmapped(reason.into()),
            error: error.into(),
            unknowns: Vec::new(),
            others: Vec::new(),
        }
    }

    pub fn into_parts(self) -> (LoweringEvidence, compile::Error) {
        (self.evidence, self.error)
    }

    /// The item Rawr doesn't know that `error` missed: itself, or the
    /// ordinary miss a call needing a proof-backed application is.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn miss_of(error: &Error) -> Option<&Error> {
        match error {
            // A member of a recovered miss's `!` (`recover_miss`) names nothing.
            Error::UnknownMember { owner, .. } if owner.as_str() == "!" => None,
            Error::UnknownType { .. }
            | Error::UnknownMember { .. }
            | Error::NoItem { .. }
            | Error::NotInModule { .. }
            | Error::UnknownImport { .. } => Some(error),
            // The first member's miss, which is asked for before the rest.
            Error::UnknownImports { imports } => imports.first(),
            Error::ImportedApplicationRequired {
                miss: Some(miss), ..
            } => Some(miss),
            // A crate macro's call with no expansion yet: rustc expands
            // every such call the pass finds in one run (#2151).
            Error::MacroExpansionRequired { .. } => Some(error),
            _ => None,
        }
    }

    /// Whether the failure is a miss a crate may answer once asked
    /// ([`Self::names_unknown`]), the ordinary miss behind a call needing a
    /// proof-backed application included.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn missed(&self) -> bool {
        matches!(self.error.kind(), compile::Kind::Resolution(error) if Self::miss_of(error).is_some())
    }

    /// Keep what `other`, a later body's failure, missed beside this one's
    /// own miss (#662).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn also(&mut self, other: Self) {
        if let compile::Kind::Resolution(error) = other.error.kind() {
            self.keep([error.clone()]);
            if let Some(source) = other.evidence.source() {
                self.others.push((source, error.clone()));
            }
        }
        self.unknowns.extend(other.unknowns);
        self.others.extend(other.others);
    }

    /// Each later body's failure the pass kept ([`Self::also`]), at its
    /// source.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn take_others(&mut self) -> Vec<(program::source::Id, Error)> {
        std::mem::take(&mut self.others)
    }

    /// Keep each of `errors` that misses an item Rawr doesn't know.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn keep(&mut self, errors: impl IntoIterator<Item = Error>) {
        for error in errors {
            if let Some(miss) = Self::miss_of(&error) {
                self.unknowns.push(miss.clone());
            }
        }
    }

    /// What else the same pass missed ([`Self::also`], [`Self::keep`]).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn take_unknowns(&mut self) -> Vec<Error> {
        std::mem::take(&mut self.unknowns)
    }

    /// Whether the failure names a type, member or import Rawr doesn't
    /// know, which a crate may give once it is asked for.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub fn names_unknown(&self) -> bool {
        matches!(
            self.error.kind(),
            compile::Kind::Resolution(
                Error::UnknownType { .. }
                    | Error::UnknownMember { .. }
                    | Error::NoItem { .. }
                    | Error::NotInModule { .. }
                    | Error::UnknownImport { .. }
                    | Error::UnknownImports { .. }
            )
        )
    }

    /// This failure with the report rustc prints for it kept against its
    /// own source in `sources`, the compiled program's: a piece of crate
    /// source a compile appended (D1187.3) is no source the load read, so
    /// only the program can say where in that crate's file the failure is
    /// (#2747). A miss a crate may answer is asked for, never printed, and
    /// keeps no report.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    #[must_use]
    pub fn placed(mut self, sources: &rawr_runtime::program::Source) -> Self {
        if self.missed() || self.error.kept().is_some() {
            return self;
        }
        let Some(source) = self.evidence.source() else {
            return self;
        };
        if source.index() >= sources.len() {
            return self;
        }
        let Ok(file) = sources.table().resolve(sources.key(source)) else {
            return self;
        };
        let report = match &self.evidence {
            LoweringEvidence::Generated { span, .. } => self.error.report_at(file.clone(), *span),
            _ => self.error.report(file.clone()),
        };
        if let Ok(report) = report {
            self.error = self.error.with_report(report);
        }
        self
    }

    #[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
    pub fn into_error(self) -> compile::Error {
        match self.evidence {
            LoweringEvidence::Original(_) => self.error,
            LoweringEvidence::Generated { span, .. } => self.error.at(span.start()),
            LoweringEvidence::Unmapped(_) => self.error.at(rawr_runtime::Position::NONE),
        }
    }
}

/// The kept source of rustc's answer to a `use` of the dependency macro
/// `qualified` in the project at `project`, when rustc resolved it there
/// or another project shared its resolution in rawr's home `home`.
#[cfg(feature = "rust-import")]
pub fn resolved_macro_use(
    project: &std::path::Path,
    home: &std::path::Path,
    qualified: &str,
) -> Option<std::path::PathBuf> {
    use rawr_import_vocabulary::expand::call;
    let used = call::Call::used(qualified);
    let path = used.source_path(project);
    let kept = |path: &std::path::Path| {
        std::fs::read_to_string(path)
            .ok()
            .is_some_and(|text| call::kept(&text).is_some())
    };
    // Another project of the same build may have resolved it (D1156.4).
    (kept(&path) || used.adopt_shared(home, project) && kept(&path)).then_some(path)
}

impl Program {
    /// Each `use` that binds a dependency's macro by name
    /// ([`item::Import::CrateMacro`]) and that rustc hasn't resolved yet in
    /// the project at `project`, as the source it is in and the miss rustc
    /// answers: rustc resolves each in the small crate a call's expansion
    /// runs in, so one that names no macro is E0432 whether or not a body
    /// calls it (#2155). One rustc resolved is kept as an empty expansion
    /// source, named in `named` as a check reads it so a passing check
    /// keeps it. `home` is rawr's home, where projects share resolutions
    /// ([`resolved_macro_use`]).
    #[cfg(feature = "rust-import")]
    pub fn unresolved_crate_macros(
        &self,
        project: &std::path::Path,
        home: &std::path::Path,
        named: &mut rawr_import_vocabulary::expand::kept::Named,
    ) -> Vec<(program::source::Id, Error)> {
        use rawr_import_vocabulary::expand::call;
        let mut unresolved: Vec<(program::source::Id, Error)> = Vec::new();
        let bindings = self.items.iter().filter_map(|shell| match &shell.kind {
            item::Kind::Use(used) => Some((shell.source, used)),
            _ => None,
        });
        for (source, used) in bindings {
            for binding in &used.bindings {
                if binding.target != item::Import::CrateMacro {
                    continue;
                }
                if let Some(path) = resolved_macro_use(project, home, &binding.qualified) {
                    named.name(&path);
                    continue;
                }
                let request = call::Call::used(&binding.qualified);
                let call: Box<[u8]> = serde_json::to_vec(&request).unwrap_or_default().into();
                let known = |(_, missed): &(_, Error)| {
                    matches!(missed, Error::MacroExpansionRequired { call: known, .. }
                        if *known == call)
                };
                if unresolved.iter().any(known) {
                    continue;
                }
                unresolved.push((
                    source,
                    Error::MacroExpansionRequired {
                        path: binding.qualified.clone(),
                        call,
                        reference: binding.name.span,
                    },
                ));
            }
        }
        unresolved
    }

    pub fn package(&self) -> &str {
        &self.package
    }

    /// The features Cargo enables for the package.
    pub const fn features(&self) -> &rawr_runtime::features::Enabled {
        &self.features
    }

    /// The edition each source's package is written in, by the source's
    /// index.
    pub fn editions(&self) -> &[rawr_runtime::edition::Edition] {
        &self.editions
    }

    /// The entry package's workspace, as Cargo described it.
    pub const fn workspace(&self) -> Option<&std::sync::Arc<crate::project::cargo::Workspace>> {
        self.workspace.as_ref()
    }

    /// Access the source promoted into this resolved program.
    #[must_use]
    pub const fn source(&self) -> &program::Source {
        &self.source
    }

    /// Return the number of resolved top-level item shells.
    #[must_use]
    pub const fn item_count(&self) -> usize {
        self.items.len()
    }

    /// Return the number of nominal type definitions in this generation.
    #[must_use]
    pub const fn type_count(&self) -> usize {
        self.types.len()
    }

    /// Return the number of resolved inherent methods in this generation.
    #[must_use]
    pub const fn method_count(&self) -> usize {
        self.methods.len()
    }

    #[allow(dead_code)]
    pub const fn items(&self) -> &[item::Shell] {
        &self.items
    }

    /// The std traits the crate names, by name (D711 step 2).
    pub const fn std_traits(&self) -> &BTreeMap<ImmutableString, item::Trait> {
        &self.std_traits
    }

    #[allow(dead_code)]
    pub const fn types(&self) -> &[type_def::Definition] {
        &self.types
    }

    /// Each marked type rawr's copy of a native root's crate mirrors
    /// (#1249), with the identity of the mirror `host` has at its Rust
    /// path. A type that names the mirror names the marked type: through a
    /// native alias, in a crate type's arguments, in a given value's type
    /// (#1484).
    #[cfg(feature = "rust-import")]
    pub fn mirrored<'p>(
        &'p self,
        host: &'p rawr_runtime::host::Registry,
    ) -> impl Iterator<
        Item = (
            rawr_runtime::host::type_def::import::Identity,
            &'p type_def::Definition,
        ),
    > + 'p {
        self.types.iter().filter_map(move |definition| {
            let key = definition.key();
            let path = std::iter::once(ImmutableString::from(key.package()))
                .chain(key.modules().iter().cloned())
                .chain([ImmutableString::from(key.name())])
                .collect::<Box<[_]>>();
            let rust = self.mirrors.get(&path)?.join("::");
            let identity = host.type_(&rust)?.identity().imported()?;
            Some((*identity, definition))
        })
    }

    #[allow(dead_code)]
    pub const fn methods(&self) -> &[method::Definition] {
        &self.methods
    }

    /// The functions of impls for builtin and crate types.
    #[allow(dead_code)]
    pub const fn builtin_methods(&self) -> &[method::Definition] {
        &self.builtin_methods
    }

    /// The default bodies checked at their traits, which no impl receives
    /// (#191).
    pub const fn checked_defaults(&self) -> &[method::Definition] {
        &self.checked_defaults
    }

    /// The function each body's qualified path names, by the path's span.
    pub const fn qualified_functions(
        &self,
    ) -> &BTreeMap<(program::source::Id, Span), rawr_runtime::item::Key> {
        &self.qualified_functions
    }

    /// The type each body's qualified path names as an owner, by the path's
    /// span.
    pub const fn qualified_owners(
        &self,
    ) -> &BTreeMap<(program::source::Id, Span), type_def::Identity> {
        &self.qualified_owners
    }

    /// The type alias a body's path names through a module, by the path's
    /// span.
    pub const fn qualified_aliases(
        &self,
    ) -> &BTreeMap<(program::source::Id, Span), resolved::Alias> {
        &self.qualified_aliases
    }

    /// The type each pattern's qualified path names as an owner, by the
    /// path's span.
    pub const fn qualified_pattern_owners(
        &self,
    ) -> &BTreeMap<(program::source::Id, Span), type_def::Identity> {
        &self.qualified_pattern_owners
    }

    /// Qualified expression paths into a `.rs` module, by path span,
    /// spelled through the app's crate name.
    /// The `macro_rules!` macros of dependencies, by the program's path to
    /// each, that a piece's bodies call and no facade holds
    /// (`append::Piece::macros`).
    #[cfg(feature = "rust-import")]
    pub const fn source_macros(
        &self,
    ) -> &BTreeMap<ImmutableString, rawr_runtime::host::item::Definition> {
        &self.source_macros
    }

    /// The `macro_rules!` macro of a dependency at `path` a piece's bodies
    /// call that no facade holds ([`Self::source_macros`]).
    #[cfg(feature = "rust-import")]
    pub fn source_macro(&self, path: &str) -> Option<&rawr_runtime::host::item::MacroRules> {
        self.source_macros
            .get(path)
            .and_then(rawr_runtime::host::item::Definition::macro_rules_source)
    }

    pub const fn qualified_rust(
        &self,
    ) -> &BTreeMap<(program::source::Id, Span), Box<[ImmutableString]>> {
        &self.qualified_rust
    }

    /// The crate trait a body's path names through a module, by the span
    /// of the trait's path, as the name the trait is known by.
    pub const fn qualified_traits(
        &self,
    ) -> &BTreeMap<(program::source::Id, Span), ImmutableString> {
        &self.qualified_traits
    }

    /// The name each source writes a crate trait by, when another module's
    /// trait has that name too, with each name a block's trait has there.
    pub const fn trait_names(&self) -> &BTreeMap<(program::source::Id, ImmutableString), Known> {
        &self.trait_names
    }

    /// The app crate's name, when a marked root's `async fn main` names a
    /// runtime's entry (D513.4).
    pub const fn entry_crate(&self) -> Option<&ImmutableString> {
        self.entry_crate.as_ref()
    }

    /// The marked types of a native root the runner holds as their
    /// mirrors, each by its package and path, with its Rust path (#1249).
    #[cfg(feature = "rust-import")]
    pub const fn mirrors(&self) -> &BTreeMap<Box<[ImmutableString]>, Box<[ImmutableString]>> {
        &self.mirrors
    }

    /// Whether the crate root is native Rust whose marked modules rawr
    /// interprets (D501).
    #[cfg(feature = "rust-import")]
    pub const fn native_root(&self) -> bool {
        self.native_root
    }

    /// The roots of the facades of the program's own crate and its
    /// binary's.
    #[cfg(feature = "rust-import")]
    pub const fn own(&self) -> &[ImmutableString] {
        &self.own
    }

    /// The crates a package's manifest names, as rustc's extern prelude
    /// has them. `None` for a source compiled alone.
    pub const fn crates(&self) -> Option<&extern_prelude::Prelude> {
        self.crates.as_ref()
    }

    /// The type aliases each source names, declared or imported.
    pub const fn aliases(
        &self,
    ) -> &BTreeMap<(program::source::Id, ImmutableString), resolved::Alias> {
        &self.aliases
    }

    /// Each source's statements outside its items.
    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }

    /// What native code holds of the program, when it runs under a native
    /// root.
    #[cfg(feature = "rust-import")]
    pub const fn native(&self) -> Option<&std::sync::Arc<native::Capture>> {
        self.native.as_ref()
    }

    /// The instances native code calls templates at, as the generated
    /// crate's last check recorded them (D869).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub fn natives(&self) -> &[record::Native] {
        &self.natives
    }

    /// Each source's original imports with their lexical scopes (D652).
    pub const fn lexical(&self) -> &BTreeMap<program::source::Id, Box<[rawr_runtime::item::Use]>> {
        &self.lexical
    }

    /// Where rustc puts a `use` it suggests in each source's module.
    pub const fn placements(&self) -> &BTreeMap<program::source::Id, rawr_runtime::Position> {
        &self.placements
    }

    /// The program's own `macro_rules!` macros and their scopes.
    pub const fn macros(&self) -> &macros::Table {
        &self.macros
    }

    /// The resolution stamp of `source`'s unit: one an earlier program
    /// held while what this program holds of the unit is as it was there
    /// (`stamp`). `None` for a source no kept resolution stamped.
    pub fn resolution(&self, source: program::source::Id) -> Option<stamp::Stamp> {
        self.resolutions.get(&source).copied()
    }
}

impl Program {
    /// The program with each script's module `rename` gives in place of
    /// its own, as a test holds a module as a crate's source without the
    /// package graph that would name it so.
    #[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
    pub fn renamed_scripts(mut self, mut rename: impl FnMut(&Script) -> Option<Namespace>) -> Self {
        for script in &mut self.scripts {
            if let Some(namespace) = rename(script) {
                script.namespace = namespace;
            }
        }
        self
    }

    /// What the program holds, written out, which a test compares.
    #[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
    pub fn written(&self) -> String {
        let scripts = self
            .scripts
            .iter()
            .map(|script| format!("{:?}|{:?}|{}", script.source, script.namespace, script.text))
            .collect::<Vec<_>>();
        format!(
            "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n\
             {:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}",
            self.package,
            self.items,
            self.types,
            self.methods,
            self.builtin_methods,
            self.std_traits,
            self.qualified_functions,
            self.qualified_owners,
            self.qualified_pattern_owners,
            self.qualified_rust,
            self.qualified_traits,
            self.trait_names,
            self.entry_crate,
            self.mirrors,
            self.own,
            self.aliases,
            scripts,
            self.lexical,
            self.macros,
        )
    }
}

#[cfg(feature = "rust-import")]
pub enum ImportedFailure {
    Lowering(LoweringFailure),
    Surface(rawr_import_vocabulary::Error),
}

#[cfg(feature = "rust-import")]
impl ImportedFailure {
    /// This failure's report kept against its source in `sources`
    /// ([`LoweringFailure::placed`]).
    #[must_use]
    pub fn placed(self, sources: &rawr_runtime::program::Source) -> Self {
        match self {
            Self::Lowering(failure) => Self::Lowering(failure.placed(sources)),
            Self::Surface(error) => Self::Surface(error),
        }
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn into_error(self) -> compile::Error {
        match self {
            Self::Lowering(failure) => failure.into_error(),
            Self::Surface(error) => {
                panic!("unexpected allocation failure in compiler test: {error}")
            }
        }
    }
}

/// The importer's refusal for a charge the runtime's [`host::ImportAllocation`]
/// refused: a limit keeps its axis and amounts, and any other refusal is the
/// importer's allocation refusal.
#[cfg(feature = "rust-import")]
pub fn imported_refusal(error: host::Error) -> rawr_import_vocabulary::Error {
    match error {
        host::Error::Limit {
            resource,
            limit,
            actual,
        } => rawr_import_vocabulary::Error::Limit {
            resource,
            limit,
            actual,
        },
        _ => rawr_import_vocabulary::Error::Allocation,
    }
}

/// Ship `files` with this process's programs: `include_bytes!` and
/// `include_str!` of exactly one of their paths give its bytes, read from
/// no disk, even for an engine that grants no file (`Access`). Every
/// other path is read as before.
pub fn bundle_files(files: &'static [(&'static str, &'static [u8])]) {
    let _ = BUNDLED.set(files);
}

/// The index and bytes of the file shipped for `path` with [`bundle_files`].
pub fn bundled(path: &str) -> Option<(usize, &'static [u8])> {
    BUNDLED
        .get()?
        .iter()
        .enumerate()
        .find_map(|(index, (shipped, bytes))| (*shipped == path).then_some((index, *bytes)))
}

/// The static module that holds the [`bundle_files`] bytes, as constants.
pub const BUNDLE_MODULE: &str = "rawr_bundle";

/// The module path of the shipped file at `index`.
pub fn bundled_constant(index: usize) -> String {
    format!("{BUNDLE_MODULE}::file_{index}")
}

/// The [`bundle_files`] bytes as a module of constants, one array of bytes
/// per file, built once. An Engine that runs programs including them
/// registers it as the static module [`BUNDLE_MODULE`]. A program reads
/// the constant rather than parsing an array literal of its bytes, and each
/// constant is tagged so data size checks leave its shipped bytes out
/// ([`bundled_len`]): a shipped file loads where the Engine's array limit is
/// smaller than it.
#[must_use]
pub fn bundle_module() -> rawr_runtime::Module {
    let mut module = rawr_runtime::Module::new();
    for (index, (_, bytes)) in BUNDLED
        .get()
        .copied()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let array = bytes
            .iter()
            .map(|byte| rawr_runtime::Dynamic::from_int(rawr_runtime::INT::from(*byte)))
            .collect::<rawr_runtime::Array>();
        let mut value = rawr_runtime::Dynamic::from_array(array);
        let tag = rawr_runtime::types::dynamic::Tag::try_from(index)
            .ok()
            .and_then(|index| BUNDLE_TAG.checked_add(index))
            .expect("a host ships a few files");
        value.set_tag(tag);
        module.set_var(format!("file_{index}"), value);
    }
    module
}

/// Resolve all item declarations and header types in a parsed unit.
///
/// This is the only transformation that can construct a [`Program`].
pub fn resolve(unit: parse::Unit, host: &host::Registry) -> Result<Program, Error> {
    let evidence = rawr_runtime::diagnostic::Source::new("<memory>", unit.source().text())
        .expect("the compiler-owned in-memory source identity is valid");
    resolve_with_evidence(unit, host, evidence)
}

pub fn resolve_with_evidence(
    unit: parse::Unit,
    host: &host::Registry,
    evidence: rawr_runtime::diagnostic::Source,
) -> Result<Program, Error> {
    resolve_with_evidence_and_namespace(
        unit,
        host,
        &Namespace::root(),
        AllocationOrder::Source,
        evidence,
    )
}

/// rustc's E0752: the program's `main` is `async` with no runtime's entry,
/// such as `#[tokio::main]`, to run its future. A runtime's entry names a
/// crate `crates` holds, else it is E0433 as rustc resolves it first.
pub fn async_main(
    items: &[rawr_runtime::item::Parsed],
    crates: Option<&extern_prelude::Prelude>,
) -> Result<(), Error> {
    for item in items {
        if let (rawr_runtime::item::Parsed::Function(function), Some(crates)) = (item, crates)
            && function.name.text == "main"
        {
            for attribute in &function.header.attributes {
                if runtime_entry(&attribute.path) {
                    let first = &attribute.path.segments[0].name;
                    crates.reach(&first.text, first.span)?;
                }
            }
        }
    }
    let refused = items.iter().find_map(|item| match item {
        rawr_runtime::item::Parsed::Function(function)
            if function.name.text == "main"
                && function.asynchronous
                && !function
                    .header
                    .attributes
                    .iter()
                    .any(|attribute| runtime_entry(&attribute.path)) =>
        {
            Some(function)
        }
        _ => None,
    });
    match refused {
        Some(function) => Err(Error::AsyncMain {
            at: Span::new(function.span.start(), function.name.span.end()),
        }),
        None => Ok(()),
    }
}

/// Whether `path` names a runtime's entry macro: a crate's `main`, as
/// `#[tokio::main]` and `#[async_std::main]` are.
pub fn runtime_entry(path: &rawr_runtime::item::type_ref::Path) -> bool {
    path.segments.len() > 1
        && path
            .segments
            .last()
            .is_some_and(|segment| segment.name.text == "main")
}

fn resolve_with_evidence_and_namespace(
    unit: parse::Unit,
    host: &host::Registry,
    namespace: &Namespace,
    allocation_order: AllocationOrder,
    evidence: rawr_runtime::diagnostic::Source,
) -> Result<Program, Error> {
    std_trait::begin();
    let lexical = BTreeMap::from([(
        program::source::Id::ROOT,
        unit.imports().to_vec().into_boxed_slice(),
    )]);
    let placements = unit
        .use_placement()
        .map(|at| (program::source::Id::ROOT, at))
        .into_iter()
        .collect();
    let macros = macros::Table::new([macros::Module::new(
        program::source::Id::ROOT,
        &namespace.package,
        &[],
        unit.items(),
        unit.macros(),
        unit.inner_attributes(),
        unit.expansions(),
    )]);
    let (source, parsed_items, _, statement_source) = unit.into_parts();
    if let Some(module) = parsed_items.iter().find_map(|item| match item {
        rawr_runtime::item::Parsed::Module(module) => Some(module),
        rawr_runtime::item::Parsed::Use(_)
        | rawr_runtime::item::Parsed::Struct(_)
        | rawr_runtime::item::Parsed::Enum(_)
        | rawr_runtime::item::Parsed::Impl(_)
        | rawr_runtime::item::Parsed::Trait(_)
        | rawr_runtime::item::Parsed::Function(_)
        | rawr_runtime::item::Parsed::TypeAlias(_) => None,
    }) {
        return Err(Error::UnsupportedNominalSyntax {
            construct: "file modules require project/package compilation".into(),
            source: module.span,
        });
    }
    async_main(&parsed_items, None)?;
    let symbols = Symbols::predeclare(&parsed_items, namespace, allocation_order, host)?;
    let mut items = Vec::with_capacity(parsed_items.len());

    let aliases = source_aliases(program::source::Id::ROOT, &symbols.types);
    // The modules the unit's `use`s bind, by name, as a package's units
    // read them (`package::write_renamed_modules`).
    let modules = (0..parsed_items.len())
        .filter_map(|index| symbols.resolved_use(index))
        .flat_map(|used| used.bindings.iter())
        .filter(|binding| {
            matches!(
                binding.target,
                item::Import::Module | item::Import::ModuleItem { .. }
            )
        })
        .map(|binding| (binding.name.text.clone(), binding.qualified.clone()))
        .collect::<BTreeMap<_, _>>();
    for (source_index, mut parsed) in parsed_items.into_vec().into_iter().enumerate() {
        if matches!(parsed, rawr_runtime::item::Parsed::TypeAlias(_)) {
            continue;
        }
        signature_path::write_renamed_modules(&mut parsed, &modules);
        let types = symbols.types_at(parsed.scope());
        items.push(resolve_item(
            symbols.item_id(source_index),
            program::source::Id::ROOT,
            symbols.item_key(source_index).cloned(),
            symbols.resolved_use(source_index).cloned(),
            parsed,
            types,
            host,
            #[cfg(feature = "rust-import")]
            None,
        )?);
    }

    let definitions = symbols
        .finish(&items, host)
        .map_err(LocatedError::into_error)?;
    let (methods, builtin_methods, checked_defaults, std_traits) =
        resolve_methods(&mut items, &definitions, host, &mut Past::new(&mut Err))
            .map_err(LocatedError::into_error)?
            .expect("a pass that keeps no failure goes past none");
    elided_lifetimes(&items).map_err(LocatedError::into_error)?;
    resolve_functions(&mut items).map_err(LocatedError::into_error)?;

    let program = Program {
        #[cfg(feature = "rust-import")]
        native: None,
        package: namespace.package.clone(),
        source: program::Source::from_resolved(source, evidence),
        items: items.into_boxed_slice(),
        types: definitions.into_boxed_slice(),
        methods: methods.into_boxed_slice(),
        builtin_methods: builtin_methods.into_boxed_slice(),
        checked_defaults: checked_defaults.into_boxed_slice(),
        std_traits,
        qualified_functions: BTreeMap::new(),
        qualified_owners: BTreeMap::new(),
        qualified_aliases: BTreeMap::new(),
        qualified_pattern_owners: BTreeMap::new(),
        qualified_rust: BTreeMap::new(),
        qualified_traits: BTreeMap::new(),
        trait_names: BTreeMap::new(),
        entry_crate: None,
        #[cfg(feature = "rust-import")]
        mirrors: BTreeMap::new(),
        #[cfg(feature = "rust-import")]
        native_root: false,
        #[cfg(feature = "rust-import")]
        own: Box::new([]),
        crates: None,
        // The configuration `Engine::parse_unit` parses with: no feature
        // and no target option holds.
        features: rawr_runtime::features::Enabled::default(),
        editions: Box::default(),
        workspace: None,
        aliases,
        scripts: vec![Script {
            source: program::source::Id::ROOT,
            namespace: namespace.clone(),
            text: statement_source.into(),
        }]
        .into_boxed_slice(),
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        natives: Vec::new(),
        lexical,
        placements,
        macros,
        // A unit resolved alone keeps no resolution to stamp.
        resolutions: BTreeMap::new(),
        #[cfg(feature = "rust-import")]
        keyed: append::Keyed::default(),
        #[cfg(feature = "rust-import")]
        source_macros: BTreeMap::new(),
        #[cfg(feature = "rust-import")]
        piece_traits: std::collections::BTreeSet::new(),
        #[cfg(feature = "rust-import")]
        piece_sources: std::collections::BTreeSet::new(),
    };
    validate_invocation_storage(&program).map_err(LocatedError::into_error)?;
    infinite::Layouts::of(&program)
        .reject()
        .map_err(LocatedError::into_error)?;
    Ok(program)
}

pub fn validate_invocation_storage(program: &Program) -> Result<(), LocatedError> {
    program.items().iter().try_for_each(invocation_storage)
}

/// rustc's lending of a callback's invocation value, which `shell` may
/// store nowhere: in no field, payload, parameter or output.
fn invocation_storage(shell: &item::Shell) -> Result<(), LocatedError> {
    {
        let reject = |ty: &resolved::Type, role: &str| {
            invocation_path(ty).map(|path| {
                LocatedError::primary(
                    shell.source,
                    Error::InvalidHostOperation {
                        reason: format!(
                            "`{path}` in {role} is not supported in Rawr yet: it is valid only \
                             inside the callback that receives it"
                        )
                        .into(),
                        item: path.into(),
                        operation: type_span(ty),
                    },
                )
            })
        };

        match &shell.kind {
            item::Kind::Struct(item) => {
                for field in &item.fields {
                    if let Some(error) = reject(&field.ty, "a struct field") {
                        return Err(error);
                    }
                }
            }
            item::Kind::Enum(item) => {
                for variant in &item.variants {
                    for payload in &variant.payload {
                        if let Some(error) = reject(payload, "an enum variant") {
                            return Err(error);
                        }
                    }
                }
            }
            item::Kind::Function(function) => {
                for parameter in &function.parameters {
                    if let Some(error) = reject(&parameter.ty, "a function's parameters") {
                        return Err(error);
                    }
                }
                if let Some(error) = function
                    .output
                    .as_ref()
                    .and_then(|output| reject(output, "a function's return type"))
                {
                    return Err(error);
                }
            }
            item::Kind::Impl(item) => {
                for function in &item.functions {
                    for parameter in &function.parameters {
                        if let Some(error) = reject(&parameter.ty, "a method's parameters") {
                            return Err(error);
                        }
                    }
                    if let Some(error) = function
                        .output
                        .as_ref()
                        .and_then(|output| reject(output, "a method's return type"))
                    {
                        return Err(error);
                    }
                }
            }
            item::Kind::Use(_) | item::Kind::Trait(_) => {}
        }
    }
    Ok(())
}

pub fn direct_mutable_invocation(ty: &resolved::Type) -> bool {
    let resolved::Type::Reference {
        mutable: true,
        target,
        ..
    } = ty
    else {
        return false;
    };
    matches!(target.as_ref(), resolved::Type::Path(path) if matches!(
        &path.target,
        resolved::Target::Host { definition, .. }
            if definition.storage() == host::type_def::Storage::Invocation
    ))
}

fn invocation_path(ty: &resolved::Type) -> Option<String> {
    match ty {
        resolved::Type::Unit(_) => None,
        resolved::Type::Tuple { members, .. } => members.iter().find_map(invocation_path),
        resolved::Type::Reference { target, .. } => invocation_path(target),
        resolved::Type::Path(path) => {
            match &path.target {
                resolved::Target::Host { definition, .. }
                    if definition.storage() == host::type_def::Storage::Invocation =>
                {
                    return Some(definition.path());
                }
                resolved::Target::Builtin
                | resolved::Target::Host { .. }
                | resolved::Target::Script { .. }
                | resolved::Target::Parameter
                | resolved::Target::Opaque(_)
                | resolved::Target::Projection(..)
                | resolved::Target::Alias(_)
                | resolved::Target::Std(_) => {}
            }
            path.arguments.iter().find_map(|argument| match argument {
                resolved::Argument::Type(ty) => invocation_path(ty),
                resolved::Argument::Lifetime(_) => None,
            })
        }
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn resolve_with(
    unit: parse::Unit,
    host: &host::Registry,
    namespace: &Namespace,
    allocation_order: AllocationOrder,
) -> Result<Program, Error> {
    let evidence = rawr_runtime::diagnostic::Source::new("<memory>", unit.source().text())
        .expect("the compiler-owned in-memory source identity is valid");
    resolve_with_evidence_and_namespace(unit, host, namespace, allocation_order, evidence)
}

/// A reference written without its lifetime in a struct's field or a
/// variant's payload, where no elision gives it one: rustc's E0106. A
/// function type's or a trait object's own references may leave it out.
fn missing_lifetime(ty: &rawr_runtime::item::type_ref::Type) -> Result<(), Error> {
    use rawr_runtime::item::type_ref::{is_fn_type, Argument, Type, DYN_SEGMENT};
    match ty {
        Type::Unit(_) => Ok(()),
        Type::Tuple { members, .. } => members.iter().try_for_each(missing_lifetime),
        Type::Reference {
            lifetime: None,
            span,
            ..
        } => Err(Error::BorrowConflict {
            code: "E0106",
            message: "missing lifetime specifier".into(),
            access: *span,
            borrow: Span::NONE,
        }),
        Type::Reference { target, .. } => missing_lifetime(target),
        Type::Path(path)
            if path.segments.first().is_some_and(|segment| {
                is_fn_type(&segment.name.text) || segment.name.text == DYN_SEGMENT
            }) =>
        {
            Ok(())
        }
        Type::Path(path) => path
            .segments
            .iter()
            .flat_map(|segment| segment.arguments.iter())
            .try_for_each(|argument| match argument {
                Argument::Type(ty) => missing_lifetime(ty),
                Argument::Lifetime(_) => Ok(()),
            }),
    }
}

struct Symbols {
    item_ids: Vec<rawr_runtime::item::Id>,
    item_keys: Vec<Option<rawr_runtime::item::Key>>,
    types: BTreeMap<ImmutableString, resolved::Target>,
    /// The names each block that binds a type sees: its own over those of
    /// the blocks it is nested in, over the module's `types`.
    block_types: BTreeMap<Span, BTreeMap<ImmutableString, resolved::Target>>,
    declarations: Vec<type_def::Declaration>,
    uses: Vec<Option<item::Use>>,
}

impl Symbols {
    fn predeclare(
        items: &[rawr_runtime::item::Parsed],
        namespace: &Namespace,
        allocation_order: AllocationOrder,
        host: &host::Registry,
    ) -> Result<Self, Error> {
        // Each scope's declarations, the module's under `None`: a block's
        // item may share a name with another scope's.
        let mut declarations = BTreeMap::<Option<Span>, BTreeMap<ImmutableString, Span>>::new();
        let mut item_ids = vec![None; items.len()];
        let mut item_keys = vec![None; items.len()];
        let mut declared = BTreeMap::<Option<Span>, BTreeMap<_, _>>::new();
        let mut type_declarations = Vec::new();
        let mut type_ids = std::collections::BTreeSet::new();

        for parsed in items {
            let Some((name, _, _)) = named_declaration(parsed) else {
                continue;
            };
            let scope = declarations.entry(parsed.scope()).or_default();
            if let Some(previous_declaration) = scope.get(name.text.as_str()) {
                return Err(Error::DuplicateItem {
                    name: name.text.clone(),
                    declaration: name.span,
                    previous_declaration: *previous_declaration,
                });
            }

            scope.insert(name.text.clone(), name.span);
        }
        for parsed in items {
            let rawr_runtime::item::Parsed::TypeAlias(alias) = parsed else {
                continue;
            };
            let name = &alias.name;
            let scope = declarations.entry(parsed.scope()).or_default();
            if let Some(previous_declaration) = scope.get(name.text.as_str()) {
                return Err(Error::DuplicateItem {
                    name: name.text.clone(),
                    declaration: name.span,
                    previous_declaration: *previous_declaration,
                });
            }
            scope.insert(name.text.clone(), name.span);
            declared
                .entry(parsed.scope())
                .or_default()
                .insert(name.text.clone(), unresolved_alias(alias));
        }

        let mut source_indices: Vec<_> = (0..items.len()).collect();

        if allocation_order == AllocationOrder::Reverse {
            source_indices.reverse();
        }

        let ordinals = block::ordinals(items);
        for (dense_index, source_index) in source_indices.into_iter().enumerate() {
            let item_id = rawr_runtime::item::Id::from_index(dense_index);
            item_ids[source_index] = Some(item_id);

            let Some((name, type_kind, item_kind)) = named_declaration(&items[source_index]) else {
                continue;
            };

            let ordinal = ordinals[source_index];
            item_keys[source_index] =
                Some(namespace.item_key(&name.text, item_kind).in_block(ordinal));

            if let Some(kind) = type_kind {
                let key = namespace.type_key(&name.text).in_block(ordinal);
                let id = type_def::Id::keyed(&key, &mut type_ids);
                declared
                    .entry(items[source_index].scope())
                    .or_default()
                    .insert(
                        name.text.clone(),
                        resolved::Target::Script {
                            definition: id,
                            identity: type_def::Identity::Script(key.clone()),
                        },
                    );
                type_declarations.push(type_def::Declaration::new(
                    id,
                    item_id,
                    key,
                    name.text.clone(),
                    name.span,
                    kind,
                ));
            }
        }

        let mut uses = vec![None; items.len()];
        let members = |scope: Option<Span>| {
            items
                .iter()
                .enumerate()
                .filter(|(_, parsed)| parsed.scope() == scope)
                .collect::<Vec<_>>()
        };
        let empty = BTreeMap::new();
        let mut types = declared.remove(&None).unwrap_or_default();
        bind_scope(
            &members(None),
            host,
            declarations.get(&None).unwrap_or(&empty),
            &[],
            &mut types,
            &mut uses,
        )?;

        // Each block's names over those of the scopes it is nested in,
        // outermost first. A block that binds no type sees its parent's.
        let mut block_types = BTreeMap::new();
        for scope in block::scopes(items) {
            let members = members(Some(scope));
            let binds_type = declared.contains_key(&Some(scope))
                || members
                    .iter()
                    .any(|(_, parsed)| matches!(parsed, rawr_runtime::item::Parsed::Use(_)));
            if !binds_type {
                continue;
            }
            let mut scoped = block::innermost(&block_types, scope)
                .unwrap_or(&types)
                .clone();
            scoped.extend(declared.remove(&Some(scope)).unwrap_or_default());
            // The `use`s of the scopes it is nested in, innermost first.
            let outer = (0..items.len())
                .rev()
                .filter(|index| {
                    items[*index]
                        .scope()
                        .is_none_or(|outer| outer != scope && block::encloses(outer, scope))
                })
                .filter_map(|index| uses[index].clone())
                .collect::<Vec<_>>();
            bind_scope(
                &members,
                host,
                declarations.get(&Some(scope)).unwrap_or(&empty),
                &outer,
                &mut scoped,
                &mut uses,
            )?;
            block_types.insert(scope, scoped);
        }

        Ok(Self {
            item_ids: item_ids
                .into_iter()
                .map(|id| id.expect("every parsed item receives one generation-local ID"))
                .collect(),
            item_keys,
            types,
            block_types,
            declarations: type_declarations,
            uses,
        })
    }

    /// The names an item declared in `scope` sees.
    fn types_at(&self, scope: Option<Span>) -> &BTreeMap<ImmutableString, resolved::Target> {
        scope
            .and_then(|block| block::innermost(&self.block_types, block))
            .unwrap_or(&self.types)
    }

    fn item_id(&self, source_index: usize) -> rawr_runtime::item::Id {
        self.item_ids[source_index]
    }

    fn item_key(&self, source_index: usize) -> Option<&rawr_runtime::item::Key> {
        self.item_keys[source_index].as_ref()
    }

    fn resolved_use(&self, source_index: usize) -> Option<&item::Use> {
        self.uses[source_index].as_ref()
    }

    fn finish(
        self,
        items: &[item::Shell],
        host: &host::Registry,
    ) -> Result<Vec<type_def::Definition>, LocatedError> {
        let mut schemas = BTreeMap::new();
        let capabilities = crate::derive::resolve(
            items,
            host,
            &crate::derive::Expanded::new(),
            &BTreeMap::new(),
        )?;

        for shell in items {
            match &shell.kind {
                item::Kind::Struct(item) => {
                    schemas.insert(item.definition, model::struct_schema(item));
                }
                item::Kind::Enum(item) => {
                    schemas.insert(item.definition, model::enum_schema(item));
                }
                item::Kind::Use(_)
                | item::Kind::Impl(_)
                | item::Kind::Trait(_)
                | item::Kind::Function(_) => {}
            }
        }

        Ok(self
            .declarations
            .into_iter()
            .map(|declaration| {
                let schema = schemas
                    .remove(&declaration.id())
                    .expect("each predeclared nominal type resolves exactly one schema");
                let capability_set = capabilities[&declaration.id()];
                declaration.resolve(schema, capability_set)
            })
            .collect())
    }
}

/// Bind the imports and aliases of one scope's `members`, by their indices
/// among the module's items, into `types`, which holds what the scope sees
/// already; `outer` are the imports of the scopes it is nested in, which
/// its own `use`s may start from.
fn bind_scope(
    members: &[(usize, &rawr_runtime::item::Parsed)],
    host: &host::Registry,
    declarations: &BTreeMap<ImmutableString, Span>,
    outer: &[item::Use],
    types: &mut BTreeMap<ImmutableString, resolved::Target>,
    uses: &mut [Option<item::Use>],
) -> Result<(), Error> {
    let parsed = members
        .iter()
        .map(|(_, parsed)| *parsed)
        .collect::<Vec<_>>();
    let resolved = resolve_imports(&parsed, host, declarations, outer, types)?;
    let visible = resolved
        .iter()
        .cloned()
        .chain(outer.iter().cloned().map(Some))
        .collect::<Vec<_>>();
    module_header_types(&parsed, &visible, host, types);
    if let Some(error) = resolve_aliases(&parsed, types, host) {
        return Err(error);
    }
    for ((index, _), used) in members.iter().zip(resolved) {
        uses[*index] = used;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllocationOrder {
    Source,
    Reverse,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Namespace {
    package: ImmutableString,
    modules: Box<[ImmutableString]>,
}

impl Namespace {
    fn root() -> Self {
        Self {
            package: "main".into(),
            modules: Box::default(),
        }
    }

    /// The module at `modules` of `package`.
    pub const fn from_parts(package: ImmutableString, modules: Box<[ImmutableString]>) -> Self {
        Self { package, modules }
    }

    /// The package the module is in.
    pub fn package(&self) -> &ImmutableString {
        &self.package
    }

    /// The module's path in its package.
    pub fn modules(&self) -> &[ImmutableString] {
        &self.modules
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn new(package: &str, modules: &[&str]) -> Self {
        Self {
            package: package.into(),
            modules: modules.iter().copied().map(Into::into).collect(),
        }
    }

    pub fn item_key(&self, name: &str, kind: rawr_runtime::item::Kind) -> rawr_runtime::item::Key {
        rawr_runtime::item::Key::new(
            self.package.clone(),
            self.modules.clone(),
            name.into(),
            kind,
        )
    }

    pub fn type_key(&self, name: &str) -> type_def::Key {
        type_def::Key::new(self.package.clone(), self.modules.clone(), name.into())
    }

    /// Whether code in this module sees an item private to `module`: Rust
    /// lets a module and its descendants see its private items.
    pub fn sees_private(&self, module: &Self) -> bool {
        self.package == module.package && self.modules.starts_with(&module.modules)
    }

    /// The module that declares the crate type `key`.
    pub fn of(key: &type_def::Key) -> Self {
        Self {
            package: key.package().into(),
            modules: key.modules().into(),
        }
    }

    /// Whether code in the module `here` sees an item of the crate type
    /// `key`'s module, a field, declared with `visibility`.
    pub fn type_opens_to(
        key: &type_def::Key,
        visibility: Option<&rawr_runtime::item::Visibility>,
        here: &Self,
    ) -> bool {
        opens(key.package(), key.modules(), visibility, here)
    }

    /// Whether code in the module `here` sees an item this module declares
    /// with `visibility`: [`Self::reach`] without keeping it.
    pub fn opens_to(
        &self,
        visibility: Option<&rawr_runtime::item::Visibility>,
        here: &Self,
    ) -> bool {
        opens(&self.package, &self.modules, visibility, here)
    }

    /// Where an item this module declares with `visibility` is visible.
    pub fn reach(&self, visibility: Option<&rawr_runtime::item::Visibility>) -> Reach {
        let Some(visibility) = visibility else {
            return Reach::Within(self.clone());
        };
        match visibility.scope(&self.modules) {
            Some(modules) => Reach::Within(Self {
                package: self.package.clone(),
                modules,
            }),
            None => Reach::Everywhere,
        }
    }
}

/// Whether code in the module `here` sees an item that the module
/// `modules` of `package` declares with `visibility`.
fn opens(
    package: &str,
    modules: &[ImmutableString],
    visibility: Option<&rawr_runtime::item::Visibility>,
    here: &Namespace,
) -> bool {
    let scope = match visibility {
        None => None,
        Some(visibility) => match visibility.scope(modules) {
            Some(scope) => Some(scope),
            None => return true,
        },
    };
    here.package == package
        && here
            .modules
            .starts_with(scope.as_deref().unwrap_or(modules))
}

/// Where an item is visible, as its `pub` marker or its lack of one says:
/// everywhere, or in one module of its crate and that module's
/// descendants.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Reach {
    Everywhere,
    Within(Namespace),
}

impl Reach {
    /// Whether code in the module `here` sees the item.
    pub fn reaches(&self, here: &Namespace) -> bool {
        match self {
            Self::Everywhere => true,
            Self::Within(module) => here.sees_private(module),
        }
    }

    /// Whether everywhere this reach covers, `other` covers too: a
    /// re-export may reach no further than what it re-exports.
    pub fn within(&self, other: &Self) -> bool {
        match (self, other) {
            (_, Self::Everywhere) => true,
            (Self::Everywhere, Self::Within(_)) => false,
            (Self::Within(module), Self::Within(_)) => other.reaches(module),
        }
    }
}

pub fn named_declaration(
    parsed: &rawr_runtime::item::Parsed,
) -> Option<(
    &rawr_runtime::item::Name,
    Option<type_def::Kind>,
    rawr_runtime::item::Kind,
)> {
    match parsed {
        rawr_runtime::item::Parsed::Module(_)
        | rawr_runtime::item::Parsed::Use(_)
        | rawr_runtime::item::Parsed::Impl(_)
        | rawr_runtime::item::Parsed::Trait(_)
        | rawr_runtime::item::Parsed::TypeAlias(_) => None,
        rawr_runtime::item::Parsed::Struct(item) => Some((
            &item.name,
            Some(type_def::Kind::Struct),
            rawr_runtime::item::Kind::Struct,
        )),
        rawr_runtime::item::Parsed::Enum(item) => Some((
            &item.name,
            Some(type_def::Kind::Enum),
            rawr_runtime::item::Kind::Enum,
        )),
        rawr_runtime::item::Parsed::Function(item) => {
            Some((&item.name, None, rawr_runtime::item::Kind::Function))
        }
    }
}

/// The type aliases `types` names, for the bodies of `source`.
pub fn source_aliases(
    source: program::source::Id,
    types: &BTreeMap<ImmutableString, resolved::Target>,
) -> BTreeMap<(program::source::Id, ImmutableString), resolved::Alias> {
    types
        .iter()
        .filter_map(|(name, target)| match target {
            resolved::Target::Alias(alias) => Some(((source, name.clone()), alias.clone())),
            _ => None,
        })
        .collect()
}

/// A type alias before its target resolves.
pub fn unresolved_alias(alias: &rawr_runtime::item::TypeAlias) -> resolved::Target {
    resolved::Target::Alias(resolved::Alias {
        params: alias
            .generics
            .iter()
            .map(|generic| generic.name.text.clone())
            .collect(),
        target: None,
        defaults: Box::default(),
        lifetimes: Box::default(),
    })
}

/// Resolve the target of each type alias `items` declare, in `types`, which
/// names them. An alias may name another alias declared after it, so the
/// targets resolve until none is left or none more resolves. Returns the
/// first error of an alias that does not resolve.
pub fn resolve_aliases<P: std::borrow::Borrow<rawr_runtime::item::Parsed>>(
    items: &[P],
    types: &mut BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
) -> Option<Error> {
    let mut pending = items
        .iter()
        .filter_map(|parsed| match parsed.borrow() {
            rawr_runtime::item::Parsed::TypeAlias(alias) => Some(alias),
            _ => None,
        })
        .filter(|alias| {
            matches!(
                types.get(&alias.name.text),
                Some(resolved::Target::Alias(resolved::Alias {
                    target: None,
                    ..
                }))
            )
        })
        .collect::<Vec<_>>();
    loop {
        let count = pending.len();
        let mut failed = Vec::new();
        let mut first = None;
        for alias in pending {
            let mut scope = types.clone();
            for generic in alias.generics.iter() {
                scope.insert(generic.name.text.clone(), resolved::Target::Parameter);
            }
            // `type Text<'a, Theme = crate::Theme>`: each default, which
            // may name the parameters before it.
            let defaults = alias
                .generics
                .iter()
                .map(|generic| {
                    generic
                        .default
                        .clone()
                        .map(|default| {
                            type_ref::resolve(
                                default,
                                &scope,
                                host,
                                #[cfg(feature = "rust-import")]
                                None,
                            )
                        })
                        .transpose()
                })
                .collect::<Result<Box<[_]>, _>>();
            match type_ref::resolve(
                alias.target.clone(),
                &scope,
                host,
                #[cfg(feature = "rust-import")]
                None,
            )
            .and_then(|target| Ok((target, defaults?)))
            {
                Ok((target, defaults)) => {
                    let lifetimes = alias_lifetimes(alias, &target);
                    // Its places as they lie from the alias, which every
                    // use expands at its own (D1167.2).
                    if let Some(resolved::Target::Alias(declared)) = types.get_mut(&alias.name.text)
                    {
                        *declared = resolved::Alias {
                            params: std::mem::take(&mut declared.params),
                            target: Some(Box::new(target)),
                            defaults,
                            lifetimes,
                        }
                        .relative_to(alias.span.start());
                    }
                }
                Err(error) => {
                    first.get_or_insert(error);
                    failed.push(alias);
                }
            }
        }
        if failed.is_empty() {
            return None;
        }
        if failed.len() == count {
            return first;
        }
        pending = failed;
    }
}

/// The place among `alias`'s lifetime parameters of the one each lifetime
/// its resolved `target` writes names, in the order its uses expand them
/// (`resolved::Alias::lifetimes`): `0` for the `'a` of `type Key<'a> = &'a
/// str`, which a use's `Key<'b>` writes as `'b`, as rustc reads it.
fn alias_lifetimes(
    alias: &rawr_runtime::item::TypeAlias,
    target: &resolved::Type,
) -> Box<[Option<u8>]> {
    fn named(ty: &rawr_runtime::item::type_ref::Type, found: &mut Vec<(Span, ImmutableString)>) {
        use rawr_runtime::item::type_ref::{Argument, Type};
        match ty {
            Type::Unit(_) => {}
            Type::Tuple { members, .. } => members.iter().for_each(|ty| named(ty, found)),
            Type::Reference {
                lifetime, target, ..
            } => {
                if let Some(lifetime) = lifetime {
                    found.push((lifetime.span, lifetime.name.text.clone()));
                }
                named(target, found);
            }
            Type::Path(path) => {
                for argument in path.segments.iter().flat_map(|segment| &segment.arguments) {
                    match argument {
                        Argument::Type(ty) => named(ty, found),
                        Argument::Lifetime(lifetime) => {
                            found.push((lifetime.span, lifetime.name.text.clone()));
                        }
                    }
                }
            }
        }
    }
    if alias.lifetimes.is_empty() {
        return Box::default();
    }
    let mut written = Vec::new();
    named(&alias.target, &mut written);
    let mut places = Vec::new();
    resolved::each_lifetime(target, &mut |span| {
        let place = written
            .iter()
            .find(|(at, _)| *at == span)
            .and_then(|(_, name)| {
                alias
                    .lifetimes
                    .iter()
                    .position(|declared| declared.text == *name)
            })
            .and_then(|place| u8::try_from(place).ok());
        places.push(place);
    });
    places.into_boxed_slice()
}

fn resolve_imports(
    parsed_items: &[&rawr_runtime::item::Parsed],
    host: &host::Registry,
    local_declarations: &BTreeMap<ImmutableString, Span>,
    outer: &[item::Use],
    types: &mut BTreeMap<ImmutableString, resolved::Target>,
) -> Result<Vec<Option<item::Use>>, Error> {
    let mut occupied = local_declarations.clone();
    // Each name bound in each of Rust's namespaces, which an import of that
    // name in that namespace collides with, and whether an import bound it:
    // two imports are rustc's E0252. This file's own items are kept by name
    // alone, so each holds both.
    let mut bound = local_declarations
        .iter()
        .flat_map(|(name, span)| {
            item::Namespace::Both
                .sides()
                .iter()
                .map(move |side| ((name.clone(), *side), (*span, None)))
        })
        .collect::<BTreeMap<_, _>>();
    let mut uses = vec![None; parsed_items.len()];
    // A glob binds no name an explicit `use` binds, wherever that `use` is.
    let explicit = parsed_items
        .iter()
        .filter_map(|parsed| match parsed {
            rawr_runtime::item::Parsed::Use(parsed)
                if !matches!(parsed.tree, rawr_runtime::item::UseTree::Glob { .. }) =>
            {
                Some(parsed.bindings())
            }
            _ => None,
        })
        .flatten()
        .map(|(name, _)| name.text)
        .collect::<std::collections::BTreeSet<_>>();
    // A `use` may start at a module another `use` imported, as Rust allows:
    // after `use iced::keyboard;`, `use keyboard::key;` names
    // `iced::keyboard::key`. One of an enclosing scope counts, the
    // innermost first.
    let mut modules = BTreeMap::<ImmutableString, ImmutableString>::new();
    for binding in outer.iter().flat_map(|used| used.bindings.iter()) {
        if matches!(host.entry(&binding.qualified), Some(host::Entry::Module)) {
            modules
                .entry(binding.name.text.clone())
                .or_insert_with(|| binding.qualified.clone());
        }
    }
    // What each of this file's `use`s binds, which a later `use` may start
    // at: `use Ordering::*;` after `use std::cmp::Ordering;`.
    let mut used = BTreeMap::<ImmutableString, String>::new();
    for parsed in parsed_items {
        let rawr_runtime::item::Parsed::Use(parsed) = parsed else {
            continue;
        };
        for (name, path) in parsed.bindings() {
            used.insert(name.text.clone(), path.join("::"));
            let qualified = host.canonical_str(&std_reexport(&path.join("::"), host));
            if matches!(host.entry(&qualified), Some(host::Entry::Module)) {
                modules.insert(name.text, qualified);
            }
        }
    }
    // This file's enums, whose variants `use Shape::Circle;` and
    // `use Shape::*;` import.
    let enums = parsed_items
        .iter()
        .filter_map(|parsed| match parsed {
            rawr_runtime::item::Parsed::Enum(declared) => match types.get(&declared.name.text) {
                Some(resolved::Target::Script {
                    definition,
                    identity,
                }) => Some((
                    declared.name.text.clone(),
                    (
                        *definition,
                        identity.clone(),
                        declared
                            .variants
                            .iter()
                            .map(|variant| variant.name.text.clone())
                            .collect::<Vec<_>>(),
                    ),
                )),
                _ => None,
            },
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    // The variants an enum path names, as `Shape`, `self::Shape` or
    // `std::cmp::Ordering`.
    let enum_variants = |prefix: &[ImmutableString]| -> Option<Vec<ImmutableString>> {
        let prefix = match prefix {
            [this, rest @ ..] if this == "self" => rest,
            _ => prefix,
        };
        if let [name] = prefix
            && let Some((_, _, variants)) = enums.get(name)
        {
            return Some(variants.clone());
        }
        let prefix = match prefix {
            [first, rest @ ..] if let Some(path) = used.get(first) => {
                std::iter::once(path.as_str())
                    .chain(rest.iter().map(ImmutableString::as_str))
                    .collect::<Vec<_>>()
                    .join("::")
            }
            _ => prefix.join("::"),
        };
        std_ordering(&prefix).then(|| {
            ORDERING_VARIANTS
                .iter()
                .map(|name| ImmutableString::from(*name))
                .collect()
        })
    };
    let variant_import = |path: &[ImmutableString]| -> Option<item::Import> {
        let (last, prefix) = path.split_last()?;
        if !enum_variants(prefix)?.contains(last) {
            return None;
        }
        let prefix = match prefix {
            [this, rest @ ..] if this == "self" => rest,
            _ => prefix,
        };
        Some(match prefix {
            [name] if let Some((definition, identity, _)) = enums.get(name) => {
                item::Import::Variant {
                    definition: *definition,
                    identity: identity.clone(),
                }
            }
            _ => item::Import::OrderingVariant,
        })
    };
    let through_module = |path: ImmutableString| -> ImmutableString {
        if host.entry(&std_reexport(&path, host)).is_some() {
            return path;
        }
        match path.split_once("::") {
            Some((first, rest)) => match modules.get(first) {
                Some(module) => format!("{module}::{rest}").into(),
                None => path,
            },
            None => path,
        }
    };

    for (index, parsed) in parsed_items.iter().enumerate() {
        let rawr_runtime::item::Parsed::Use(parsed) = parsed else {
            continue;
        };
        let mut bindings = Vec::new();

        let mut globbed = Vec::new();
        if let rawr_runtime::item::UseTree::Glob { prefix, span } = &parsed.tree {
            let module = parsed_path(prefix);
            let segments = prefix
                .segments
                .iter()
                .map(|segment| segment.name.text.clone())
                .collect::<Vec<_>>();
            let names = enum_variants(&segments)
                .or_else(|| std_path::glob(&module))
                .unwrap_or_default();
            for name in names {
                if !occupied.contains_key(&name) && !explicit.contains(&name) {
                    globbed.push((
                        rawr_runtime::item::Name {
                            span: *span,
                            text: name.clone(),
                        },
                        format!("{module}::{name}"),
                    ));
                }
            }
        }
        if let rawr_runtime::item::UseTree::Glob { prefix, span } = &parsed.tree
            && globbed.is_empty()
        {
            return Err(Error::InvalidImport {
                path: parsed_path(prefix),
                reason: "glob imports are supported for Rust modules in a package".into(),
                reference: *span,
                declaration: None,
            });
        }
        // `use ::image::ColorType;` names the crate `image`, never a name
        // of this program or one another `use` brought in.
        let global = parsed.global();
        if global
            && let Some(first) = parsed
                .bindings()
                .first()
                .and_then(|(_, path)| path.first().cloned())
            && (matches!(first.as_str(), "crate" | "self" | "super" | "Self")
                || local_declarations.contains_key(&first))
        {
            return Err(not_a_crate(&first, prefix_span(&parsed.tree)));
        }
        let through_module = |path: ImmutableString| {
            if global {
                path
            } else {
                through_module(path)
            }
        };
        if let rawr_runtime::item::UseTree::Group { prefix, .. } = &parsed.tree {
            let prefix = through_module(parsed_path(prefix));
            match host.entry(&std_reexport(&prefix, host)) {
                None if std_path::import_prefix(&prefix, prefix_span(&parsed.tree))?.is_some() => {}
                Some(host::Entry::Module | host::Entry::ModuleItem(_) | host::Entry::Type(_)) => {}
                Some(
                    host::Entry::Item(_) | host::Entry::Builtin(_) | host::Entry::TypeAlias(_),
                ) => {
                    return Err(Error::InvalidImport {
                        path: prefix,
                        reason: "import groups require a module or type namespace".into(),
                        reference: prefix_span(&parsed.tree),
                        declaration: None,
                    });
                }
                None => {
                    return Err(Error::UnknownImport {
                        path: prefix,
                        reference: prefix_span(&parsed.tree),
                        missing: Unresolved::Path,
                    });
                }
            }
        }
        // The members that name nothing, which rustc reports in one error.
        let mut unresolved: Option<Error> = None;
        for (name, path) in parsed.bindings() {
            if let Some(target) = variant_import(&path) {
                bindings.push(item::Binding {
                    name,
                    qualified: path.join("::").into(),
                    target,
                });
                continue;
            }
            let qualified = through_module(path.join("::").into());
            let module_only = parsed.binds_module_only(&name);
            let mut binding = match resolve_import_binding(name, qualified, host) {
                Ok(binding) => binding,
                Err(error) => match whole_import(error, &parsed.tree) {
                    error @ Error::UnknownImport { .. } => {
                        unresolved = Some(match unresolved.take() {
                            Some(first) => first.with_unknown_import(error),
                            None => error,
                        });
                        continue;
                    }
                    error => return Err(error),
                },
            };
            if module_only && matches!(binding.target, item::Import::ModuleItem { .. }) {
                binding.target = item::Import::Module;
            }
            bindings.push(binding);
        }
        if let Some(error) = unresolved {
            return Err(error);
        }
        for (name, qualified) in globbed {
            let path = qualified
                .split("::")
                .map(ImmutableString::from)
                .collect::<Vec<_>>();
            if let Some(target) = variant_import(&path) {
                bindings.push(item::Binding {
                    name,
                    qualified: qualified.into(),
                    target,
                });
                continue;
            }
            bindings.push(resolve_import_binding(name, qualified.into(), host)?);
        }

        for binding in &bindings {
            occupied.insert(binding.name.text.clone(), binding.name.span);
            let import = |side| Import {
                written: parsed.written(&binding.name),
                rename: parsed.rename(&binding.name),
                kind: binding.target.kind(side, &binding.qualified),
            };
            let previous = binding.target.namespace().sides().iter().find_map(|side| {
                let previous = bound.insert(
                    (binding.name.text.clone(), *side),
                    (binding.name.span, Some(import(*side))),
                );
                previous.map(|previous| (*side, previous))
            });
            if let Some((side, previous)) = previous {
                return Err(Error::duplicate(
                    binding.name.text.clone(),
                    side.noun(),
                    import(side),
                    previous,
                    true,
                ));
            }
            if let item::Import::Type { definition, owner } = &binding.target {
                types.insert(
                    binding.name.text.clone(),
                    resolved::Target::Host {
                        definition: definition.clone(),
                        owner: owner.clone(),
                    },
                );
            }
            // A std type imported under another name, as iced's `Never` is
            // std's `Infallible`, names Rawr's type for that std path.
            if matches!(binding.target, item::Import::Module)
                && let Some(builtin) = renamed_std_type(&binding.qualified, &binding.name.text)
            {
                types.insert(
                    binding.name.text.clone(),
                    resolved::Target::Alias(resolved::Alias::builtin(builtin, binding.name.span)),
                );
            }
            // `use std::rc::Weak` names rawr's `Weak<T>`, and
            // `std::sync::Weak` its `SyncWeak<T>`.
            if matches!(binding.target, item::Import::Module)
                && let Some(weak) = rawr_runtime::std_value::counted::std_weak(&binding.qualified)
            {
                types.insert(
                    binding.name.text.clone(),
                    resolved::Target::Alias(resolved::Alias::generic_builtin(
                        weak,
                        binding.name.span,
                    )),
                );
            }
            // A std type names its std path, which a path through it
            // resolves by, unless it names one of Rawr's types above.
            if matches!(binding.target, item::Import::Module)
                && !types.contains_key(&binding.name.text)
                && let Some(path) = std_path::bound_type(&binding.qualified)
            {
                types.insert(binding.name.text.clone(), resolved::Target::Std(path));
            }
            if matches!(binding.target, item::Import::Alias) {
                match host.entry(&binding.qualified) {
                    Some(host::Entry::Builtin(builtin)) => {
                        types.insert(
                            binding.name.text.clone(),
                            resolved::Target::Alias(resolved::Alias::builtin(
                                builtin,
                                binding.name.span,
                            )),
                        );
                    }
                    // A crate's type alias, as `use iced::Result;`.
                    Some(host::Entry::TypeAlias(alias)) => {
                        if let Some(alias) = type_ref::host_alias(alias, host, binding.name.span) {
                            types.insert(binding.name.text.clone(), resolved::Target::Alias(alias));
                        }
                    }
                    _ => {}
                }
            }
        }

        uses[index] = Some(item::Use {
            header: parsed.header.clone(),
            bindings: bindings.into_boxed_slice(),
            traits: Box::default(),
            span: parsed.span,
        });
    }

    Ok(uses)
}

/// Header types named through an imported host module, as Rust allows:
/// after `use iced::widget::button;`, `button::Status` is a type path.
pub fn module_header_types<P: std::borrow::Borrow<rawr_runtime::item::Parsed>>(
    parsed_items: &[P],
    uses: &[Option<item::Use>],
    host: &host::Registry,
    types: &mut BTreeMap<ImmutableString, resolved::Target>,
) {
    let mut paths = Vec::new();
    for parsed in parsed_items {
        signature_path::collect_item_type_paths(parsed.borrow(), &mut paths);
    }
    for path in paths {
        let [first, ..] = &*path.segments else {
            continue;
        };
        let name = parsed_path(path);
        if path.segments.len() < 2 || path.global || types.contains_key(&name) {
            continue;
        }
        let Some(binding) = uses
            .iter()
            .flatten()
            .flat_map(|used| used.bindings.iter())
            .find(|binding| {
                binding.name.text == first.name.text
                    && matches!(
                        binding.target,
                        item::Import::Module | item::Import::ModuleItem { .. }
                    )
            })
        else {
            continue;
        };
        let qualified = format!("{}{}", binding.qualified, &name[first.name.text.len()..]);
        match host.entry(&qualified) {
            Some(host::Entry::Type(definition)) => {
                types.insert(
                    name,
                    resolved::Target::Host {
                        definition: definition.clone(),
                        owner: host.type_owner(&qualified).cloned(),
                    },
                );
            }
            Some(host::Entry::Builtin(builtin)) => {
                types.insert(
                    name,
                    resolved::Target::Alias(resolved::Alias::builtin(builtin, path.span)),
                );
            }
            Some(host::Entry::TypeAlias(alias)) => {
                if let Some(alias) = type_ref::host_alias(alias, host, path.span) {
                    types.insert(name, resolved::Target::Alias(alias));
                }
            }
            _ => {}
        }
    }
}

fn resolve_import_binding(
    name: rawr_runtime::item::Name,
    qualified: ImmutableString,
    host: &host::Registry,
) -> Result<item::Binding, Error> {
    // A facade re-export binds the path it names: `iced::event::Event` is
    // `iced::Event`.
    let qualified = host.canonical_str(&std_reexport(&qualified, host));
    let target = match host.entry(&qualified) {
        Some(host::Entry::Module) => item::Import::Module,
        Some(host::Entry::ModuleItem(definitions)) => item::Import::ModuleItem {
            definitions: definitions.into(),
            owner: host.item_owner(&qualified).cloned(),
        },
        Some(host::Entry::Type(definition)) => item::Import::Type {
            definition: definition.clone(),
            owner: host.type_owner(&qualified).cloned(),
        },
        Some(host::Entry::Item(definitions)) => item::Import::Item {
            definitions: definitions.into(),
            owner: host.item_owner(&qualified).cloned(),
        },
        // A facade's alias of a builtin, as iced's `markdown::Uri`, or a
        // crate's type alias, as `iced::Result`.
        Some(host::Entry::Builtin(_) | host::Entry::TypeAlias(_)) => item::Import::Alias,
        // A variant of a crate's enum, as `use iced::Alignment::Center;` or
        // the re-exported `use iced::Center;`.
        None if let Some(owner) = host.enum_variant(&qualified) => {
            item::Import::HostVariant { owner }
        }
        // A crate's derive macro, as `use serde::Deserialize;`.
        None if host.derive_macro(&qualified) => item::Import::Derive,
        // `use tokio::join;`, a macro Rawr expands.
        None if tokio_macro(&qualified, host).is_some()
            || qualified.contains("::") && hasher_alias(&qualified).is_some() =>
        {
            item::Import::Module
        }
        // A path into std, which its uses name: `use std::fmt;` for
        // hand-written `Debug` and `Display` impls.
        None if std_path::import(&qualified, name.span)?.is_some() => item::Import::Module,
        None => {
            return Err(Error::UnknownImport {
                path: qualified,
                reference: name.span,
                missing: Unresolved::Path,
            });
        }
    };
    Ok(item::Binding {
        name,
        qualified,
        target,
    })
}

/// The path `qualified` resolves at through a re-export: the std path an
/// imported crate's re-export of a std item names (`iced::time::Duration`
/// is `std::time::Duration`), or the std facade's own item for a std item
/// it declares (`rawr_std::io` for `std::io`).
pub fn std_reexport(qualified: &str, host: &host::Registry) -> ImmutableString {
    if host.entry(qualified).is_some() {
        return qualified.into();
    }
    // A crate's re-export of a std item is that item: `iced::time::Duration`
    // is `std::time::Duration`.
    if let Some(std) = host.std_alias(qualified) {
        return core_future_item(&std, host).unwrap_or(std);
    }
    if let Some(rest) = qualified.strip_prefix("std::") {
        let reexported = format!("{}::{rest}", rawr_runtime::std_facade::ROOT);
        if host.entry(&reexported).is_some() {
            return reexported.into();
        }
        // A member of a type the facade holds as another's own, as
        // `std::path::Path::new` is `PathBuf`'s: `path::Path` stands for
        // `path::PathBuf`, which declares both types' functions.
        if let Some((owner, member)) = reexported.rsplit_once("::")
            && let Some(host::Entry::Type(definition)) = host.entry(owner)
            && definition.path() != owner
        {
            let held = format!("{}::{member}", definition.path());
            if host.entry(&held).is_some() {
                return held.into();
            }
        }
    }
    core_future_item(qualified, host).unwrap_or_else(|| qualified.into())
}

/// The core future's item for the std path `qualified`, by its definition:
/// a std item it runs, as `std::task::Poll` or `core::future::poll_fn`
/// (`future::facade::STD`), or a member of one of its types, as
/// `std::task::Context::from_waker`.
fn core_future_item(qualified: &str, host: &host::Registry) -> Option<ImmutableString> {
    if !rawr_runtime::std_table::is_root(qualified.split("::").next().unwrap_or_default()) {
        return None;
    }
    let item = |path: &str| {
        let std = rawr_runtime::std_table::any(path)?;
        rawr_runtime::future::facade::STD
            .iter()
            .find(|(definition, _)| *definition == std.definition)
            .map(|(_, item)| *item)
            .filter(|item| host.entry(item).is_some())
    };
    if let Some(found) = item(qualified) {
        return Some(found.into());
    }
    let (owner, member) = qualified.rsplit_once("::")?;
    let member = format!("{}::{member}", item(owner)?);
    host.entry(&member).is_some().then(|| member.into())
}

/// The macro `path` names when it is tokio's or the futures crate's
/// `join` or `try_join`, which Rawr expands itself.
pub fn tokio_macro(path: &str, host: &host::Registry) -> Option<&'static str> {
    // A program whose futures are the core's (D513.5): the runtime's own
    // `join!` expands with private items, so Rawr writes it over
    // `rawr_runtime::future`'s combinators, for tokio's and the futures crate's.
    let name = path
        .strip_prefix("tokio::")
        .or_else(|| path.strip_prefix("futures::"))
        .or_else(|| path.strip_prefix("futures::future::"))?;
    let name = ["join", "try_join"]
        .into_iter()
        .find(|macro_name| *macro_name == name)?;
    core_futures(host).then_some(name)
}

/// std's `task::ready!`, by its definition.
pub const STD_READY: &str = "core::task::ready::ready";

/// `new` or `new_unchecked` of `std::pin::Pin` as a path is written in
/// full: a `Pin` is the pointer it pins at runtime, as rawr's values don't
/// move once a reference reaches them.
pub fn std_pin_constructor(path: &str) -> Option<&'static str> {
    let member = path
        .strip_prefix("std::pin::Pin::")
        .or_else(|| path.strip_prefix("core::pin::Pin::"))?;
    ["new", "new_unchecked"]
        .into_iter()
        .find(|name| *name == member)
}

/// Whether a type path names `std::pin::Pin`, which a type is the pointer
/// it pins as.
pub fn std_pin(path: &str) -> bool {
    matches!(path, "std::pin::Pin" | "core::pin::Pin")
}

/// Whether async code in this program gives the core's
/// `rawr_runtime::future::Future`: its facade is installed.
pub fn core_futures(host: &host::Registry) -> bool {
    host.type_(rawr_runtime::future::facade::FUTURE).is_some()
}

/// The std spelling helpers below each read a whole std path, as the scope
/// makes it: a name a `use` binds is its std path by then
/// (`type_ref::through_scope` in item headers, `Parser::std_named` in
/// bodies), and a bare or partial path nothing binds names no std item, as
/// in rustc.
///
/// `std::ops::Range` and its kin (`RangeInclusive`, `RangeFrom`, `RangeTo`,
/// `RangeToInclusive`, `RangeFull`), each its own type, as in Rust.
pub fn std_range(path: &str) -> Option<&'static str> {
    let name = path
        .strip_prefix("std::ops::")
        .or_else(|| path.strip_prefix("core::ops::"))?;
    match name {
        "RangeInclusive" => Some("RangeInclusive"),
        "Range" => Some("Range"),
        "RangeFrom" => Some("RangeFrom"),
        "RangeTo" => Some("RangeTo"),
        "RangeToInclusive" => Some("RangeToInclusive"),
        "RangeFull" => Some("RangeFull"),
        _ => None,
    }
}

/// `std::f64::consts::PI` and kin as a path is written (`f32::consts::TAU`,
/// `core::f64::consts::E`): its value, as an `f64`, and whether it is an
/// `f32`'s.
pub fn float_constant(path: &str) -> Option<(f64, bool)> {
    let rest = path
        .strip_prefix("std::")
        .or_else(|| path.strip_prefix("core::"))
        .unwrap_or(path);
    let (kind, name) = rest.split_once("::consts::")?;
    macro_rules! constants {
        ($($name:ident),*) => {
            match (kind, name) {
                $(("f64", stringify!($name)) => Some((std::f64::consts::$name, false)),)*
                $(("f32", stringify!($name)) => Some((f64::from(std::f32::consts::$name), true)),)*
                _ => None,
            }
        };
    }
    constants!(
        PI,
        TAU,
        E,
        SQRT_2,
        FRAC_1_SQRT_2,
        LN_2,
        LN_10,
        LOG2_E,
        LOG10_E,
        LOG2_10,
        LOG10_2,
        FRAC_PI_2,
        FRAC_PI_3,
        FRAC_PI_4,
        FRAC_PI_6,
        FRAC_PI_8,
        FRAC_1_PI,
        FRAC_2_PI,
        FRAC_2_SQRT_PI
    )
}

/// `std::cmp::Reverse` (`std_range` says how the path is whole).
pub fn std_reverse(path: &str) -> bool {
    matches!(path, "std::cmp::Reverse" | "core::cmp::Reverse")
}

/// `std::collections::HashMap` and its kin, or a crate's alias of one
/// (`hasher_alias`): the collection's name.
pub fn std_collection(path: &str) -> Option<&'static str> {
    if let Some(collection) = hasher_alias(path) {
        return Some(collection);
    }
    let name = path
        .strip_prefix("std::collections::")
        .or_else(|| path.strip_prefix("alloc::collections::"))?;
    ["HashMap", "HashSet", "BTreeMap", "BTreeSet"]
        .into_iter()
        .find(|collection| *collection == name)
}

/// A crate's alias of std's `HashMap` or `HashSet` with its own hasher:
/// `rustc_hash::FxHashMap<K, V>` is `HashMap<K, V, FxBuildHasher>`. Rawr
/// reads it as its own map, whose hasher it does not expose; `cargo
/// build` compiles the crate's. The bare name, as `use` binds it, or the
/// full path; the std collection's name.
pub fn hasher_alias(path: &str) -> Option<&'static str> {
    const ALIASES: [(&str, &str); 2] = [("FxHashMap", "HashMap"), ("FxHashSet", "HashSet")];
    let name = ["rustc_hash::", "fxhash::"]
        .into_iter()
        .find_map(|krate| path.strip_prefix(krate))
        .unwrap_or(path);
    ALIASES
        .into_iter()
        .find_map(|(alias, collection)| (alias == name).then_some(collection))
}

/// `std::fmt::Arguments`, what `format_args!` makes.
pub fn std_arguments(path: &str) -> bool {
    matches!(
        path,
        "std::fmt::Arguments" | "core::fmt::Arguments" | "alloc::fmt::Arguments"
    )
}

/// `std::num::ParseIntError` and the other errors of `str::parse`, by
/// their std paths: the error's name.
pub fn std_parse_error(path: &str) -> Option<&'static str> {
    let name = path
        .strip_prefix("std::")
        .or_else(|| path.strip_prefix("core::"))
        .or_else(|| path.strip_prefix("alloc::"))?;
    let (module, name) = name.rsplit_once("::")?;
    let (expected, error) = match name {
        "ParseIntError" => ("num", "ParseIntError"),
        "ParseFloatError" => ("num", "ParseFloatError"),
        "ParseBoolError" => ("str", "ParseBoolError"),
        "ParseCharError" => ("char", "ParseCharError"),
        "FromUtf8Error" => ("string", "FromUtf8Error"),
        "TryFromIntError" => ("num", "TryFromIntError"),
        _ => return None,
    };
    (module == expected).then_some(error)
}

/// The std path the spelling helpers read (`std_range` and kin) for the
/// std type Rawr's name `spelling` stands for (`std_path::spelling`), as
/// `std::collections::HashMap` for `HashMap`: a std path written through
/// another module, as `std::collections::hash_map::HashMap`, reads as it.
pub fn std_canonical(spelling: &str) -> Option<&'static str> {
    Some(match spelling {
        "HashMap" => "std::collections::HashMap",
        "HashSet" => "std::collections::HashSet",
        "BTreeMap" => "std::collections::BTreeMap",
        "BTreeSet" => "std::collections::BTreeSet",
        "VecDeque" => "std::collections::VecDeque",
        "Reverse" => "std::cmp::Reverse",
        "Ordering" => "std::cmp::Ordering",
        "RefCell" => "std::cell::RefCell",
        "Cell" => "std::cell::Cell",
        "Rc" => "std::rc::Rc",
        "Arc" => "std::sync::Arc",
        "RangeInclusive" => "std::ops::RangeInclusive",
        "Range" => "std::ops::Range",
        "RangeFrom" => "std::ops::RangeFrom",
        "RangeTo" => "std::ops::RangeTo",
        "RangeToInclusive" => "std::ops::RangeToInclusive",
        "RangeFull" => "std::ops::RangeFull",
        "PhantomData" => "std::marker::PhantomData",
        "Duration" => "std::time::Duration",
        "Instant" => "std::time::Instant",
        "ParseIntError" => "std::num::ParseIntError",
        "ParseFloatError" => "std::num::ParseFloatError",
        "TryFromIntError" => "std::num::TryFromIntError",
        "ParseBoolError" => "std::str::ParseBoolError",
        "ParseCharError" => "std::char::ParseCharError",
        "FromUtf8Error" => "std::string::FromUtf8Error",
        _ => return None,
    })
}

/// The Rawr type the std type path `qualified` names when a `use` binds
/// it as `name`, another name than its own, as `Span` is std's
/// `time::Duration`. std's alias of `!` is `!` by any name, as iced's
/// `Never` and std's own `convert::Infallible` are.
pub fn renamed_std_type(qualified: &str, name: &str) -> Option<&'static str> {
    let path = qualified
        .strip_prefix("std::")
        .or_else(|| qualified.strip_prefix("core::"))?;
    let ty = std_parse_error(qualified)
        .or_else(|| std_time(qualified))
        .or_else(|| std_never(qualified).then_some(rawr_runtime::item::type_ref::NEVER_TYPE))?;
    (path.contains("::") && ty != name).then_some(ty)
}

/// Whether the std path `path` is std's alias of `!`, as
/// `std::convert::Infallible` is.
pub fn std_never(path: &str) -> bool {
    rawr_runtime::std_table::aliased(path) == Some(rawr_runtime::item::type_ref::NEVER_TYPE)
}

/// `std::time::Duration` and `Instant`: the type's name.
pub fn std_time(path: &str) -> Option<&'static str> {
    let name = path
        .strip_prefix("std::time::")
        .or_else(|| path.strip_prefix("core::time::"))?;
    ["Duration", "Instant"]
        .into_iter()
        .find(|time| *time == name)
}

/// `std::collections::VecDeque`.
pub fn std_vec_deque(path: &str) -> bool {
    matches!(
        path,
        "std::collections::VecDeque" | "alloc::collections::VecDeque"
    )
}

/// `std::cell::Cell`.
pub fn std_plain_cell(path: &str) -> bool {
    matches!(path, "std::cell::Cell" | "core::cell::Cell")
}

/// `std::cell::RefCell`.
pub fn std_cell(path: &str) -> bool {
    matches!(path, "std::cell::RefCell" | "core::cell::RefCell")
}

/// `std::rc::Rc` or `std::sync::Arc`: the pointer's name.
pub fn std_pointer(path: &str) -> Option<&'static str> {
    match path {
        "std::rc::Rc" | "alloc::rc::Rc" => Some("Rc"),
        "std::sync::Arc" | "alloc::sync::Arc" => Some("Arc"),
        _ => None,
    }
}

/// Rawr's builtin name for `std::sync::mpsc::SyncSender`.
pub const MPSC_SYNC_SENDER: &str = "MpscSyncSender";

/// Rawr's builtin name for the std thread type the std path `path` names:
/// `Mutex`, `JoinHandle`, `ScopedJoinHandle`, `PoisonError`, or a `Sender`,
/// `SyncSender` or `Receiver` of `std::sync::mpsc`.
pub fn std_thread_type(path: &str) -> Option<&'static str> {
    match path {
        "std::sync::Mutex" => Some("Mutex"),
        "std::thread::JoinHandle" => Some("JoinHandle"),
        "std::sync::mpsc::Sender" => Some(resolved::MPSC_SENDER),
        "std::sync::mpsc::Receiver" => Some(resolved::MPSC_RECEIVER),
        "std::sync::mpsc::SyncSender" => Some(MPSC_SYNC_SENDER),
        "std::thread::ScopedJoinHandle" => Some("ScopedJoinHandle"),
        "std::thread::LocalKey" => Some("LocalKey"),
        "std::sync::PoisonError" => Some("PoisonError"),
        _ => None,
    }
}

/// `std::marker::PhantomData`.
pub fn std_phantom(path: &str) -> bool {
    matches!(
        path,
        "std::marker::PhantomData" | "core::marker::PhantomData"
    )
}

/// The variants of `std::cmp::Ordering`, which `use` may import by name.
pub const ORDERING_VARIANTS: [&str; 3] = ["Less", "Equal", "Greater"];

/// `std::cmp::Ordering`.
pub fn std_ordering(path: &str) -> bool {
    matches!(path, "std::cmp::Ordering" | "core::cmp::Ordering")
}

/// A path that starts with `::` names an outside crate, as in Rust (E0433):
/// `first` is a name of this program instead.
pub fn not_a_crate(first: &str, reference: Span) -> Error {
    Error::InvalidImport {
        path: format!("::{first}").into(),
        reason: format!(
            "a path that starts with `::` names an outside crate, and `{first}` is not one"
        )
        .into(),
        reference,
        declaration: None,
    }
}

fn parsed_path(path: &rawr_runtime::item::type_ref::Path) -> ImmutableString {
    path.segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::")
        .into()
}

pub fn prefix_span(tree: &rawr_runtime::item::UseTree) -> Span {
    match tree {
        rawr_runtime::item::UseTree::Group { prefix, .. }
        | rawr_runtime::item::UseTree::Glob { prefix, .. } => prefix.span,
        rawr_runtime::item::UseTree::Path(path, _) => path.span,
    }
}

/// `error`, an unresolved import of `tree` at the name the import binds,
/// as rustc's E0432 marks it. An item its module lacks marks the whole
/// import, from its first segment through its `as` name (a group's member
/// alone), labeled at its last segment; a module that is missing on the
/// way is marked at its own segment.
pub fn whole_import(error: Error, tree: &rawr_runtime::item::UseTree) -> Error {
    use rawr_runtime::item::UseTree;
    let Error::UnknownImport {
        path,
        reference,
        missing,
    } = error
    else {
        return error;
    };
    let bound = |last: &rawr_runtime::item::Name, alias: &Option<rawr_runtime::item::Name>| {
        alias.as_ref().map_or(last.span, |alias| alias.span)
    };
    // The import's written segments, and where its leaf starts: a path's
    // first segment as the source writes it, a group member's own name. A
    // path a group's member goes on with starts at the member.
    let leaf = match tree {
        UseTree::Path(written, alias) => written
            .segments
            .last()
            .filter(|last| bound(&last.name, alias) == reference)
            .map(|_| {
                let names: Vec<_> = written
                    .segments
                    .iter()
                    .map(|segment| &segment.name)
                    .collect();
                let start = names
                    .iter()
                    .position(|name| name.span.start() >= written.span.start())
                    .unwrap_or(0);
                (names, start)
            }),
        UseTree::Group {
            prefix, members, ..
        } => members
            .iter()
            .find(|member| bound(&member.name, &member.alias) == reference)
            .map(|member| {
                let names: Vec<_> = prefix
                    .segments
                    .iter()
                    .map(|segment| &segment.name)
                    .chain([&member.name])
                    .collect();
                let start = names.len() - 1;
                (names, start)
            }),
        UseTree::Glob { .. } => None,
    };
    let Some((names, start)) = leaf else {
        return Error::UnknownImport {
            path,
            reference,
            missing,
        };
    };
    let (reference, missing) = match missing {
        Unresolved::Item { module, .. } => (
            Span::new(names[start].span.start(), reference.end()),
            Unresolved::Item {
                module,
                segment: names[names.len() - 1].span,
            },
        ),
        Unresolved::Module(module) => {
            // The missing module is the last segment of the error's path.
            let segments = path.split("::").collect::<Vec<_>>();
            let at = names
                .get(segments.len() - 1)
                .filter(|name| segments.last() == Some(&name.text.as_str()))
                .map_or(reference, |name| name.span);
            (at, Unresolved::Module(module))
        }
        missing => (reference, missing),
    };
    // A group's `self` imports its prefix, a module: one std doesn't have
    // is missing on the way, at its own segment.
    let (reference, missing) = match missing {
        Unresolved::Item { module, .. } if names[names.len() - 1].text == "self" => {
            let segments = path.split("::").count();
            let at = names.get(segments - 1).map_or(reference, |name| name.span);
            (at, Unresolved::Module(module))
        }
        missing => (reference, missing),
    };
    Error::UnknownImport {
        path,
        reference,
        missing,
    }
}

pub fn resolve_item(
    id: rawr_runtime::item::Id,
    source: program::source::Id,
    key: Option<rawr_runtime::item::Key>,
    resolved_use: Option<item::Use>,
    parsed: rawr_runtime::item::Parsed,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<item::Shell, Error> {
    let span = parsed.span();
    let facades = facade_traits(&parsed, types, host);
    let kind = match parsed {
        rawr_runtime::item::Parsed::TypeAlias(alias) => {
            return Err(Error::UnsupportedNominalSyntax {
                construct: crate::Unsupported::said(
                    "a type alias read as an item is not supported: its target is resolved \
                     with the module's types",
                ),
                source: alias.span,
            });
        }
        rawr_runtime::item::Parsed::Module(module) => {
            return Err(Error::UnsupportedNominalSyntax {
                construct: "file modules require project/package compilation".into(),
                source: module.span,
            });
        }
        rawr_runtime::item::Parsed::Use(_) => item::Kind::Use(
            resolved_use.expect("predeclared use items retain their resolved bindings"),
        ),
        rawr_runtime::item::Parsed::Struct(mut parsed) => {
            let own = own_type(&parsed.name, &parsed.generics, &parsed.lifetimes);
            for field in parsed.fields.iter_mut() {
                own_self(&mut field.ty, &own);
            }
            let (definition, key) = declared_type(&parsed.name, types);
            let (scope, generics, where_bounds) = bounded_scope(
                parsed.generics,
                parsed.where_bounds,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            let types = scope.as_ref().unwrap_or(types);
            let regions = item::TypeRegions::of(
                &parsed.lifetimes,
                parsed.fields.iter().map(|field| &field.ty),
            );
            let mut fields = Vec::with_capacity(parsed.fields.len());
            let mut names = BTreeMap::new();
            let mut unnamed = Vec::new();

            for field in parsed.fields.into_vec() {
                if let Some(previous_declaration) =
                    names.insert(field.name.text.clone(), field.name.span)
                {
                    return Err(Error::DuplicateMember {
                        owner: parsed.name.text.clone(),
                        member: field.name.text.clone(),
                        declaration: field.name.span,
                        previous_declaration,
                    });
                }
                missing_lifetime(&field.ty)?;
                unnamed_lifetimes(&field.ty, types, &mut unnamed);
                let shared_str = matches!(
                    &field.ty,
                    rawr_runtime::item::type_ref::Type::Reference { mutable: false, target, .. }
                        if matches!(&**target, rawr_runtime::item::type_ref::Type::Path(path)
                            if path.segments.len() == 1 && path.segments[0].name.text == "str")
                );
                fields.push(item::Field {
                    shared_str,
                    name: field.name,
                    ty: type_ref::resolve(
                        field.ty,
                        types,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )?,
                    span: field.span,
                    attributes: field.attributes,
                    visibility: field.visibility,
                });
            }

            item::Kind::Struct(item::Struct {
                header: parsed.header,
                definition,
                key,
                name: parsed.name,
                generics,
                where_bounds,
                lifetimes: parsed.lifetimes.params.len(),
                regions,
                unnamed: unnamed.into_boxed_slice(),
                fields: fields.into_boxed_slice(),
                form: parsed.form,
            })
        }
        rawr_runtime::item::Parsed::Enum(mut parsed) => {
            let own = own_type(&parsed.name, &parsed.generics, &parsed.lifetimes);
            for variant in parsed.variants.iter_mut() {
                for ty in variant.payload.iter_mut() {
                    own_self(ty, &own);
                }
            }
            let (definition, key) = declared_type(&parsed.name, types);
            let (scope, generics, where_bounds) = bounded_scope(
                parsed.generics,
                parsed.where_bounds,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            let types = scope.as_ref().unwrap_or(types);
            let regions = item::TypeRegions::of(
                &parsed.lifetimes,
                parsed
                    .variants
                    .iter()
                    .flat_map(|variant| variant.payload.iter()),
            );
            let mut variants = Vec::with_capacity(parsed.variants.len());
            let mut names = BTreeMap::new();
            let mut unnamed = Vec::new();

            for variant in parsed.variants.into_vec() {
                if let Some(previous_declaration) =
                    names.insert(variant.name.text.clone(), variant.name.span)
                {
                    return Err(Error::DuplicateMember {
                        owner: parsed.name.text.clone(),
                        member: variant.name.text.clone(),
                        declaration: variant.name.span,
                        previous_declaration,
                    });
                }
                let mut payload = Vec::with_capacity(variant.payload.len());

                for ty in variant.payload.into_vec() {
                    missing_lifetime(&ty)?;
                    unnamed_lifetimes(&ty, types, &mut unnamed);
                    payload.push(type_ref::resolve(
                        ty,
                        types,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )?);
                }

                variants.push(item::Variant {
                    name: variant.name,
                    payload: payload.into_boxed_slice(),
                    fields: variant.fields,
                    default: variant.default,
                    discriminant: variant.discriminant,
                    span: variant.span,
                    attributes: variant.attributes,
                    field_attributes: variant.field_attributes,
                });
            }

            item::Kind::Enum(item::Enum {
                header: parsed.header,
                definition,
                key,
                name: parsed.name,
                generics,
                where_bounds,
                lifetimes: parsed.lifetimes.params.len(),
                regions,
                unnamed: unnamed.into_boxed_slice(),
                variants: variants.into_boxed_slice(),
            })
        }
        rawr_runtime::item::Parsed::Impl(mut parsed) => {
            // `impl<R> Widget<M, T, R> for Quad where R: renderer::Renderer`:
            // an impl whose parameter a dependency's trait bounds is compiled
            // per instantiation (D629), and rustc proves the bound.
            let crate_bounded = crate_trait_generics(
                &mut parsed.generics,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            let (scope, mut generics) = generic_scope(
                parsed.generics,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            let types = scope.as_ref().unwrap_or(types);
            for generic in generics.iter_mut() {
                if let Some(bounds) = crate_bounded.get(&generic.name.text) {
                    generic.native_traits = native_traits(bounds, host);
                    generic.crate_bounds = bounds
                        .iter()
                        .map(|bound| {
                            type_ref::resolve(
                                opaque_bound(bound),
                                types,
                                host,
                                #[cfg(feature = "rust-import")]
                                native,
                            )
                        })
                        .collect::<Result<_, _>>()?;
                    generic.host = true;
                }
            }
            let trait_ = parsed
                .trait_
                .map(|path| {
                    resolve_trait(
                        path,
                        types,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )
                })
                .transpose()?;
            let written = parsed.owner.clone();
            let owner = type_ref::resolve(
                parsed.owner,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            let mut functions = Vec::with_capacity(parsed.functions.len());
            let mut parsed_functions = parsed.functions.into_vec();
            // A dependency's trait declares nothing Rawr reads: `Self::State`
            // in the impl's signatures is the type the impl gives it, as
            // Rust normalizes it.
            if matches!(trait_, Some(item::TraitImpl::Native { .. })) {
                for function in &mut parsed_functions {
                    for parameter in function.parameters.iter_mut() {
                        self_associated(&mut parameter.ty, &parsed.associated);
                    }
                    if let Some(output) = &mut function.output {
                        self_associated(output, &parsed.associated);
                    }
                }
            }

            for function in parsed_functions {
                // A type parameter of a dependency's trait method is the
                // opaque type native code fills it with (#593).
                #[cfg(feature = "rust-import")]
                let (function, scope, opaque) = match &trait_ {
                    Some(item::TraitImpl::Native { path, .. }) => {
                        opaque_generics(function, path, types, host, native)?
                    }
                    _ => (function, None, Box::default()),
                };
                #[cfg(feature = "rust-import")]
                let types = scope.as_ref().unwrap_or(types);
                let mut function = resolve_function(
                    function,
                    source,
                    types,
                    host,
                    true,
                    #[cfg(feature = "rust-import")]
                    native,
                )?;
                #[cfg(feature = "rust-import")]
                {
                    function.opaque = opaque;
                }
                function
                    .lifetimes
                    .within(&parsed.lifetimes, &written, &owner);
                functions.push(function);
            }
            let mut associated = Vec::with_capacity(parsed.associated.len());
            for (name, ty) in parsed.associated.into_vec() {
                if let Some((previous, _)) =
                    associated
                        .iter()
                        .find(|(declared, _): &&(rawr_runtime::item::Name, _)| {
                            declared.text == name.text
                        })
                {
                    return Err(Error::DuplicateMember {
                        owner: type_name(&owner),
                        member: name.text.clone(),
                        declaration: name.span,
                        previous_declaration: previous.span,
                    });
                }
                let ty = type_ref::resolve(
                    ty,
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )?;
                associated.push((name, ty));
            }
            if trait_.is_none()
                && let Some((name, _)) = associated.first()
            {
                return Err(Error::UnsupportedNominalSyntax {
                    construct: "associated types in inherent impls (unstable in Rust)".into(),
                    source: name.span,
                });
            }

            let statics = item::Lifetimes::of_type(&written)
                .names
                .values()
                .any(|name| name == "static");
            item::Kind::Impl(item::Impl {
                header: parsed.header,
                generics,
                trait_,
                owner,
                statics,
                functions: functions.into_boxed_slice(),
                associated: associated.into_boxed_slice(),
                std: None,
            })
        }
        rawr_runtime::item::Parsed::Trait(parsed) => {
            // `Self` in a trait's signatures is the implementing type: a
            // generic parameter of the trait, beside its own (`T` of
            // `trait Convert<T>`).
            let (trait_scope, trait_generics) = generic_scope(
                parsed.generics,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )?;
            let mut scope = trait_scope.unwrap_or_else(|| types.clone());
            scope.insert("Self".into(), resolved::Target::Parameter);
            let mut functions = Vec::with_capacity(parsed.functions.len());
            let mut names = BTreeMap::new();
            for function in parsed.functions.into_vec() {
                if let Some(previous_declaration) =
                    names.insert(function.name.text.clone(), function.name.span)
                {
                    return Err(Error::DuplicateMember {
                        owner: parsed.name.text.clone(),
                        member: function.name.text.clone(),
                        declaration: function.name.span,
                        previous_declaration,
                    });
                }
                functions.push(resolve_function(
                    function,
                    source,
                    &scope,
                    host,
                    true,
                    #[cfg(feature = "rust-import")]
                    native,
                )?);
            }
            // `trait Both<T>: Convert<T>`, `trait Ord2: PartialOrd2<Self>`:
            // a supertrait's arguments name the trait's parameters and
            // `Self`.
            let (supertrait_bounds, supertrait_names, written) =
                resolve_bounds_with_arguments(&parsed.supertraits)?;
            let supertrait_arguments = written
                .into_iter()
                .map(|(name, types)| {
                    types
                        .into_iter()
                        .map(|ty| {
                            type_ref::resolve(
                                ty,
                                &scope,
                                host,
                                #[cfg(feature = "rust-import")]
                                native,
                            )
                        })
                        .collect::<Result<Box<[_]>, _>>()
                        .map(|types| (name.text, types))
                })
                .collect::<Result<Box<[_]>, _>>()?;
            // `type Item: Into<String>;`: a generic trait's arguments, as a
            // supertrait's are.
            let mut associated_bounds = Vec::new();
            let mut associated_bound_arguments = Vec::new();
            for bounds in parsed.associated_bounds.iter() {
                let (capabilities, names, written) = resolve_bounds_with_arguments(bounds)?;
                associated_bounds.push((capabilities, names));
                associated_bound_arguments.push(
                    written
                        .into_iter()
                        .map(|(name, types)| {
                            types
                                .into_iter()
                                .map(|ty| {
                                    type_ref::resolve(
                                        ty,
                                        &scope,
                                        host,
                                        #[cfg(feature = "rust-import")]
                                        native,
                                    )
                                })
                                .collect::<Result<Box<[_]>, _>>()
                                .map(|types| (name.text, types))
                        })
                        .collect::<Result<Box<[_]>, _>>()?,
                );
            }
            // `type Fore: Iterator<Item = Self::For>;`: each equality's type,
            // in this trait's parameters and `Self`.
            let associated_equalities = parsed
                .associated_projections
                .into_vec()
                .into_iter()
                .map(|equalities| {
                    equalities
                        .into_vec()
                        .into_iter()
                        .map(|(bound, name, ty)| {
                            type_ref::resolve(
                                ty,
                                &scope,
                                host,
                                #[cfg(feature = "rust-import")]
                                native,
                            )
                            .map(|ty| (bound.text, name, ty))
                        })
                        .collect::<Result<Box<[_]>, _>>()
                })
                .collect::<Result<Box<[_]>, _>>()?;
            item::Kind::Trait(item::Trait {
                header: parsed.header,
                name: parsed.name,
                functions: functions.into_boxed_slice(),
                provided: parsed.provided,
                associated: parsed.associated,
                associated_bounds: associated_bounds.into_boxed_slice(),
                associated_bound_arguments: associated_bound_arguments.into_boxed_slice(),
                associated_equalities,
                supertraits: (supertrait_bounds, supertrait_names),
                supertrait_arguments,
                sized: parsed
                    .supertraits
                    .iter()
                    .any(rawr_runtime::parser::item::is_sized_trait),
                reference_forwards: Box::default(),
                generics: trait_generics,
                lifetimes: parsed.lifetimes.params.len(),
                declaration: None,
                std: None,
            })
        }
        rawr_runtime::item::Parsed::Function(parsed) => item::Kind::Function(resolve_function(
            parsed,
            source,
            types,
            host,
            false,
            #[cfg(feature = "rust-import")]
            native,
        )?),
    };

    Ok(item::Shell {
        id,
        source,
        key,
        span,
        kind,
        facades,
    })
}

/// The declarations of the facade traits an impl's header or a type's
/// bounds name through `types`: `use iced::widget::Component;` or
/// `component::Component`, never a bare name the scope lacks (rustc's
/// E0405).
fn facade_traits(
    parsed: &rawr_runtime::item::Parsed,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
) -> Box<[ImmutableString]> {
    let (generics, trait_) = match parsed {
        rawr_runtime::item::Parsed::Struct(own) => (&own.generics, None),
        rawr_runtime::item::Parsed::Enum(own) => (&own.generics, None),
        rawr_runtime::item::Parsed::Impl(own) => (&own.generics, own.trait_.as_ref()),
        _ => return Box::default(),
    };
    generics
        .iter()
        .flat_map(|generic| generic.bounds.iter())
        .chain(trait_)
        .filter_map(
            |path| match type_ref::host_trait(path, types, host)?.shape() {
                host::type_def::Shape::Trait(declaration) => Some(declaration.clone()),
                _ => None,
            },
        )
        .collect()
}

/// The default of each position a signature's `parameters` and `output`
/// write one of `generics` bare at, read through the alias declaring it
/// there (`type_ref::alias_position_defaults`), each by its parameter.
fn position_defaults(
    (parameters, output): (
        &[rawr_runtime::item::Parameter],
        Option<&rawr_runtime::item::type_ref::Type>,
    ),
    generics: &[item::Generic],
    scope: (
        &BTreeMap<ImmutableString, resolved::Target>,
        &host::Registry,
    ),
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Vec<(ImmutableString, resolved::Type)> {
    let names = generics
        .iter()
        .map(|generic| generic.name.text.clone())
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    for written in parameters
        .iter()
        .map(|parameter| &parameter.ty)
        .chain(output)
    {
        type_ref::alias_position_defaults(
            written,
            &names,
            scope,
            #[cfg(feature = "rust-import")]
            native,
            &mut found,
        );
    }
    found
}

fn resolve_function(
    mut parsed: rawr_runtime::item::Function,
    source: program::source::Id,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
    inside_impl: bool,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<item::Function, Error> {
    if !inside_impl && let Some(receiver) = &parsed.receiver {
        let reference = receiver.span();
        return Err(Error::SelfOutsideImpl {
            reference,
            parameter: true,
        });
    }
    // `fn f() where Self: Sized`: no `Self` outside an impl or a trait.
    if !inside_impl && let Some(reference) = parsed.sized_self {
        return Err(Error::UnknownType {
            name: "Self".into(),
            reference,
            path: false,
            imports: Box::default(),
        });
    }
    erase_trait_generics(&mut parsed, types, host);
    let crate_bounded = crate_trait_generics(
        &mut parsed.generics,
        host,
        #[cfg(feature = "rust-import")]
        native,
    )?;
    let lifetimes = item::Lifetimes::of(&parsed);
    let (scope, generics) = generic_scope(
        parsed.generics,
        types,
        host,
        #[cfg(feature = "rust-import")]
        native,
    )?;
    let types = scope.as_ref().unwrap_or(types);
    let position_defaults = position_defaults(
        (&parsed.parameters, parsed.output.as_ref()),
        &generics,
        (types, host),
        #[cfg(feature = "rust-import")]
        native,
    );

    let mut parameters = Vec::with_capacity(parsed.parameters.len());
    let mut parameter_names = BTreeMap::new();
    let mut formatter = None;

    for parameter in parsed.parameters.into_vec() {
        if let Some(previous_declaration) =
            parameter_names.insert(parameter.name.text.clone(), parameter.name.span)
        {
            return Err(Error::DuplicateMember {
                owner: parsed.name.text.clone(),
                member: parameter.name.text.clone(),
                declaration: parameter.name.span,
                previous_declaration,
            });
        }
        let written_formatter = writes_formatter(&parameter.ty);
        let ty = type_ref::resolve(
            parameter.ty,
            types,
            host,
            #[cfg(feature = "rust-import")]
            native,
        )?;
        // `f: &mut fmt::Formatter`, as serde's `expecting` takes, is the
        // text it writes, as a `fmt` body's formatter is.
        if formatter.is_none()
            && written_formatter
            && matches!(&ty, resolved::Type::Reference { mutable: true, target, .. }
                if matches!(&**target, resolved::Type::Path(path)
                    if path.name == "String" && path.target == resolved::Target::Builtin))
        {
            formatter = Some(parameter.name.text.clone());
        }
        parameters.push(item::Parameter {
            name: parameter.name,
            ty,
            span: parameter.span,
            pattern: parameter.pattern,
        });
    }

    // Each `impl Bounds` written in the output, as the type parameter it
    // is if it resolves to an opaque output.
    let mut written_impls = Vec::new();
    if let Some(written) = &parsed.output {
        impl_outputs(written, &mut written_impls);
    }
    let mut output = parsed
        .output
        .map(|output| {
            type_ref::resolve(
                output,
                types,
                host,
                #[cfg(feature = "rust-import")]
                native,
            )
        })
        .transpose()?;
    let opaque_outputs = match &mut output {
        Some(output) if !written_impls.is_empty() => opaque_outputs(
            written_impls,
            output,
            source,
            parsed.name.span,
            types,
            host,
            #[cfg(feature = "rust-import")]
            native,
        )?,
        _ => Box::default(),
    };

    let mut generics = generics;
    for generic in &mut generics {
        generic.position_defaults = position_defaults
            .iter()
            .filter(|(name, _)| *name == generic.name.text)
            .map(|(_, default)| default.clone())
            .collect();
        if let Some(bounds) = crate_bounded.get(&generic.name.text) {
            generic.native_traits = native_traits(bounds, host);
            generic.crate_bounds = bounds
                .iter()
                .map(|bound| {
                    type_ref::resolve(
                        opaque_bound(bound),
                        types,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )
                })
                .collect::<Result<_, _>>()?;
        }
        generic.host = crate_bounded.contains_key(&generic.name.text)
            || parameters
                .iter()
                .map(|parameter| &parameter.ty)
                .chain(output.as_ref())
                .any(|ty| names_in_host_type(ty, &generic.name.text, false, host));
    }

    Ok(item::Function {
        header: parsed.header,
        name: parsed.name,
        generics,
        lifetimes,
        receiver: parsed.receiver,
        parameters: parameters.into_boxed_slice(),
        output,
        body: item::Body {
            span: parsed.body_span,
            lowering: item::Lowering::Unavailable,
            syntax: parsed.body_syntax,
            constant: parsed.constant,
            static_item: parsed.static_item,
            thread_local: parsed.thread_local,
            asynchronous: parsed.asynchronous,
            text: None,
            elide: None,
        },
        opaque: Box::default(),
        opaque_outputs,
        formatter,
        sized_self: parsed.sized_self,
    })
}

/// Each `impl Bounds` written in `ty`, also inside a bound's arguments
/// (`impl Display` of `impl Iterator<Item = impl Display>`), as the
/// anonymous type parameter it stands for, named by nothing yet.
fn impl_outputs(
    ty: &rawr_runtime::item::type_ref::Type,
    found: &mut Vec<rawr_runtime::item::GenericParam>,
) {
    use rawr_runtime::item::type_ref::{Argument, Type};
    match ty {
        Type::Unit(_) => {}
        Type::Tuple { members, .. } => {
            for member in members.iter() {
                impl_outputs(member, found);
            }
        }
        Type::Reference { target, .. } => impl_outputs(target, found),
        Type::Path(path) => {
            if matches!(&path.segments[..], [segment]
                if segment.name.text == rawr_runtime::item::type_ref::IMPL_TYPE)
            {
                found.push(rawr_runtime::parser::item::impl_generic(
                    path,
                    rawr_runtime::item::Name {
                        text: ImmutableString::new(),
                        span: path.span,
                    },
                ));
            }
            for argument in path
                .segments
                .iter()
                .flat_map(|segment| segment.arguments.iter())
            {
                if let Argument::Type(ty) = argument {
                    impl_outputs(ty, found);
                }
            }
        }
    }
}

/// Each `impl Bounds` of program or std traits in `output`, of the ones
/// `written` there (`impl_outputs`, `type_ref::opaque_output`), given its
/// function, named at `function` in `source`, and with its bounds read as
/// a type parameter's (D1109). Each captures every type parameter `types`
/// has in scope, its function's and its impl's, as rustc's opaque types
/// do: its type's arguments are theirs, which a call substitutes.
fn opaque_outputs(
    mut written: Vec<rawr_runtime::item::GenericParam>,
    output: &mut resolved::Type,
    source: program::source::Id,
    function: Span,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<Box<[(resolved::Opaque, item::OpaqueOutput)]>, Error> {
    /// Where an opaque output is named: its function, and the type
    /// parameters it captures.
    struct Naming<'a> {
        at: &'a dyn Fn(usize) -> resolved::Opaque,
        captured: &'a [ImmutableString],
    }
    fn name_opaque(
        ty: &mut resolved::Type,
        written: &mut Vec<rawr_runtime::item::GenericParam>,
        naming: &Naming<'_>,
        named: &mut Vec<(resolved::Opaque, rawr_runtime::item::GenericParam)>,
    ) {
        match ty {
            resolved::Type::Unit(_) => {}
            resolved::Type::Tuple { members, .. } => {
                for member in members.iter_mut() {
                    name_opaque(member, written, naming, named);
                }
            }
            resolved::Type::Reference { target, .. } => {
                name_opaque(target, written, naming, named);
            }
            resolved::Type::Path(path) => {
                for argument in path.arguments.iter_mut() {
                    if let resolved::Argument::Type(ty) = argument {
                        name_opaque(ty, written, naming, named);
                    }
                }
                if path.target == resolved::Target::Opaque(None)
                    && let Some(index) = written
                        .iter()
                        .position(|generic| generic.name.span == path.span)
                {
                    let opaque = (naming.at)(named.len());
                    path.target = resolved::Target::Opaque(Some(opaque));
                    path.arguments = naming
                        .captured
                        .iter()
                        .map(|name| {
                            resolved::Argument::Type(resolved::Type::Path(resolved::Path {
                                name: name.clone(),
                                target: resolved::Target::Parameter,
                                arguments: Box::default(),
                                span: path.span,
                            }))
                        })
                        .collect();
                    let mut generic = written.swap_remove(index);
                    generic.name.text = path.name.clone();
                    named.push((opaque, generic));
                }
            }
        }
    }
    let captured = types
        .iter()
        .filter(|(_, target)| **target == resolved::Target::Parameter)
        .map(|(name, _)| name.clone())
        .collect::<Box<[_]>>();
    let mut named = Vec::new();
    let at = |index| resolved::Opaque::new(source, function, index);
    let naming = Naming {
        at: &at,
        captured: &captured,
    };
    name_opaque(output, &mut written, &naming, &mut named);
    if named.is_empty() {
        return Ok(Box::default());
    }
    let (opaque, named): (Vec<_>, Vec<_>) = named.into_iter().unzip();
    let (_, generics) = generic_scope(
        named.into_boxed_slice(),
        types,
        host,
        #[cfg(feature = "rust-import")]
        native,
    )?;
    Ok(opaque
        .into_iter()
        .zip(generics)
        .map(|(opaque, bounds)| {
            let captured = captured.clone();
            (opaque, item::OpaqueOutput { bounds, captured })
        })
        .collect())
}

/// Whether `ty` is written `&mut Formatter`, by any path to it.
fn writes_formatter(ty: &rawr_runtime::item::type_ref::Type) -> bool {
    matches!(ty, rawr_runtime::item::type_ref::Type::Reference { mutable: true, target, .. }
        if matches!(&**target, rawr_runtime::item::type_ref::Type::Path(path)
            if path.segments.last().is_some_and(|last| last.name.text == "Formatter")))
}

/// A function with its opaque type parameters taken off, the scope that
/// names them, and each one's name and bounds (`opaque_generics`).
#[cfg(feature = "rust-import")]
type OpaqueSplit = (
    rawr_runtime::item::Function,
    Option<BTreeMap<ImmutableString, resolved::Target>>,
    Box<[item::OpaqueGeneric]>,
);

/// `function`, a function of an impl of the dependency's trait at
/// `trait_path`, with each of its type parameters that the trait's method
/// has as an opaque type (`rawr_import_vocabulary::surface::opaque::parameter_path`)
/// taken off its generics, the scope that names each such parameter that
/// type, and each one's name and bounds (#593): native code fills the
/// parameter with a type of its own, which the runner's impl reaches
/// through the bounds, so the body reads it as an opaque type bounded by
/// its trait, as it reads an opaque output.
#[cfg(feature = "rust-import")]
fn opaque_generics(
    mut function: rawr_runtime::item::Function,
    trait_path: &str,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
    native: Option<native::Site<'_>>,
) -> Result<OpaqueSplit, Error> {
    let mut scope = None::<BTreeMap<ImmutableString, resolved::Target>>;
    let mut opaque = Vec::new();
    let mut kept = Vec::new();
    for (index, generic) in std::mem::take(&mut function.generics)
        .into_vec()
        .into_iter()
        .enumerate()
    {
        let path = rawr_import_vocabulary::surface::opaque::parameter_path(
            trait_path,
            &function.name.text,
            index,
            None,
        );
        let Some(definition) = host.source_type(&path) else {
            kept.push(generic);
            continue;
        };
        let target = resolved::Type::Path(resolved::Path {
            name: path.as_str().into(),
            target: resolved::Target::Host {
                definition: definition.clone(),
                owner: host.type_owner(&path).cloned(),
            },
            arguments: Box::default(),
            span: generic.name.span,
        });
        let mut bounds = Vec::with_capacity(generic.bounds.len());
        for bound in generic.bounds.iter() {
            let item::TraitImpl::Native {
                path, arguments, ..
            } = resolve_trait(bound.clone(), types, host, native)?
            else {
                continue;
            };
            let lifetimes = bound
                .segments
                .last()
                .into_iter()
                .flat_map(|segment| segment.arguments.iter())
                .filter_map(|argument| match argument {
                    rawr_runtime::item::type_ref::Argument::Lifetime(lifetime) => {
                        Some(lifetime.name.text.clone())
                    }
                    rawr_runtime::item::type_ref::Argument::Type(_) => None,
                })
                .collect();
            bounds.push(item::OpaqueBound {
                path,
                lifetimes,
                arguments,
            });
        }
        scope.get_or_insert_with(|| types.clone()).insert(
            generic.name.text.clone(),
            resolved::Target::Alias(resolved::Alias {
                params: Box::default(),
                target: Some(Box::new(target)),
                defaults: Box::default(),
                lifetimes: Box::default(),
            }),
        );
        opaque.push(item::OpaqueGeneric {
            name: generic.name.text.clone(),
            path: path.as_str().into(),
            bounds: bounds.into_boxed_slice(),
        });
    }
    function.generics = kept.into_boxed_slice();
    Ok((function, scope, opaque.into_boxed_slice()))
}

/// Whether `ty` names the generic parameter `name` as a type argument of a
/// host type, or of an opaque `impl Trait<..>` of a crate's trait
/// (`impl Widget<M>`), at any depth.
fn names_in_host_type(
    ty: &resolved::Type,
    name: &str,
    inside_host: bool,
    host: &host::Registry,
) -> bool {
    match ty {
        resolved::Type::Unit(_) => false,
        resolved::Type::Tuple { members, .. } => members
            .iter()
            .any(|member| names_in_host_type(member, name, inside_host, host)),
        resolved::Type::Reference { target, .. } => {
            names_in_host_type(target, name, inside_host, host)
        }
        resolved::Type::Path(path) => {
            if inside_host
                && matches!(path.target, resolved::Target::Parameter)
                && path.name.as_str() == name
            {
                return true;
            }
            #[cfg(feature = "rust-import")]
            let crate_opaque = ty
                .opaque_trait()
                .is_some_and(|name| matches!(host.entry(name), Some(host::Entry::Module)));
            #[cfg(not(feature = "rust-import"))]
            let crate_opaque = {
                let _ = host;
                false
            };
            let inside =
                inside_host || crate_opaque || matches!(path.target, resolved::Target::Host { .. });
            path.arguments.iter().any(|argument| match argument {
                resolved::Argument::Type(ty) => names_in_host_type(ty, name, inside, host),
                resolved::Argument::Lifetime(_) => false,
            })
        }
    }
}

/// The generic parameters bounded by a dependency's trait, written from
/// the crate's root (`impl_Widget: iced::Widget<Message>` of a parameter's
/// `impl Widget<Message>`), with those bounds taken off: rawr compiles the
/// function once per instantiation its callers use (D629), and rustc
/// proves the bound where the instance calls the crate.
#[cfg_attr(not(feature = "rust-import"), allow(unused_variables))]
fn crate_trait_generics(
    generics: &mut [rawr_runtime::item::GenericParam],
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<BTreeMap<ImmutableString, Vec<rawr_runtime::item::type_ref::Path>>, Error> {
    #[allow(unused_mut)]
    let mut bounded = BTreeMap::new();
    #[cfg(feature = "rust-import")]
    for generic in generics.iter_mut() {
        let mut crate_traits = Vec::new();
        let mut kept = Vec::new();
        for bound in std::mem::take(&mut generic.bounds).into_vec() {
            let qualified = bound
                .segments
                .iter()
                .map(|segment| segment.name.text.as_str())
                .collect::<Vec<_>>()
                .join("::");
            if bound.segments.len() > 1
                && matches!(host.entry(&qualified), Some(host::Entry::Module))
            {
                crate_traits.push(bound);
                continue;
            }
            // A dependency's trait no binding has asked for yet is fetched,
            // as a crate's unknown type is.
            if bound.segments.len() > 1
                && let Some(site) = native.filter(|site| site.missing_binding(host, &qualified))
            {
                let error = Error::UnknownType {
                    name: qualified.into(),
                    reference: bound.span,
                    path: false,
                    imports: Box::default(),
                };
                site.record(&error);
                return Err(error);
            }
            kept.push(bound);
        }
        generic.bounds = kept.into_boxed_slice();
        if !crate_traits.is_empty() {
            bounded.insert(generic.name.text.clone(), crate_traits);
        }
    }
    Ok(bounded)
}

/// `impl Bound`, the opaque type a dependency's trait bound reads as.
fn opaque_bound(bound: &rawr_runtime::item::type_ref::Path) -> rawr_runtime::item::type_ref::Type {
    use rawr_runtime::item::type_ref::{Argument, Path, Segment, Type, IMPL_TYPE};
    let span = bound.span;
    Type::Path(Path {
        segments: Box::new([Segment {
            name: rawr_runtime::item::Name {
                text: IMPL_TYPE.into(),
                span,
            },
            arguments: Box::new([Argument::Type(Type::Path(bound.clone()))]),
            span,
        }]),
        span,
        global: false,
    })
}

/// A generic parameter bounded by a facade trait (`W: Widget<Message>`, or
/// a parameter's `impl Widget<Message>` lifted to one) is the trait's `impl`
/// type, which is the type every implementor converts into.
fn erase_trait_generics(
    function: &mut rawr_runtime::item::Function,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
) {
    use rawr_runtime::item::type_ref::{Argument, Path, Segment, Type, IMPL_TYPE};
    fn substitute(ty: &mut Type, name: &str, erased: &Type) {
        match ty {
            Type::Path(path)
                if matches!(&path.segments[..], [segment]
                    if segment.name.text == name && segment.arguments.is_empty()) =>
            {
                *ty = erased.clone();
            }
            Type::Path(path) => {
                for segment in path.segments.iter_mut() {
                    for argument in segment.arguments.iter_mut() {
                        if let Argument::Type(ty) = argument {
                            substitute(ty, name, erased);
                        }
                    }
                }
            }
            Type::Reference { target, .. } => substitute(target, name, erased),
            Type::Tuple { members, .. } => {
                for member in members.iter_mut() {
                    substitute(member, name, erased);
                }
            }
            Type::Unit(_) => {}
        }
    }
    let (erased, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut function.generics)
        .into_vec()
        .into_iter()
        .partition(|generic| {
            generic
                .bounds
                .iter()
                .any(|bound| type_ref::host_trait(bound, types, host).is_some())
        });
    function.generics = kept.into_boxed_slice();
    for generic in erased {
        let span = generic.name.span;
        let erased = Type::Path(Path {
            segments: Box::new([Segment {
                name: rawr_runtime::item::Name {
                    text: IMPL_TYPE.into(),
                    span,
                },
                arguments: generic
                    .bounds
                    .iter()
                    .map(|bound| Argument::Type(Type::Path(bound.clone())))
                    .collect(),
                span,
            }]),
            span,
            global: false,
        });
        for parameter in function.parameters.iter_mut() {
            substitute(&mut parameter.ty, &generic.name.text, &erased);
        }
        if let Some(output) = &mut function.output {
            substitute(output, &generic.name.text, &erased);
        }
    }
}

/// A crate's methods, its impls' functions for builtin types, the default
/// bodies no impl receives, checked at their traits, and the std traits it
/// names by name (`std_trait::declarations`).
type ResolvedMethods = (
    Vec<method::Definition>,
    Vec<method::Definition>,
    Vec<method::Definition>,
    BTreeMap<ImmutableString, item::Trait>,
);

/// `None` when a phase went on past an item's failure, which `past` kept.
fn resolve_methods(
    items: &mut Vec<item::Shell>,
    definitions: &[type_def::Definition],
    host: &host::Registry,
    past: &mut Past<'_>,
) -> Result<Option<ResolvedMethods>, LocatedError> {
    forward::fold_reference_impls(items)?;
    declare_facade_traits((&[], items), host)?;
    elaborate_supertraits((&[], items))?;
    let mut std_traits = std_trait::declarations(items, host);
    // std's impls of those traits for its own types (`String: fmt::Write`).
    let impls = std_trait::impls(&mut std_traits, &BTreeMap::new(), items, items.len(), host);
    items.extend(impls);
    let items = items.as_mut_slice();
    resolve_projections((&[], items), &std_traits, host, past)?;
    if past.went {
        return Ok(None);
    }
    imply_item_bounds((&[], items));
    let mut traits = trait_table(&[], items, std_traits)?;
    fill_trait_defaults(items, &traits);
    fill_type_defaults((&[], items));
    fill_dyn_defaults(items, &mut traits);
    check_generic_arity((&[], items), &traits, past)?;
    check_trait_bounds(items, &traits, past)?;
    if past.went {
        return Ok(None);
    }
    for shell in items.iter_mut() {
        if let item::Kind::Impl(item) = &mut shell.kind {
            erase_iterator_owner(item);
        }
    }
    // A default body no impl receives is checked as the method of a
    // check-only `impl<Self: Trait> Trait for Self` (#191).
    let mut checks = default_check::shells(items, &traits);
    #[cfg(any(test, feature = "test-fixtures"))]
    for span in default_check::unchecked(items, &traits) {
        crate::borrowck::note_unlowered("a trait's default body that no impl receives", span);
    }
    let Defined {
        methods,
        builtin_methods,
        checked_defaults,
    } = define_methods(
        (items, &mut checks),
        &traits,
        definitions,
        host,
        Numbered::default(),
    )?;

    let std_traits = traits
        .into_iter()
        .filter(|(_, (_, declared))| declared.std.is_some())
        .map(|(name, (_, declared))| (name, declared))
        .collect();
    Ok(Some((
        methods,
        builtin_methods,
        checked_defaults,
        std_traits,
    )))
}

/// The methods of `items`, a batch of types, impls and functions that
/// joins `program` (`Program::append_piece`, D1187.3), defined as
/// [`resolve_methods`] defines a program's: the program's traits, types
/// and impls are read beside the batch's, every pass runs over the batch
/// alone, and its methods number on past the program's. Each facade trait
/// the batch names that the program doesn't declare joins `items`.
///
/// A batch that would change what one of the program's lookups found is
/// refused (D1187.4): an impl for a type the batch doesn't declare (`declared`),
/// as a blanket impl, an impl for a builtin or facade type or a second
/// impl for a program type, and a std trait the program never named whose
/// std impls would join the program's types. Each std trait the batch
/// first names otherwise is given back, to join the program's. A trait
/// the batch or an earlier piece declares is one no earlier lookup
/// named, so an impl of it may be for any type, as log's `impl KVs for
/// ()` (D1197.2).
#[cfg(feature = "rust-import")]
pub(crate) fn appended_methods(
    program: &Program,
    items: &mut Vec<item::Shell>,
    (declared, definitions): (
        &std::collections::BTreeSet<type_def::Id>,
        &[type_def::Definition],
    ),
    host: &host::Registry,
) -> Result<(Defined, BTreeMap<ImmutableString, item::Trait>), LocatedError> {
    let refused = |shell: &item::Shell, construct: &str| {
        LocatedError::primary(
            shell.source,
            Error::UnsupportedNominalSyntax {
                construct: construct.to_owned().into(),
                source: shell.span,
            },
        )
    };
    let pieced = items
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Trait(declared) => Some(&declared.name.text),
            _ => None,
        })
        .chain(&program.piece_traits)
        .collect::<std::collections::BTreeSet<_>>();
    for shell in items.iter() {
        match &shell.kind {
            item::Kind::Impl(implementation) => {
                // An impl of a trait at one of the batch's types, as `From<
                // Container<..>>` for a facade's `Element`, is a member no
                // earlier lookup names either: the trait's instance names
                // it (`trait_instance`).
                let arguments = match &implementation.trait_ {
                    Some(
                        item::TraitImpl::User { arguments, .. }
                        | item::TraitImpl::Native { arguments, .. },
                    ) => &arguments[..],
                    None => &[],
                };
                let owned = is_declared(&implementation.owner, declared)
                    || !matches!(&implementation.owner, resolved::Type::Path(path)
                        if path.target == resolved::Target::Parameter)
                        && arguments
                            .iter()
                            .any(|argument| names_declared(argument, declared))
                    || matches!(&implementation.trait_,
                        Some(item::TraitImpl::User { name, .. }) if pieced.contains(&name.text));
                if !owned {
                    return Err(refused(
                        shell,
                        "an impl for a type the compiled program can name joining it",
                    ));
                }
            }
            item::Kind::Trait(_)
            | item::Kind::Struct(_)
            | item::Kind::Enum(_)
            | item::Kind::Function(_)
            | item::Kind::Use(_) => {}
        }
    }
    let context = &program.items[..];
    #[cfg(any(test, feature = "checks"))]
    let batch = items.len();
    declare_facade_traits((context, items), host)?;
    // A facade trait no item of the program named is one no lookup of the
    // program found (`facade_traits`). The check reads the whole program for
    // each declared trait, so only the test builds run it.
    #[cfg(any(test, feature = "checks"))]
    assert!(
        items[batch..].iter().all(|shell| {
            matches!(&shell.kind, item::Kind::Trait(declared)
                if !context.iter().any(|known| matches!(&known.kind,
                    item::Kind::Trait(own) if own.name.text == declared.name.text)))
        }),
        "a facade trait is declared only where no lookup of the program found one"
    );
    elaborate_supertraits((context, items))?;
    // A std trait the batch first names, by a bound, an impl or a `use`,
    // joins the program's declarations, and std's impls of it join with
    // it. rustc finds a trait's method only with the trait in scope or
    // through a bound or a path that names it, so where no earlier item
    // names the trait no lookup the program made found one of its impls,
    // and none changes (D1187.4). A `use` of an earlier piece names it
    // without declaring it, so std's impls then stay out. A trait the
    // program names already brings only the batch's derives of it.
    let mut std_traits = program.std_traits.clone();
    let mut named = std_trait::declarations(items, host);
    named.retain(|name, _| !std_traits.contains_key(name));
    let mut probed = std_traits.clone();
    probed.extend(named);
    let impls = std_trait::impls(&mut probed, &program.std_traits, items, items.len(), host);
    let named = probed
        .into_iter()
        .filter(|(name, _)| !std_traits.contains_key(name))
        .collect::<BTreeMap<_, _>>();
    // A `use` of an earlier piece of this compile changed no lookup unless
    // one of the piece's bodies looked through the trait it names; the
    // program's own sources' uses count as they are.
    let earlier = context
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Use(used) => Some((shell.source, used)),
            _ => None,
        })
        .flat_map(|(source, used)| used.bindings.iter().map(move |binding| (source, binding)))
        .filter_map(|(source, binding)| {
            let definition = rawr_runtime::std_table::stable_trait(&binding.qualified)?;
            (!program.piece_sources.contains(&source)
                || looks_through(context, source, &binding.name.text, definition))
            .then_some(definition)
        })
        .collect::<std::collections::BTreeSet<_>>();
    if let Some(joining) = impls.iter().find(|shell| {
        matches!(&shell.kind, item::Kind::Impl(implemented)
            if implemented.std.is_some_and(|definition| earlier.contains(definition)))
    }) {
        return Err(LocatedError::primary(
            items[0].source,
            Error::UnsupportedNominalSyntax {
                construct: "a std trait an earlier item names whose std impls would join the \
                            compiled program"
                    .into(),
                source: joining.span,
            },
        ));
    }
    items.extend(impls);
    std_traits.extend(named.clone());
    let mut fail = Err;
    let mut past = Past::new(&mut fail);
    resolve_projections((context, items), &std_traits, host, &mut past)?;
    imply_item_bounds((context, items));
    let mut traits = trait_table(context, items, std_traits)?;
    fill_trait_defaults(items, &traits);
    fill_type_defaults((context, items));
    fill_dyn_defaults(items, &mut traits);
    check_generic_arity((context, items), &traits, &mut past)?;
    check_trait_bounds(items, &traits, &mut past)?;
    let defined = define_methods(
        (items, &mut []),
        &traits,
        definitions,
        host,
        Numbered {
            methods: program.methods.len(),
            builtin_methods: program.builtin_methods.len(),
        },
    )?;
    Ok((defined, named))
}

/// Whether a body of `source`, an earlier piece's, may look a name up
/// through the std trait `definition`, which the piece imports as `name`:
/// it names the trait or one of its methods, by a path or a method call,
/// as its expansions laid out of its calls do too. std's `write!` and
/// `writeln!` call `write_fmt`. std's impls of the trait change only such
/// a lookup (D1187.4).
#[cfg(feature = "rust-import")]
fn looks_through(
    context: &[item::Shell],
    source: program::source::Id,
    name: &str,
    definition: &str,
) -> bool {
    use rawr_runtime::item::BodyTokenKind;
    let mut names = rawr_runtime::std_table::members(definition)
        .filter(|member| member.kind == "assoc-fn")
        .map(|member| member.name())
        .collect::<std::collections::BTreeSet<_>>();
    let writes = names.contains("write_fmt");
    names.insert(name);
    names.extend(definition.rsplit("::").next());
    let functions = context
        .iter()
        .filter(|shell| shell.source == source)
        .flat_map(|shell| match &shell.kind {
            item::Kind::Function(function) => std::slice::from_ref(function),
            item::Kind::Impl(implementation) => &implementation.functions[..],
            item::Kind::Trait(declared) => &declared.functions[..],
            item::Kind::Struct(_) | item::Kind::Enum(_) | item::Kind::Use(_) => &[],
        });
    functions.into_iter().any(|function| {
        let tokens = function.body.syntax.tokens();
        tokens
            .iter()
            .enumerate()
            .any(|(at, token)| match token.kind() {
                BodyTokenKind::Identifier(named) if names.contains(named.as_str()) => true,
                BodyTokenKind::Identifier(named) => {
                    writes
                        && matches!(named.as_str(), "write" | "writeln")
                        && tokens
                            .get(at + 1)
                            .is_some_and(|next| matches!(next.kind(), BodyTokenKind::Bang))
                }
                _ => false,
            })
    })
}

/// Whether `ty` is one of the types `declared`, by reference or not.
#[cfg(feature = "rust-import")]
fn is_declared(ty: &resolved::Type, declared: &std::collections::BTreeSet<type_def::Id>) -> bool {
    matches!(referent(ty), resolved::Type::Path(path)
        if matches!(path.target, resolved::Target::Script { definition, .. }
            if declared.contains(&definition)))
}

/// Whether `ty` names one of the types `declared` anywhere in it.
#[cfg(feature = "rust-import")]
fn names_declared(
    ty: &resolved::Type,
    declared: &std::collections::BTreeSet<type_def::Id>,
) -> bool {
    match ty {
        resolved::Type::Unit(_) => false,
        resolved::Type::Tuple { members, .. } => {
            members.iter().any(|member| names_declared(member, declared))
        }
        resolved::Type::Reference { target, .. } => names_declared(target, declared),
        resolved::Type::Path(path) => {
            is_declared(ty, declared)
                || path.arguments.iter().any(|argument| {
                    matches!(argument, resolved::Argument::Type(ty) if names_declared(ty, declared))
                })
        }
    }
}

/// The methods an impl pass defines: the program's methods, its impls'
/// functions for builtin and facade types, and the default bodies checked
/// at their traits.
pub(crate) struct Defined {
    pub(crate) methods: Vec<method::Definition>,
    pub(crate) builtin_methods: Vec<method::Definition>,
    checked_defaults: Vec<method::Definition>,
}

/// Where an impl pass numbers its methods from: past the program's own
/// methods and its methods for builtin types (`Program::append_piece`).
#[derive(Clone, Copy, Debug, Default)]
struct Numbered {
    methods: usize,
    builtin_methods: usize,
}

/// The methods of the impls of `items`, and of the check-only impls
/// `checks` of trait defaults no impl receives, each impl's functions
/// validated, numbered from `first` and marked with its method's id.
/// `traits` are the traits the impls may name, and `definitions` the
/// types their owners may be.
fn define_methods(
    (items, checks): (&mut [item::Shell], &mut [item::Shell]),
    traits: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
    definitions: &[type_def::Definition],
    host: &host::Registry,
    first: Numbered,
) -> Result<Defined, LocatedError> {
    let definitions: BTreeMap<_, _> = definitions
        .iter()
        .map(|definition| (definition.id(), definition))
        .collect();
    // Keyed by the impl's full Self type: a builtin impl owner is every
    // Self type of one runtime type (`f32` and `f64`, `&str` and
    // `String`), a generic type's each of its instances (`Foo<i32>` and
    // `Foo<i64>`), and each is its own Self type of a trait.
    let mut declarations = Declarations::default();
    let mut methods = Vec::new();
    let mut builtin_methods = Vec::new();
    // Each of `methods`' and `builtin_methods`' impl's Self type.
    let mut self_types = Vec::new();
    let mut builtin_self_types = Vec::new();
    // A supertrait's associated types are the owner's impl of it:
    // `IndexMut`'s `Output` is its `Index` impl's, `DerefMut`'s `Target` its
    // `Deref` impl's. Each impl's, by its trait and its owner's spelling.
    let impl_associated = items
        .iter()
        .filter_map(|shell| {
            let item::Kind::Impl(item) = &shell.kind else {
                return None;
            };
            let Some(item::TraitImpl::User { name, .. }) = &item.trait_ else {
                return None;
            };
            Some((
                (name.text.clone(), resolved::full_type_name(&item.owner)),
                item.associated.to_vec(),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let mut checked_defaults = Vec::new();
    let shells = items.len();
    for (index, shell) in items.iter_mut().chain(checks.iter_mut()).enumerate() {
        let check = index >= shells;
        let item::Kind::Impl(item) = &mut shell.kind else {
            continue;
        };
        if let Some(item::TraitImpl::User { name, arguments }) = &item.trait_ {
            let Some((trait_source, declared)) = traits.get(&name.text) else {
                return Err(LocatedError::primary(shell.source, unknown_trait(name)));
            };
            // `impl Shape for i64`: a crate trait for a builtin type, as
            // Rust's orphan rule allows; a std trait is E0117.
            // A std trait is allowed when one of its type arguments is a
            // crate type (`impl From<Celsius> for f64`), as Rust's rule has
            // it. A reference is fundamental, so `&Celsius` is a crate type
            // too (`impl From<&Theme> for Settings`, #1466).
            let local_argument = arguments.iter().any(|argument| {
                let mut argument = argument;
                while let resolved::Type::Reference { target, .. } = argument {
                    argument = target;
                }
                matches!(
                    argument,
                    resolved::Type::Path(path)
                        if matches!(path.target, resolved::Target::Script { .. })
                )
            });
            // `impl Describe for &Point` is an impl of `Point`'s, for its
            // own Self type `&Point`. A std trait's is one only where rawr
            // calls the trait's impls as a program trait's.
            let referent = referent(&item.owner);
            if matches!(item.owner, resolved::Type::Reference { .. })
                && declared.name.span == Span::NONE
                && !declared.std.is_some_and(std_trait::runs_impls)
            {
                return Err(LocatedError::primary(
                    shell.source,
                    Error::UnsupportedNominalSyntax {
                        construct: crate::Unsupported::said(format!(
                            "an impl of `{}` for a reference is not supported in Rawr yet",
                            name.text
                        )),
                        source: type_span(&item.owner),
                    },
                ));
            }
            // A facade type (`impl From<Shade> for iced::Color`) owns impls
            // under the same rule.
            let outside = builtin_owner(referent)
                .map(|(code, name)| (Outside::Builtin(code), name))
                .or_else(|| {
                    foreign_owner(referent).map(|(defined, path)| (Outside::Foreign(defined), path))
                });
            let builtin = outside
                .map(|(outside, owner_name)| {
                    if declared.name.span == Span::NONE && !local_argument && item.std.is_none() {
                        return Err(Error::InvalidImplOwner {
                            owner: format!(
                                "{owner_name}: only traits defined in the current crate can be \
                                 implemented for types defined outside of the crate (E0117)"
                            )
                            .into(),
                            reference: type_span(&item.owner),
                        });
                    }
                    Ok(match outside {
                        Outside::Builtin(code) => type_def::Definition::builtin(
                            code,
                            &owner_name,
                            shell.id,
                            type_span(&item.owner),
                        ),
                        Outside::Foreign(defined) => type_def::Definition::foreign(
                            &defined,
                            &owner_name,
                            shell.id,
                            type_span(&item.owner),
                        ),
                    })
                })
                .transpose()
                .map_err(|error| LocatedError::primary(shell.source, error))?;
            let (owner_id, owner_name, owner) = match &builtin {
                Some(owner) => (owner.id(), ImmutableString::from(owner.name()), owner),
                None => {
                    let (owner_id, owner_name) = impl_owner(referent)
                        .map_err(|error| LocatedError::primary(shell.source, error))?;
                    let owner = definitions
                        .get(&owner_id)
                        .copied()
                        .expect("resolved impl owners retain their generation-local definition");
                    (owner_id, owner_name, owner)
                }
            };
            // `impl Convert<i64> for C`: one argument per trait parameter
            // (E0107).
            if arguments.len() != declared.generics.len() {
                return Err(LocatedError::primary(
                    shell.source,
                    Error::InvalidTypeArguments {
                        ty: name.text.clone(),
                        expected: declared.generics.len(),
                        actual: arguments.len(),
                        reference: name.span,
                    },
                ));
            }
            let parameters = declared
                .generics
                .iter()
                .map(|generic| generic.name.text.clone())
                .zip(arguments.iter().cloned())
                .collect::<Vec<_>>();
            let mut associated = item.associated.to_vec();
            let owner_spelling = resolved::full_type_name(&item.owner);
            let mut supers = declared.supertraits.1.to_vec();
            let mut seen = std::collections::BTreeSet::new();
            while let Some(parent) = supers.pop() {
                if !seen.insert(parent.text.clone()) {
                    continue;
                }
                if let Some(inherited) =
                    impl_associated.get(&(parent.text.clone(), owner_spelling.clone()))
                {
                    for (inherited_name, ty) in inherited {
                        if !associated
                            .iter()
                            .any(|(name, _)| name.text == inherited_name.text)
                        {
                            associated.push((
                                rawr_runtime::item::Name {
                                    text: inherited_name.text.clone(),
                                    span: Span::NONE,
                                },
                                ty.clone(),
                            ));
                        }
                    }
                }
                if let Some((_, parent_trait)) = traits.get(&parent.text) {
                    supers.extend(parent_trait.supertraits.1.iter().cloned());
                }
            }
            // A check's functions are the trait's own default bodies.
            let implemented = if check {
                item.functions
                    .iter()
                    .map(|function| (function.clone(), true))
                    .collect()
            } else {
                trait_impl_functions(
                    declared,
                    &owner_name,
                    &item.owner,
                    &item.functions,
                    &associated,
                    &seen,
                    &parameters,
                    name.span,
                )
                .map_err(|error| LocatedError::primary(shell.source, error))?
            };
            // Each instance of a generic trait is its own trait:
            // `Convert<i64>::convert` beside `Convert<String>::convert`.
            let instance: ImmutableString = if arguments.is_empty() {
                name.text.clone()
            } else {
                format!(
                    "{}<{}>",
                    name.text,
                    arguments
                        .iter()
                        .map(resolved::full_type_name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
                .into()
            };
            // A std `fmt` takes its formatter as `&mut`, which the trait's
            // own signature has already admitted.
            let formatter = declared.name.span == Span::NONE
                && matches!(name.text.as_str(), "Debug" | "Display");
            for function in &mut item.functions {
                if !formatter && !check {
                    validate_method_signature(Some(owner.name()), function, true)
                        .map_err(|error| LocatedError::primary(shell.source, error))?;
                }
            }
            for (function, from_trait) in implemented {
                let source = if from_trait {
                    *trait_source
                } else {
                    shell.source
                };
                let member: ImmutableString = format!("{instance}::{}", function.name.text).into();
                if !check
                    && let Err((previous_source, previous_declaration)) = declarations.declare(
                        owner_id,
                        member.clone(),
                        &item.owner,
                        shell.source,
                        name.span,
                    )
                {
                    return Err(LocatedError::related(
                        shell.source,
                        previous_source,
                        Error::DuplicateMethod {
                            owner: owner_name.clone(),
                            method: member,
                            declaration: name.span,
                            previous_declaration,
                        },
                    ));
                }
                // Impls for builtin types number apart, so the program's
                // own methods keep their dense ids, and checks apart from
                // both.
                let id = if check {
                    method::Id::from_index(CHECKED_METHOD_IDS + checked_defaults.len())
                } else if builtin.is_some() {
                    method::Id::from_index(
                        BUILTIN_METHOD_IDS + first.builtin_methods + builtin_methods.len(),
                    )
                } else {
                    method::Id::from_index(first.methods + methods.len())
                };
                let kind = if function.receiver.is_some() {
                    rawr_runtime::item::Kind::Method
                } else {
                    rawr_runtime::item::Kind::AssociatedFunction
                };
                let key = rawr_runtime::item::Key::associated(owner.key(), member, kind);
                let generics = method_generics(&item.generics, &function, host);
                let mut definition = method::Definition::new(id, key, owner, &function, source)
                    .in_generic_impl(&generics, owner_arguments(referent), item.owner.span())
                    .with_trait(name.text.clone())
                    .with_trait_arguments(arguments.clone());
                if matches!(item.owner, resolved::Type::Reference { .. }) {
                    definition = definition.for_reference(item.owner.clone());
                }
                if from_trait {
                    definition = definition.into_trait_default();
                    if let Some(text) = &declared.declaration {
                        definition = definition.with_body_text(text.clone());
                    }
                } else if let Some(text) = &function.body.text {
                    // std's impl, read from std's text (`std_trait::impls`).
                    definition = definition.with_body_text(text.clone());
                }
                if builtin.is_some() {
                    definition = definition.for_builtin(item.owner.clone());
                }
                // The prelude's `From<T>`: the conversion `.into()` and `?`
                // choose by `T`.
                if name.text == "From"
                    && declared.name.span == Span::NONE
                    && let [source] = &arguments[..]
                {
                    definition = definition.with_conversion(source.clone());
                }
                if let Some(own) = item
                    .functions
                    .iter_mut()
                    .find(|own| own.name.text == function.name.text)
                {
                    own.body.lowering = item::Lowering::NominalMethod(id);
                }
                if check {
                    checked_defaults.push(definition);
                } else if builtin.is_some() {
                    builtin_methods.push(definition);
                    builtin_self_types.push(item.owner.clone());
                } else {
                    methods.push(definition);
                    self_types.push(item.owner.clone());
                }
            }
            continue;
        }
        // `impl<M> Diffed<M> for Label` in a crate's module the program
        // opens: a crate trait's generic impl for a crate type, which the
        // program runs from source at its own arguments (#2698). Its
        // functions number with the impls for builtin types, as members
        // `labels::Diffed<M>::label` of the crate type. A crate trait's
        // impl for every callable of a signature, `impl<T: Fn(&S) -> W>
        // ViewFn<S> for T` (erased to the impl for `fn(&S) -> W`), runs
        // from source the same way at the program's functions and
        // closures, as members of the callable owner. Each member and
        // its trait are named by the trait's path, as rustc identifies a
        // trait: a crate's root `ViewFn` and its `widgets::ViewFn` give
        // every callable two `view`s, one of each.
        #[cfg(feature = "rust-import")]
        if let Some(item::TraitImpl::Native {
            path: trait_path,
            arguments,
            ..
        }) = &item.trait_
            && let Some((owner, path)) = foreign_owner(&item.owner)
                .map(|(defined, path)| {
                    let owner = type_def::Definition::foreign(
                        &defined,
                        &path,
                        shell.id,
                        type_span(&item.owner),
                    );
                    (owner, path)
                })
                .or_else(|| {
                    let (code, path) =
                        builtin_owner(&item.owner).filter(|(code, _)| *code == FN_OWNER)?;
                    let owner = type_def::Definition::builtin(
                        code,
                        &path,
                        shell.id,
                        type_span(&item.owner),
                    );
                    Some((owner, path))
                })
        {
            let instance = trait_instance(trait_path, arguments);
            for function in &mut item.functions {
                validate_method_signature(Some(owner.name()), function, true)
                    .map_err(|error| LocatedError::primary(shell.source, error))?;
                let member: ImmutableString = format!("{instance}::{}", function.name.text).into();
                if let Err((previous_source, previous_declaration)) = declarations.declare(
                    owner.id(),
                    member.clone(),
                    &item.owner,
                    shell.source,
                    function.name.span,
                ) {
                    return Err(LocatedError::related(
                        shell.source,
                        previous_source,
                        Error::DuplicateMethod {
                            owner: path.clone(),
                            method: member,
                            declaration: function.name.span,
                            previous_declaration,
                        },
                    ));
                }
                let id = method::Id::from_index(
                    BUILTIN_METHOD_IDS + first.builtin_methods + builtin_methods.len(),
                );
                let kind = if function.receiver.is_some() {
                    rawr_runtime::item::Kind::Method
                } else {
                    rawr_runtime::item::Kind::AssociatedFunction
                };
                let key = rawr_runtime::item::Key::associated(owner.key(), member, kind);
                let definition = method::Definition::new(id, key, &owner, function, shell.source)
                    .in_generic_impl(
                        &item.generics,
                        owner_arguments(&item.owner),
                        item.owner.span(),
                    )
                    .with_trait(trait_path.clone())
                    .with_trait_arguments(arguments.clone())
                    .for_builtin(item.owner.clone());
                function.body.lowering = item::Lowering::NominalMethod(id);
                builtin_methods.push(definition);
                builtin_self_types.push(item.owner.clone());
            }
            continue;
        }
        let (owner_id, owner_name) =
            impl_owner(&item.owner).map_err(|error| LocatedError::primary(shell.source, error))?;
        let owner = definitions
            .get(&owner_id)
            .copied()
            .expect("resolved impl owners retain their generation-local definition");

        // `impl canvas::Program<Message> for Arc`: a dependency's trait,
        // whose functions Rawr reads only as the impl writes them. Each is
        // a member `Program<Message>::draw` of the owner, apart from its
        // inherent functions, which native code calls through the owner's
        // proxy (D594).
        if let Some(item::TraitImpl::Native {
            name, arguments, ..
        }) = &item.trait_
        {
            let instance = trait_instance(&name.text, arguments);
            for function in &mut item.functions {
                validate_method_signature(Some(owner.name()), function, true)
                    .map_err(|error| LocatedError::primary(shell.source, error))?;
                let member: ImmutableString = format!("{instance}::{}", function.name.text).into();
                if let Err((previous_source, previous_declaration)) = declarations.declare(
                    owner_id,
                    member.clone(),
                    &item.owner,
                    shell.source,
                    function.name.span,
                ) {
                    return Err(LocatedError::related(
                        shell.source,
                        previous_source,
                        Error::DuplicateMethod {
                            owner: owner_name.clone(),
                            method: member,
                            declaration: function.name.span,
                            previous_declaration,
                        },
                    ));
                }
                let id = method::Id::from_index(first.methods + methods.len());
                let kind = if function.receiver.is_some() {
                    rawr_runtime::item::Kind::Method
                } else {
                    rawr_runtime::item::Kind::AssociatedFunction
                };
                let key = rawr_runtime::item::Key::associated(owner.key(), member, kind);
                let definition = method::Definition::new(id, key, owner, function, shell.source)
                    .in_generic_impl(
                        &item.generics,
                        owner_arguments(&item.owner),
                        item.owner.span(),
                    )
                    .with_trait(name.text.clone())
                    .with_trait_arguments(arguments.clone());
                function.body.lowering = item::Lowering::NominalMethod(id);
                methods.push(definition);
                self_types.push(item.owner.clone());
            }
            continue;
        }

        for function in &mut item.functions {
            validate_method_signature(Some(owner.name()), function, true)
                .map_err(|error| LocatedError::primary(shell.source, error))?;
            let name = function.name.text.clone();
            if let Err((previous_source, previous_declaration)) = declarations.declare(
                owner_id,
                name.clone(),
                &item.owner,
                shell.source,
                function.name.span,
            ) {
                return Err(LocatedError::related(
                    shell.source,
                    previous_source,
                    Error::DuplicateMethod {
                        owner: owner_name.clone(),
                        method: function.name.text.clone(),
                        declaration: function.name.span,
                        previous_declaration,
                    },
                ));
            }

            let id = method::Id::from_index(first.methods + methods.len());
            let kind = if function.receiver.is_some() {
                rawr_runtime::item::Kind::Method
            } else {
                rawr_runtime::item::Kind::AssociatedFunction
            };
            let key = rawr_runtime::item::Key::associated(owner.key(), name, kind);
            let generics = method_generics(&item.generics, function, host);
            let definition = method::Definition::new(id, key, owner, function, shell.source)
                .in_generic_impl(&generics, owner_arguments(&item.owner), item.owner.span());
            function.body.lowering = item::Lowering::NominalMethod(id);
            methods.push(definition);
            self_types.push(item.owner.clone());
        }
    }
    key_by_self_type(&mut methods, &self_types);
    key_by_self_type(&mut builtin_methods, &builtin_self_types);
    Ok(Defined {
        methods,
        builtin_methods,
        checked_defaults,
    })
}

/// An impl's parameters as `function` sees them. A parameter its
/// signature names inside a crate's type touches a crate's types for this
/// method, as a function's own parameter does (D629): `impl<C> Picker<C>`'s
/// `fn view(&self) -> impl Widget<C>`, or `impl<T> Add<Vector<T>> for
/// Point<T>`'s `fn add(self, vector: Vector<T>)`.
fn method_generics(
    generics: &[item::Generic],
    function: &item::Function,
    host: &host::Registry,
) -> Box<[item::Generic]> {
    let mut generics = generics.to_vec();
    for generic in &mut generics {
        generic.host = generic.host
            || function
                .parameters
                .iter()
                .map(|parameter| &parameter.ty)
                .chain(function.output.as_ref())
                .any(|ty| names_in_host_type(ty, &generic.name.text, false, host));
    }
    generics.into_boxed_slice()
}

/// The first id of the methods of impls for builtin types.
const BUILTIN_METHOD_IDS: usize = 1 << 30;

/// The first id of the default bodies checked at their traits.
const CHECKED_METHOD_IDS: usize = 1 << 29;

/// A facade type as a trait impl owner: its path.
/// The trait at its impl's `arguments`, which names the impl's members:
/// `Convert<i64>` beside `Convert<String>`, and a trait with none itself.
fn trait_instance(name: &ImmutableString, arguments: &[resolved::Type]) -> ImmutableString {
    if arguments.is_empty() {
        return name.clone();
    }
    let arguments = arguments
        .iter()
        .map(resolved::full_type_name)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{name}<{arguments}>").into()
}

fn foreign_owner(ty: &resolved::Type) -> Option<(host::defined::Defined, ImmutableString)> {
    match ty {
        resolved::Type::Path(path) => match &path.target {
            resolved::Target::Host { definition, owner } => Some((
                host::defined::Defined::of_type(definition, owner.as_ref()),
                definition.path().into(),
            )),
            _ => None,
        },
        _ => None,
    }
}

/// The type outside the crate an impl is for: a builtin type, by its
/// witness code, or a facade type.
enum Outside {
    Builtin(i64),
    Foreign(host::defined::Defined),
}

/// The witness code of a blanket impl's owner (`impl<T: Bound> Trait for
/// T`): no runtime type has it, so a dispatcher runs the impl for a value
/// no other impl is for.
pub const BLANKET_OWNER: i64 = -13;

/// The impl owner of the array types `[T; N]` (`builtin_owner`).
pub const ARRAY_OWNER: i64 = -14;

/// The impl owner of the tuple types `(A, B)` (`builtin_owner`), each
/// arity its own Self type.
pub const TUPLE_OWNER: i64 = -15;

/// The impl owner of the function types `fn(A) -> B` (`builtin_owner`),
/// and of an impl for every type of a bound `Fn(A) -> B`, which is the
/// impl for that function type (`parser::item::erase_impl_fn_bounds`):
/// a function value at runtime, as each of Rawr's callables is.
pub const FN_OWNER: i64 = -16;

/// The owner of a blanket impl bounded by `IntoIterator<Item = X>` or
/// `Iterator<Item = X>` (a crate's `impl<'a, T, Message> IntoView<'a,
/// Message> for T where T: IntoIterator<Item = Element<'a, Message>>`) is
/// Rawr's iterator of `X`, as a function's parameter of that bound is
/// (`parser::item::erase_fn_bounds`): its functions take `self` as the
/// iterator, and `T` leaves the impl's parameters.
fn erase_iterator_owner(item: &mut item::Impl) {
    if !matches!(item.trait_, Some(item::TraitImpl::User { .. })) {
        return;
    }
    let resolved::Type::Path(owner) = &item.owner else {
        return;
    };
    if owner.target != resolved::Target::Parameter {
        return;
    }
    let Some(position) = item
        .generics
        .iter()
        .position(|generic| generic.name.text == owner.name)
    else {
        return;
    };
    let Some(iterator) =
        item.generics[position]
            .projections
            .iter()
            .find_map(|(trait_name, name, ty)| {
                let iterator = match trait_name.text.as_str() {
                    "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" => {
                        rawr_runtime::item::type_ref::ITER_TYPE
                    }
                    "IntoIterator" => rawr_runtime::item::type_ref::INTO_ITER_TYPE,
                    _ => return None,
                };
                (name.text == "Item").then(|| {
                    resolved::Type::Path(resolved::Path {
                        name: iterator.into(),
                        target: resolved::Target::Builtin,
                        arguments: Box::new([resolved::Argument::Type(ty.clone())]),
                        span: owner.span,
                    })
                })
            })
    else {
        return;
    };
    let parameter = [(owner.name.clone(), iterator.clone())];
    for function in &mut item.functions {
        for signature in function.parameters.iter_mut() {
            signature.ty = substitute_parameters(&signature.ty, &parameter);
        }
        if let Some(output) = &mut function.output {
            *output = substitute_parameters(output, &parameter);
        }
    }
    let mut generics = item.generics.to_vec();
    generics.remove(position);
    item.generics = generics.into_boxed_slice();
    item.owner = iterator;
}

/// A builtin type as a trait impl owner: its witness code
/// and name. `Box<T>` is not one: it is `T` at runtime. A blanket impl's
/// owner, a parameter or the iterator `erase_iterator_owner` makes of
/// one, is `BLANKET_OWNER`.
pub fn builtin_owner(ty: &resolved::Type) -> Option<(i64, ImmutableString)> {
    let code = match ty {
        resolved::Type::Unit(_) => return Some((-9, "()".into())),
        resolved::Type::Tuple { .. } => {
            return Some((TUPLE_OWNER, resolved::full_type_name(ty).into()))
        }
        resolved::Type::Path(path)
            if path.target == resolved::Target::Parameter
                || path.target == resolved::Target::Builtin
                    && matches!(
                        path.name.as_str(),
                        rawr_runtime::item::type_ref::ITER_TYPE
                            | rawr_runtime::item::type_ref::INTO_ITER_TYPE
                    ) =>
        {
            return Some((BLANKET_OWNER, resolved::full_type_name(ty).into()));
        }
        resolved::Type::Path(path) if path.target == resolved::Target::Builtin => {
            match path.name.as_str() {
                // Every integer is the runtime's one integer, and every
                // float its one float.
                "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize"
                | "i128" | "u128" => -2,
                "f32" | "f64" => -3,
                "String" => -4,
                "bool" => -5,
                "char" => -6,
                "Option" => -7,
                // `Vec<T>` and `[T]` are each their own owner, though
                // both are an array at runtime.
                "Vec" => -8,
                rawr_runtime::item::type_ref::SLICE_TYPE => -11,
                "Result" => -10,
                // `[T; N]` owns its impls apart from `[T]` and `Vec<T>`,
                // each length its own Self type.
                name if rawr_runtime::item::type_ref::array_length(name).is_some() => ARRAY_OWNER,
                name if rawr_runtime::item::type_ref::is_fn_type(name) => {
                    return Some((FN_OWNER, resolved::full_type_name(ty).into()));
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    let resolved::Type::Path(path) = ty else {
        return None;
    };
    // `&str` is `String` marked borrowed, and its own Self type.
    let name = if ty.is_str() {
        "&str".into()
    } else {
        path.name.clone()
    };
    Some((code, name))
}

/// A generic trait's arguments with its defaults filled in, `Self` as
/// `self_ty` and an earlier parameter as its argument: `Add` is
/// `Add<Self>` of `trait Add<Rhs = Self>`. A missing argument
/// without a default stays missing, for the arity check to report.
fn with_trait_defaults(
    declared: &item::Trait,
    written: &[resolved::Type],
    self_ty: &resolved::Type,
) -> Box<[resolved::Type]> {
    let mut arguments = written.to_vec();
    for generic in declared.generics.iter().skip(written.len()) {
        let Some(default) = &generic.default else {
            break;
        };
        let parameters = declared
            .generics
            .iter()
            .map(|generic| generic.name.text.clone())
            .zip(arguments.iter().cloned())
            .collect::<Vec<_>>();
        let filled = substitute_self(
            &substitute_parameters(default, &parameters),
            self_ty,
            &[],
            &declared.name.text,
        );
        arguments.push(filled);
    }
    arguments.into_boxed_slice()
}

/// Fill each generic trait's default arguments into the bounds that use
/// the trait (`T: Add` is `T: Add<T>`) and into its impls (`impl Add for
/// M` is `impl Add<M> for M`), as Rust reads them.
fn fill_trait_defaults(
    items: &mut [item::Shell],
    traits: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
) {
    if !traits.values().any(|(_, declared)| {
        declared
            .generics
            .iter()
            .any(|generic| generic.default.is_some())
    }) {
        return;
    }
    let fill = |generics: &mut [item::Generic]| {
        for generic in generics {
            let self_ty = resolved::Type::Path(resolved::Path {
                name: generic.name.text.clone(),
                target: resolved::Target::Parameter,
                arguments: Box::default(),
                span: generic.name.span,
            });
            let mut arguments = generic.trait_arguments.to_vec();
            for name in generic.traits.iter() {
                let Some((_, declared)) = traits.get(&name.text) else {
                    continue;
                };
                if declared.generics.is_empty() {
                    continue;
                }
                if !arguments
                    .iter()
                    .any(|(trait_name, _)| *trait_name == name.text)
                {
                    arguments.push((name.text.clone(), Box::default()));
                }
                for (trait_name, written) in &mut arguments {
                    if *trait_name == name.text && written.len() < declared.generics.len() {
                        *written = with_trait_defaults(declared, written, &self_ty);
                    }
                }
            }
            arguments.retain(|(_, written)| !written.is_empty());
            generic.trait_arguments = arguments.into_boxed_slice();
        }
    };
    // A function's `-> impl Widget<Message>` is bounded as a parameter's
    // `W: Widget<Message>` is, its defaults filled in.
    let fill_function = |function: &mut item::Function| {
        fill(&mut function.generics);
        for (_, output) in function.opaque_outputs.iter_mut() {
            fill(std::slice::from_mut(&mut output.bounds));
        }
    };
    for shell in items.iter_mut() {
        match &mut shell.kind {
            item::Kind::Struct(item) => fill(&mut item.generics),
            item::Kind::Enum(item) => fill(&mut item.generics),
            item::Kind::Function(item) => fill_function(item),
            item::Kind::Impl(item) => {
                fill(&mut item.generics);
                for function in item.functions.iter_mut() {
                    fill_function(function);
                }
                if let Some(item::TraitImpl::User { name, arguments }) = &mut item.trait_
                    && let Some((_, declared)) = traits.get(&name.text)
                    && arguments.len() < declared.generics.len()
                {
                    *arguments = with_trait_defaults(declared, arguments, &item.owner);
                }
            }
            item::Kind::Trait(declared) => {
                for function in declared.functions.iter_mut() {
                    fill_function(function);
                }
            }
            item::Kind::Use(_) => {}
        }
    }
}

/// Supertraits as Rust elaborates them: each trait's `supertraits` becomes
/// its transitive closure, and every bound by a trait (`T: Named`, also
/// `type Output: Named;`) implies its supertraits' capabilities and traits,
/// so a generic body can use them. Unknown supertraits and cycles (E0391)
/// are errors.
///
/// The traits and `use` items of `context`, a program `items` join
/// (`Program::append_piece`), are read beside theirs, and only `items`
/// are elaborated.
fn elaborate_supertraits(
    (context, items): (&[item::Shell], &mut [item::Shell]),
) -> Result<(), LocatedError> {
    let mut uses = std_trait::uses(context);
    uses.extend(std_trait::uses(items));
    let declared: BTreeMap<ImmutableString, (program::source::Id, item::Trait)> = context
        .iter()
        .chain(items.iter())
        .filter_map(|shell| match &shell.kind {
            item::Kind::Trait(declared) => {
                Some((declared.name.text.clone(), (shell.source, declared.clone())))
            }
            _ => None,
        })
        .collect();
    if declared.values().all(|(_, declared)| {
        declared.supertraits.1.is_empty() && declared.supertraits.0.iter().next().is_none()
    }) {
        return Ok(());
    }
    let union = |a: rawr_runtime::capability::Set, b: rawr_runtime::capability::Set| {
        rawr_runtime::capability::Set::from_explicit(a.iter().chain(b.iter()))
    };
    // Each trait's closure, by depth-first search; a trait met again on
    // its own path is a cycle. A supertrait's arguments are in the trait's
    // own parameters and `Self`; a grandparent's are substituted through
    // its parent's (`trait C<T>: B<T>`, `trait B<U>: A<Vec<U>>` gives `C`
    // the supertrait `A<Vec<T>>`).
    fn close(
        name: &ImmutableString,
        declared: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
        uses: &[(ImmutableString, ImmutableString)],
        path: &mut Vec<ImmutableString>,
        closed: &mut BTreeMap<ImmutableString, Supers>,
    ) -> Result<Supers, LocatedError> {
        if let Some(done) = closed.get(name) {
            return Ok(done.clone());
        }
        let Some((source, own)) = declared.get(name) else {
            // A std trait (`Display`) has no supertraits Rawr tracks.
            return Ok(Supers::default());
        };
        path.push(name.clone());
        let mut all_bounds = own.supertraits.0;
        let mut all: Vec<rawr_runtime::item::Name> = Vec::new();
        let mut arguments: Vec<item::TraitArgument> = Vec::new();
        for parent in own.supertraits.1.iter() {
            if path.contains(&parent.text) {
                return Err(LocatedError::primary(
                    *source,
                    Error::InvalidMethodSignature {
                        owner: name.clone(),
                        method: parent.text.clone(),
                        reason: format!(
                            "cycle detected when computing the supertraits of `{name}` (E0391)"
                        )
                        .into(),
                        signature: parent.span,
                    },
                ));
            }
            if !declared.contains_key(&parent.text)
                && std_trait::named(
                    &parent.text,
                    uses.iter()
                        .map(|(binding, qualified)| (binding.as_str(), qualified.as_str())),
                )
                .is_none()
            {
                return Err(LocatedError::primary(*source, unknown_trait(parent)));
            }
            let parent_closed = close(&parent.text, declared, uses, path, closed)?;
            all_bounds = rawr_runtime::capability::Set::from_explicit(
                all_bounds.iter().chain(parent_closed.0.iter()),
            );
            if !all.iter().any(|known| known.text == parent.text) {
                all.push(parent.clone());
            }
            // The parent's own arguments, its defaults filled in (`Self` of
            // `trait PartialOrd2<Rhs = Self>` is this trait's `Self`).
            let written: Vec<Box<[resolved::Type]>> = own
                .supertrait_arguments
                .iter()
                .filter(|(trait_name, _)| *trait_name == parent.text)
                .map(|(_, types)| types.clone())
                .collect();
            let parent_trait = declared.get(&parent.text).map(|(_, parent)| parent);
            let written = match parent_trait {
                Some(parent_trait) if !parent_trait.generics.is_empty() => {
                    let self_ty = self_parameter(parent.span);
                    let lists = if written.is_empty() {
                        vec![Box::default()]
                    } else {
                        written
                    };
                    lists
                        .into_iter()
                        .map(|types| {
                            if types.len() < parent_trait.generics.len() {
                                with_trait_defaults(parent_trait, &types, &self_ty)
                            } else {
                                types
                            }
                        })
                        .filter(|types| !types.is_empty())
                        .collect()
                }
                _ => written,
            };
            for types in &written {
                push_arguments(&mut arguments, &parent.text, types.clone());
                let parameters = parent_trait
                    .map(|parent_trait| {
                        parent_trait
                            .generics
                            .iter()
                            .map(|generic| generic.name.text.clone())
                            .zip(types.iter().cloned())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                for (grandparent, inherited) in parent_closed.2.iter() {
                    let substituted = inherited
                        .iter()
                        .map(|ty| substitute_parameters(ty, &parameters))
                        .collect();
                    push_arguments(&mut arguments, grandparent, substituted);
                }
            }
            for name in parent_closed.1.iter() {
                if !all.iter().any(|known| known.text == name.text) {
                    all.push(name.clone());
                }
            }
            // A non-generic parent's generic supertraits name only `Self`.
            if written.is_empty() {
                for (grandparent, inherited) in parent_closed.2.iter() {
                    push_arguments(&mut arguments, grandparent, inherited.clone());
                }
            }
        }
        path.pop();
        let supers: Supers = (all_bounds, all.into_boxed_slice(), arguments);
        closed.insert(name.clone(), supers.clone());
        Ok(supers)
    }
    type Supers = (
        rawr_runtime::capability::Set,
        Box<[rawr_runtime::item::Name]>,
        Vec<item::TraitArgument>,
    );
    fn push_arguments(
        arguments: &mut Vec<item::TraitArgument>,
        trait_name: &ImmutableString,
        types: Box<[resolved::Type]>,
    ) {
        let text = |types: &[resolved::Type]| {
            types
                .iter()
                .map(resolved::full_type_name)
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !arguments
            .iter()
            .any(|(known, known_types)| known == trait_name && text(known_types) == text(&types))
        {
            arguments.push((trait_name.clone(), types));
        }
    }
    let mut closed = BTreeMap::new();
    for name in declared.keys() {
        close(name, &declared, &uses, &mut Vec::new(), &mut closed)?;
    }
    // A bound `T: Both<i64>` implies `T: Convert<i64>`: the closure's
    // arguments with the trait's parameters replaced by the bound's and
    // `Self` by the bounded type.
    let elaborate = |bounded: Option<&rawr_runtime::item::Name>,
                     bounds: &mut rawr_runtime::capability::Set,
                     traits: &mut Box<[rawr_runtime::item::Name]>,
                     trait_arguments: Option<&mut Box<[item::TraitArgument]>>| {
        let mut all = traits.to_vec();
        let mut implied = Vec::new();
        for name in traits.iter() {
            let Some((parent_bounds, parent_traits, parent_arguments)) = closed.get(&name.text)
            else {
                continue;
            };
            *bounds = union(*bounds, *parent_bounds);
            for parent in parent_traits.iter() {
                if !all.iter().any(|known| known.text == parent.text) {
                    all.push(parent.clone());
                }
            }
            let (Some(bounded), Some(written)) = (bounded, trait_arguments.as_deref()) else {
                continue;
            };
            if parent_arguments.is_empty() {
                continue;
            }
            let self_ty = resolved::Type::Path(resolved::Path {
                name: bounded.text.clone(),
                target: resolved::Target::Parameter,
                arguments: Box::default(),
                span: bounded.span,
            });
            let own_parameters = declared
                .get(&name.text)
                .map(|(_, own)| {
                    own.generics
                        .iter()
                        .map(|generic| generic.name.text.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut lists: Vec<Box<[resolved::Type]>> = written
                .iter()
                .filter(|(trait_name, _)| *trait_name == name.text)
                .map(|(_, types)| types.clone())
                .collect();
            if lists.is_empty() {
                lists.push(Box::default());
            }
            for list in lists {
                let mut parameters = own_parameters
                    .iter()
                    .cloned()
                    .zip(list.iter().cloned())
                    .collect::<Vec<_>>();
                parameters.push(("Self".into(), self_ty.clone()));
                for (parent, types) in parent_arguments {
                    implied.push((
                        parent.clone(),
                        types
                            .iter()
                            .map(|ty| substitute_parameters(ty, &parameters))
                            .collect::<Box<[_]>>(),
                    ));
                }
            }
        }
        *traits = all.into_boxed_slice();
        if let Some(trait_arguments) = trait_arguments {
            let mut arguments = trait_arguments.to_vec();
            for (parent, types) in implied {
                push_arguments(&mut arguments, &parent, types);
            }
            *trait_arguments = arguments.into_boxed_slice();
        }
    };
    let generics = |generics: &mut [item::Generic]| {
        for generic in generics {
            elaborate(
                Some(&generic.name.clone()),
                &mut generic.bounds,
                &mut generic.traits,
                Some(&mut generic.trait_arguments),
            );
        }
    };
    for shell in items.iter_mut() {
        match &mut shell.kind {
            item::Kind::Struct(item) => generics(&mut item.generics),
            item::Kind::Enum(item) => generics(&mut item.generics),
            item::Kind::Impl(item) => {
                generics(&mut item.generics);
                for function in item.functions.iter_mut() {
                    generics(&mut function.generics);
                }
            }
            item::Kind::Trait(declared) => {
                if let Some((bounds, traits, arguments)) = closed.get(&declared.name.text) {
                    declared.supertraits = (*bounds, traits.clone());
                    declared.supertrait_arguments = arguments.clone().into_boxed_slice();
                }
                for function in declared.functions.iter_mut() {
                    generics(&mut function.generics);
                }
                for (bounds, traits) in declared.associated_bounds.iter_mut() {
                    elaborate(None, bounds, traits, None);
                }
            }
            item::Kind::Function(function) => generics(&mut function.generics),
            item::Kind::Use(_) => {}
        }
    }
    Ok(())
}

/// The trait parameter `Self`.
fn self_parameter(span: Span) -> resolved::Type {
    resolved::Type::Path(resolved::Path {
        name: "Self".into(),
        target: resolved::Target::Parameter,
        arguments: Box::default(),
        span,
    })
}

/// The facade traits the crate's items name (iced's
/// `component::Component`), resolved from their declarations as the
/// crate's own traits are; a crate trait of the same name shadows one.
/// Those `context`, a program `items` join (`Program::append_piece`),
/// declares are declared already.
fn declare_facade_traits(
    (context, items): (&[item::Shell], &mut Vec<item::Shell>),
    host: &host::Registry,
) -> Result<(), LocatedError> {
    {
        let declared = context
            .iter()
            .chain(items.iter())
            .filter_map(|shell| match &shell.kind {
                item::Kind::Trait(own) => Some(own.name.text.clone()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        let declarations = items
            .iter()
            .flat_map(|shell| shell.facades.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>();
        for declaration in declarations {
            let Some(parsed) = rawr_runtime::parser::parse_trait(&declaration) else {
                continue;
            };
            if declared.contains(&parsed.name.text) {
                continue;
            }
            let shell = resolve_item(
                rawr_runtime::item::Id::from_index(items.len()),
                program::source::Id::ROOT,
                None,
                None,
                rawr_runtime::item::Parsed::Trait(parsed),
                &BTreeMap::new(),
                host,
                #[cfg(feature = "rust-import")]
                None,
            )
            .map_err(|error| LocatedError::primary(program::source::Id::ROOT, error))?;
            let mut shell = shell;
            if let item::Kind::Trait(declared) = &mut shell.kind {
                declared.declaration = Some(declaration.clone());
            }
            items.push(shell);
        }
    }
    Ok(())
}

/// The crate's trait declarations by name, with their sources, and the std
/// traits it names (`std_trait::declarations`), unless it declares its own
/// of that name: those of `context`, a program `items` join
/// (`Program::append_piece`), and of `items`.
fn trait_table(
    context: &[item::Shell],
    items: &[item::Shell],
    std_traits: BTreeMap<ImmutableString, item::Trait>,
) -> Result<BTreeMap<ImmutableString, (program::source::Id, item::Trait)>, LocatedError> {
    let mut traits = BTreeMap::<ImmutableString, (program::source::Id, item::Trait)>::new();
    for shell in context.iter().chain(items) {
        let item::Kind::Trait(declared) = &shell.kind else {
            continue;
        };
        if let Some((previous_source, previous)) =
            traits.insert(declared.name.text.clone(), (shell.source, declared.clone()))
        {
            return Err(LocatedError::related(
                shell.source,
                previous_source,
                Error::DuplicateItem {
                    name: declared.name.text.clone(),
                    declaration: declared.name.span,
                    previous_declaration: previous.name.span,
                },
            ));
        }
    }
    for (name, declared) in std_traits {
        traits
            .entry(name)
            .or_insert((program::source::Id::ROOT, declared));
    }
    Ok(traits)
}

/// `std::ops`' operator traits Rawr dispatches its operators through for a
/// crate type: the operator, the trait and its method.
pub const OPERATOR_TRAITS: [(&str, &str, &str); 22] = [
    ("+", "Add", "add"),
    ("-", "Sub", "sub"),
    ("*", "Mul", "mul"),
    ("/", "Div", "div"),
    ("%", "Rem", "rem"),
    ("neg", "Neg", "neg"),
    ("!", "Not", "not"),
    ("+=", "AddAssign", "add_assign"),
    ("-=", "SubAssign", "sub_assign"),
    ("*=", "MulAssign", "mul_assign"),
    ("/=", "DivAssign", "div_assign"),
    ("%=", "RemAssign", "rem_assign"),
    ("&", "BitAnd", "bitand"),
    ("|", "BitOr", "bitor"),
    ("^", "BitXor", "bitxor"),
    ("<<", "Shl", "shl"),
    (">>", "Shr", "shr"),
    ("&=", "BitAndAssign", "bitand_assign"),
    ("|=", "BitOrAssign", "bitor_assign"),
    ("^=", "BitXorAssign", "bitxor_assign"),
    ("<<=", "ShlAssign", "shl_assign"),
    (">>=", "ShrAssign", "shr_assign"),
];

/// Every user trait named in a generic bound is a trait the crate declares.
fn check_trait_bounds(
    items: &[item::Shell],
    traits: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
    past: &mut Past<'_>,
) -> Result<(), LocatedError> {
    // A type's parameter may have a default, as iced's `Container<'a, W,
    // Theme = crate::Theme>` has; a function's or an impl's may not.
    let check_with = |generics: &[item::Generic], defaults: bool| -> Result<(), Error> {
        for generic in generics {
            // Defaults are for a trait's own parameters here.
            if let Some(default) = &generic.default
                && !defaults
            {
                return Err(Error::UnsupportedNominalSyntax {
                    construct: "a default type parameter outside a trait declaration".into(),
                    source: type_span(default),
                });
            }
            for name in generic.traits.iter() {
                let Some((_, declared)) = traits.get(&name.text) else {
                    return Err(unknown_trait(name));
                };
                // A generic trait takes one argument per parameter, its
                // defaults filled in already (E0107).
                let mut written = generic
                    .trait_arguments
                    .iter()
                    .filter(|(trait_name, _)| *trait_name == name.text)
                    .map(|(_, arguments)| arguments.len())
                    .collect::<Vec<_>>();
                if written.is_empty() {
                    written.push(0);
                }
                if let Some(actual) = written
                    .into_iter()
                    .find(|actual| *actual != declared.generics.len())
                {
                    return Err(Error::InvalidTypeArguments {
                        ty: name.text.clone(),
                        expected: declared.generics.len(),
                        actual,
                        reference: name.span,
                    });
                }
            }
        }
        Ok(())
    };
    let check = |generics: &[item::Generic]| check_with(generics, false);
    for shell in items {
        let checked = match &shell.kind {
            item::Kind::Struct(item) => check_with(&item.generics, true),
            item::Kind::Enum(item) => check_with(&item.generics, true),
            item::Kind::Impl(item) => check(&item.generics).and_then(|()| {
                item.functions
                    .iter()
                    .try_for_each(|function| check(&function.generics))
            }),
            item::Kind::Trait(item) => item
                .functions
                .iter()
                .try_for_each(|function| check(&function.generics))
                .and_then(|()| {
                    // `type Output: Shape;` names a crate trait, as each
                    // supertrait does; a generic trait in either takes one
                    // argument per parameter, a supertrait's with its
                    // defaults filled in (E0107).
                    let associated = item
                        .associated_bounds
                        .iter()
                        .flat_map(|(_, traits)| traits)
                        .map(|name| (name, false));
                    let supers = item.supertraits.1.iter().map(|name| (name, true));
                    for (name, supertrait) in associated.chain(supers) {
                        let Some((_, declared)) = traits.get(&name.text) else {
                            return Err(unknown_trait(name));
                        };
                        let mut written = if supertrait {
                            item.supertrait_arguments
                                .iter()
                                .filter(|(trait_name, _)| *trait_name == name.text)
                                .map(|(_, arguments)| arguments.len())
                                .collect::<Vec<_>>()
                        } else {
                            item.associated_bound_arguments
                                .iter()
                                .flatten()
                                .filter(|(trait_name, _)| *trait_name == name.text)
                                .map(|(_, arguments)| arguments.len())
                                .collect::<Vec<_>>()
                        };
                        if written.is_empty() {
                            written.push(0);
                        }
                        if let Some(actual) = written
                            .into_iter()
                            .find(|actual| *actual != declared.generics.len())
                        {
                            return Err(Error::InvalidTypeArguments {
                                ty: name.text.clone(),
                                expected: declared.generics.len(),
                                actual,
                                reference: name.span,
                            });
                        }
                    }
                    Ok(())
                }),
            item::Kind::Function(item) => check(&item.generics),
            item::Kind::Use(_) => Ok(()),
        };
        past.item(checked.map_err(|error| LocatedError::primary(shell.source, error)))?;
    }
    Ok(())
}

/// Whether `ty` is the trait parameter `Self`.
fn is_self(ty: &resolved::Type) -> bool {
    matches!(ty, resolved::Type::Path(path)
        if path.name == "Self" && matches!(path.target, resolved::Target::Parameter))
}

/// Each associated type an item header names exists, and is keyed by the
/// trait declaring it, as Rust resolves it: `T::Output` of the one trait
/// bounding `T` that declares `Output`, `Self::Output` of the trait being
/// declared, `Square::Output` of the one impl for `Square` giving it, and
/// `<T as Shape>::Output` of `Shape`. Two candidate traits are ambiguous,
/// as in Rust. A std trait the crate names and doesn't declare itself
/// (`std_traits`) declares std's: `T::Err` of `T: FromStr`.
///
/// Each function's failure is an item's that `past` may go on past. The
/// traits and impls of `context`, a program `items` join
/// (`Program::append_piece`), are read beside theirs, and only `items`
/// are resolved.
fn resolve_projections(
    (context, items): (&[item::Shell], &mut [item::Shell]),
    std_traits: &BTreeMap<ImmutableString, item::Trait>,
    host: &host::Registry,
    past: &mut Past<'_>,
) -> Result<(), LocatedError> {
    let associated = |declared: &item::Trait| -> Box<[ImmutableString]> {
        declared
            .associated
            .iter()
            .map(|name| name.text.clone())
            .collect()
    };
    let mut declared: BTreeMap<ImmutableString, Box<[ImmutableString]>> = context
        .iter()
        .chain(items.iter())
        .filter_map(|shell| match &shell.kind {
            item::Kind::Trait(declared) => Some((declared.name.text.clone(), associated(declared))),
            _ => None,
        })
        .collect();
    for (name, std_trait) in std_traits {
        declared
            .entry(name.clone())
            .or_insert_with(|| associated(std_trait));
    }
    // Each program trait's supertraits, as it writes them.
    let supertraits: BTreeMap<ImmutableString, Vec<ImmutableString>> = context
        .iter()
        .chain(items.iter())
        .filter_map(|shell| match &shell.kind {
            item::Kind::Trait(declared) => Some((
                declared.name.text.clone(),
                declared
                    .supertraits
                    .1
                    .iter()
                    .map(|name| name.text.clone())
                    .collect(),
            )),
            _ => None,
        })
        .collect();
    // A bound and each trait it elaborates to, as rustc reads a bound: a
    // program trait's supertraits, and a crate trait's as its header
    // records them.
    let elaborated = |bounds: Vec<ImmutableString>| {
        let mut traits = bounds;
        let mut at = 0;
        while let Some(trait_name) = traits.get(at).cloned() {
            at += 1;
            let more = supertraits
                .get(&trait_name)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .chain(crate_trait_supertraits(host, &trait_name));
            for supertrait in more {
                if !traits.contains(&supertrait) {
                    traits.push(supertrait);
                }
            }
        }
        traits
    };
    // The traits bounding each associated type (`type A: Program;`), whose
    // own associated types a projection of it names (`<T::A as
    // Program>::State`).
    let item_bounds: BTreeMap<(ImmutableString, ImmutableString), Vec<ImmutableString>> = context
        .iter()
        .chain(items.iter())
        .filter_map(|shell| match &shell.kind {
            item::Kind::Trait(declared) => Some(declared),
            _ => None,
        })
        .flat_map(|declared| {
            declared
                .associated
                .iter()
                .zip(declared.associated_bounds.iter())
                .map(|(name, (_, traits))| {
                    (
                        (declared.name.text.clone(), name.text.clone()),
                        traits.iter().map(|bound| bound.text.clone()).collect(),
                    )
                })
        })
        .collect();
    let mut implemented: BTreeMap<(type_def::Id, ImmutableString), Vec<ImmutableString>> =
        BTreeMap::new();
    for shell in context.iter().chain(items.iter()) {
        let item::Kind::Impl(item) = &shell.kind else {
            continue;
        };
        let (
            Some(item::TraitImpl::User {
                name: trait_name, ..
            }),
            resolved::Type::Path(owner),
        ) = (&item.trait_, &item.owner)
        else {
            continue;
        };
        let resolved::Target::Script { definition, .. } = &owner.target else {
            continue;
        };
        for (name, _) in &item.associated {
            implemented
                .entry((*definition, name.text.clone()))
                .or_default()
                .push(trait_name.text.clone());
        }
    }
    fn walk(
        ty: &mut resolved::Type,
        find: &mut dyn FnMut(&resolved::Type, &resolved::Path) -> Result<ImmutableString, Error>,
    ) -> Result<(), Error> {
        match ty {
            resolved::Type::Unit(_) => Ok(()),
            resolved::Type::Tuple { members, .. } => {
                members.iter_mut().try_for_each(|member| walk(member, find))
            }
            resolved::Type::Reference { target, .. } => walk(target, find),
            resolved::Type::Path(path) => {
                if let resolved::Target::Projection(base, _) = &mut path.target {
                    walk(base, find)?;
                }
                let found = match &path.target {
                    resolved::Target::Projection(base, _) => Some(find(base, path)?),
                    _ => None,
                };
                if let (Some(found), resolved::Target::Projection(_, trait_name)) =
                    (found, &mut path.target)
                {
                    *trait_name = Some(found);
                }
                path.arguments
                    .iter_mut()
                    .try_for_each(|argument| match argument {
                        resolved::Argument::Type(ty) => walk(ty, find),
                        resolved::Argument::Lifetime(_) => Ok(()),
                    })
            }
        }
    }
    let resolve_item = |generics: &[item::Generic],
                        own_traits: &[ImmutableString],
                        types: &mut dyn Iterator<Item = &mut resolved::Type>|
     -> Result<(), Error> {
        let mut find =
            |base: &resolved::Type, path: &resolved::Path| -> Result<ImmutableString, Error> {
                let resolved::Target::Projection(_, written) = &path.target else {
                    unreachable!("only projections are resolved");
                };
                let resolved::Type::Path(base_path) = base else {
                    return Err(Error::UnsupportedNominalSyntax {
                        construct: "an associated type of a type other than a generic parameter \
                                or a script type"
                            .into(),
                        source: path.span,
                    });
                };
                // A crate trait declares the associated types its header
                // names, as iced's `container::Catalog` declares `Class`.
                let declares = |trait_name: &ImmutableString| {
                    declared
                        .get(trait_name)
                        .is_some_and(|names| names.contains(&path.name))
                        || crate_trait_associated(host, trait_name)
                            .is_some_and(|associated| associated.contains(&path.name))
                };
                let candidates: Vec<ImmutableString> = match &base_path.target {
                    // A trait's own associated types, then its supertraits'.
                    resolved::Target::Parameter if base_path.name == "Self" => own_traits
                        .iter()
                        .find(|own| declares(own))
                        .cloned()
                        .into_iter()
                        .collect(),
                    // A parameter's bounds and their supertraits, as `S::Item`
                    // of `S: Core` with `trait Core: Sip` is `Sip`'s.
                    resolved::Target::Parameter => elaborated(
                        generics
                            .iter()
                            .filter(|generic| generic.name.text == base_path.name)
                            .flat_map(|generic| {
                                generic
                                    .traits
                                    .iter()
                                    .map(|name| name.text.clone())
                                    .chain(generic.native_traits.iter().cloned())
                            })
                            .collect(),
                    )
                    .into_iter()
                    .filter(declares)
                    .collect(),
                    resolved::Target::Script { definition, .. } => implemented
                        .get(&(*definition, path.name.clone()))
                        .cloned()
                        .unwrap_or_default(),
                    // `<T::A as Program>::State`: a trait bounding `T::A`.
                    resolved::Target::Projection(_, Some(owner)) => item_bounds
                        .get(&(owner.clone(), base_path.name.clone()))
                        .into_iter()
                        .flatten()
                        .filter(|bound| declares(bound))
                        .cloned()
                        .collect(),
                    // A crate trait's associated type of a builtin or crate
                    // type, as `<f32 as Num>::FromStrRadixErr`: the crate's
                    // impl header gives it at lowering (D1128.2).
                    resolved::Target::Builtin | resolved::Target::Host { .. } => written
                        .iter()
                        .filter(|written| {
                            crate_trait_associated(host, written)
                                .is_some_and(|associated| associated.contains(&path.name))
                        })
                        .cloned()
                        .collect(),
                    _ => Vec::new(),
                };
                // A crate trait written by any of its paths is the bound's.
                // One written through a module its crate body imports, as
                // iced_widget's `combo_box` writes `<Theme as
                // text_input::Catalog>::Class` beside `menu::Catalog`, is the
                // one bound whose path ends as it is written.
                let named = written.as_ref().and_then(|written| {
                    if let Some(identity) = crate_trait_identity(host, written) {
                        return candidates.iter().find(|candidate| {
                            crate_trait_identity(host, candidate) == Some(identity)
                        });
                    }
                    let written = written.split("::").collect::<Vec<_>>();
                    let named = candidates.iter().filter(|candidate| {
                        let candidate = candidate.split("::").collect::<Vec<_>>();
                        candidate.ends_with(&written) || written.ends_with(&candidate)
                    });
                    written_bound(named, generics, &base_path.name)
                });
                match (written, &candidates[..]) {
                    (Some(written), _) if candidates.contains(written) => Ok(written.clone()),
                    (Some(_), _) if let Some(named) = named => Ok(named.clone()),
                    (None, [found]) => Ok(found.clone()),
                    (None, [first, second, ..]) => Err(Error::InvalidMethodSignature {
                        owner: base_path.name.clone(),
                        method: path.name.clone(),
                        reason: format!(
                            "is an ambiguous associated type: both `{first}` and `{second}` \
                         declare `{name}`; write `<{base} as {first}>::{name}`",
                            name = path.name,
                            base = base_path.name,
                        )
                        .into(),
                        signature: path.span,
                    }),
                    (written, _) => Err(Error::UnknownMember {
                        owner: match written {
                            Some(written) => format!("<{} as {written}>", base_path.name).into(),
                            None => base_path.name.clone(),
                        },
                        member: path.name.clone(),
                        reference: path.span,
                    }),
                }
            };
        for ty in types {
            walk(ty, &mut find)?;
        }
        Ok(())
    };
    fn signature(function: &mut item::Function) -> impl Iterator<Item = &mut resolved::Type> {
        function
            .parameters
            .iter_mut()
            .map(|parameter| &mut parameter.ty)
            .chain(function.output.iter_mut())
            .chain(
                function
                    .generics
                    .iter_mut()
                    .filter_map(|generic| generic.fixed.as_mut()),
            )
    }
    for shell in items.iter_mut() {
        let source = shell.source;
        let located = |resolved: Result<(), Error>| {
            resolved.map_err(|error| LocatedError::primary(source, error))
        };
        let resolved = match &mut shell.kind {
            item::Kind::Function(function) => {
                let generics = function.generics.clone();
                let mut unwritten = Unwritten::of(&generics);
                let resolved = resolve_item(
                    &generics,
                    &[],
                    &mut signature(function).chain(unwritten.projections()),
                );
                resolved.map(|()| unwritten.settle_function(function))
            }
            item::Kind::Impl(item) => {
                let impl_generics = item.generics.clone();
                for function in item.functions.iter_mut() {
                    let generics = impl_generics
                        .iter()
                        .chain(function.generics.iter())
                        .cloned()
                        .collect::<Vec<_>>();
                    let mut unwritten = Unwritten::of(&function.generics);
                    let resolved = resolve_item(
                        &generics,
                        &[],
                        &mut signature(function).chain(unwritten.projections()),
                    );
                    past.item(located(
                        resolved.map(|()| unwritten.settle_function(function)),
                    ))?;
                }
                let mut unwritten = Unwritten::of(&impl_generics);
                // The Self type too, which may name a parameter's associated
                // type, as iced's `impl<Message, Theme, Renderer>
                // Overlay<Message, Theme, Renderer> for AutoScrollIcon<'_,
                // Theme::Class<'_>> where Theme: Catalog`.
                let resolved = resolve_item(
                    &impl_generics,
                    &[],
                    &mut item
                        .associated
                        .iter_mut()
                        .map(|(_, ty)| ty)
                        .chain(std::iter::once(&mut item.owner))
                        .chain(unwritten.projections()),
                );
                resolved.map(|()| {
                    // Each method's lifetimes hold its impl's outlives bounds.
                    let renamed = unwritten.settle(&mut item.generics);
                    for function in item.functions.iter_mut() {
                        rename(&mut [], &mut function.lifetimes.bounds, &renamed);
                    }
                })
            }
            item::Kind::Trait(declared) => {
                let own = std::iter::once(declared.name.text.clone())
                    .chain(declared.supertraits.1.iter().map(|name| name.text.clone()))
                    .collect::<Vec<_>>();
                declared
                    .functions
                    .iter_mut()
                    .try_for_each(|function| {
                        let generics = function.generics.clone();
                        let mut unwritten = Unwritten::of(&generics);
                        let resolved = resolve_item(
                            &generics,
                            &own,
                            &mut signature(function).chain(unwritten.projections()),
                        );
                        resolved.map(|()| unwritten.settle_function(function))
                    })
                    .and_then(|()| {
                        // `Self::For` of `type Fore: Iterator<Item = Self::For>;`.
                        resolve_item(
                            &[],
                            &own,
                            &mut declared
                                .associated_equalities
                                .iter_mut()
                                .flat_map(|equalities| equalities.iter_mut())
                                .map(|(_, _, ty)| ty),
                        )
                    })
            }
            item::Kind::Struct(item) => {
                let generics = item.generics.clone();
                let mut unwritten = Unwritten::of(&generics);
                let resolved = resolve_item(
                    &generics,
                    &[],
                    &mut item
                        .fields
                        .iter_mut()
                        .map(|field| &mut field.ty)
                        .chain(unwritten.projections()),
                );
                resolved.map(|()| {
                    let renamed = unwritten.settle(&mut item.generics);
                    rename(&mut item.where_bounds, &mut item.regions.bounds, &renamed);
                })
            }
            item::Kind::Enum(item) => {
                let generics = item.generics.clone();
                let mut unwritten = Unwritten::of(&generics);
                let resolved = resolve_item(
                    &generics,
                    &[],
                    &mut item
                        .variants
                        .iter_mut()
                        .flat_map(|variant| variant.payload.iter_mut())
                        .chain(unwritten.projections()),
                );
                resolved.map(|()| {
                    let renamed = unwritten.settle(&mut item.generics);
                    rename(&mut item.where_bounds, &mut item.regions.bounds, &renamed);
                })
            }
            item::Kind::Use(_) => Ok(()),
        };
        past.item(located(resolved))?;
    }
    Ok(())
}

/// The declared bounds of a program trait's associated type, by the trait
/// and the type's name, that a bound by the trait implies of the
/// parameter's projection: `Default` of `P::State` for `P: Program` of
/// `trait Program { type State: Default; }` (D1138.2).
struct ItemBounds(BTreeMap<(ImmutableString, ImmutableString), ItemBound>);

struct ItemBound {
    bounds: rawr_runtime::capability::Set,
    traits: Box<[rawr_runtime::item::Name]>,
    arguments: Box<[item::TraitArgument]>,
}

impl ItemBounds {
    /// Each of the program's traits' associated types whose bounds a body
    /// reads its values by. An iterator's or a callable's are rawr's own
    /// types (`erase_fn_bounds`, T379), and a type with equalities is read
    /// through them, so neither is one.
    fn of<'i>(items: impl Iterator<Item = &'i item::Shell>) -> Self {
        let mut bounds = BTreeMap::new();
        for shell in items {
            let item::Kind::Trait(declared) = &shell.kind else {
                continue;
            };
            if declared.declaration.is_some() {
                continue;
            }
            for (index, name) in declared.associated.iter().enumerate() {
                let Some((capabilities, traits)) = declared.associated_bounds.get(index) else {
                    continue;
                };
                let equalities = declared
                    .associated_equalities
                    .get(index)
                    .is_some_and(|equalities| !equalities.is_empty());
                let erased = traits.iter().any(|bound| {
                    matches!(
                        bound.text.rsplit("::").next().unwrap_or_default(),
                        "Iterator"
                            | "IntoIterator"
                            | "DoubleEndedIterator"
                            | "ExactSizeIterator"
                            | "Fn"
                            | "FnMut"
                            | "FnOnce"
                    )
                }) || capabilities.contains(rawr_runtime::capability::Kind::Iterator);
                let directing = capabilities.iter().any(|kind| {
                    !matches!(
                        kind,
                        rawr_runtime::capability::Kind::Send
                            | rawr_runtime::capability::Kind::Static
                    )
                }) || !traits.is_empty();
                if equalities || erased || !directing {
                    continue;
                }
                bounds.insert(
                    (declared.name.text.clone(), name.text.clone()),
                    ItemBound {
                        bounds: *capabilities,
                        traits: traits.clone(),
                        arguments: declared
                            .associated_bound_arguments
                            .get(index)
                            .cloned()
                            .unwrap_or_default(),
                    },
                );
            }
        }
        Self(bounds)
    }

    /// `generics` with each projection of a parameter whose bound declares
    /// item bounds bounded by them, as rustc implies them: the parameter a
    /// `where P::State: Default` lifts (`lift_where_bounds`), which the
    /// caller fills and an instance takes at its type. A projection a bound
    /// fixes to a type (`P: Program<State = Vec<i64>>`) is that type's.
    fn imply(&self, generics: &mut Box<[item::Generic]>) {
        if self.0.is_empty() {
            return;
        }
        let mut all = generics.to_vec();
        for owner in 0..all.len() {
            let base = all[owner].name.clone();
            let traits = all[owner].traits.clone();
            for trait_name in traits.iter() {
                for ((declaring, associated), implied) in &self.0 {
                    if *declaring != trait_name.text {
                        continue;
                    }
                    let base_ty = resolved::Type::Path(resolved::Path {
                        name: base.text.clone(),
                        target: resolved::Target::Parameter,
                        arguments: Box::default(),
                        span: base.span,
                    });
                    let arguments = implied
                        .arguments
                        .iter()
                        .map(|(name, types)| {
                            let types = types
                                .iter()
                                .map(|ty| {
                                    substitute_parameters(ty, &[("Self".into(), base_ty.clone())])
                                })
                                .collect();
                            (name.clone(), types)
                        })
                        .collect::<Vec<_>>();
                    let named = all[owner]
                        .projections
                        .iter()
                        .find(|(bound, name, _)| {
                            bound.text == *declaring && name.text == *associated
                        })
                        .map(|(_, _, ty)| ty.clone());
                    let lifted = match named {
                        Some(resolved::Type::Path(resolved::Path {
                            name,
                            target: resolved::Target::Parameter,
                            arguments,
                            ..
                        })) if arguments.is_empty() => {
                            all.iter().position(|generic| generic.name.text == name)
                        }
                        Some(_) => None,
                        None => {
                            let name = rawr_runtime::item::Name {
                                text: rawr_runtime::item::type_ref::projection_parameter(
                                    &base.text, declaring, associated,
                                )
                                .as_str()
                                .into(),
                                span: base.span,
                            };
                            let mut equalities = all[owner].projections.to_vec();
                            equalities.push((
                                rawr_runtime::item::Name {
                                    text: declaring.clone(),
                                    span: trait_name.span,
                                },
                                rawr_runtime::item::Name {
                                    text: associated.clone(),
                                    span: base.span,
                                },
                                resolved::Type::Path(resolved::Path {
                                    name: name.text.clone(),
                                    target: resolved::Target::Parameter,
                                    arguments: Box::default(),
                                    span: base.span,
                                }),
                            ));
                            all[owner].projections = equalities.into_boxed_slice();
                            all.push(item::Generic {
                                name,
                                bounds: rawr_runtime::capability::Set::new(),
                                written: Box::default(),
                                traits: Box::default(),
                                written_traits: Box::default(),
                                projections: Box::default(),
                                trait_arguments: Box::default(),
                                default: None,
                                host: false,
                                crate_bounds: Box::default(),
                                native_traits: Box::default(),
                                lifted: true,
                                constant: None,
                                fixed: None,
                                position_defaults: Box::default(),
                            });
                            Some(all.len() - 1)
                        }
                    };
                    let Some(lifted) = lifted else {
                        continue;
                    };
                    let generic = &mut all[lifted];
                    generic.bounds = rawr_runtime::capability::Set::from_explicit(
                        generic.bounds.iter().chain(implied.bounds.iter()),
                    );
                    let mut traits = generic.traits.to_vec();
                    for bound in implied.traits.iter() {
                        if !traits.iter().any(|own| own.text == bound.text) {
                            traits.push(bound.clone());
                        }
                    }
                    generic.traits = traits.into_boxed_slice();
                    let mut own = generic.trait_arguments.to_vec();
                    for argument in arguments {
                        if !own.contains(&argument) {
                            own.push(argument);
                        }
                    }
                    generic.trait_arguments = own.into_boxed_slice();
                }
            }
        }
        *generics = all.into_boxed_slice();
    }
}

/// Each function's parameters with their projections' implied item bounds
/// ([`ItemBounds::imply`]), of `items` alone; the traits of `context`, a
/// program they join, are read too.
fn imply_item_bounds((context, items): (&[item::Shell], &mut [item::Shell])) {
    let bounds = ItemBounds::of(context.iter().chain(items.iter()));
    for shell in items.iter_mut() {
        match &mut shell.kind {
            item::Kind::Function(function) => bounds.imply(&mut function.generics),
            item::Kind::Impl(item) => {
                for function in item.functions.iter_mut() {
                    bounds.imply(&mut function.generics);
                }
            }
            item::Kind::Trait(declared) => {
                for function in declared.functions.iter_mut() {
                    bounds.imply(&mut function.generics);
                }
            }
            _ => {}
        }
    }
}

/// The type a struct or enum declaration named `name` declares, at its own
/// lifetimes and parameters: what `Self` is in its fields, as rustc reads
/// `Sequence(Vec<Self>)` of `enum Edit<'a, T>` as `Vec<Edit<'a, T>>`.
fn own_type(
    name: &rawr_runtime::item::Name,
    generics: &[rawr_runtime::item::GenericParam],
    lifetimes: &rawr_runtime::item::Lifetimes,
) -> rawr_runtime::item::type_ref::Segment {
    use rawr_runtime::item::type_ref::{Argument, Lifetime, Path, Segment, Type};
    let span = name.span;
    let lifetimes = lifetimes.params.iter().map(|lifetime| {
        Argument::Lifetime(Lifetime {
            name: lifetime.clone(),
            span,
        })
    });
    let parameters = generics.iter().map(|generic| {
        Argument::Type(Type::Path(Path {
            segments: Box::new([Segment {
                name: generic.name.clone(),
                arguments: Box::default(),
                span,
            }]),
            span,
            global: false,
        }))
    });
    Segment {
        name: name.clone(),
        arguments: lifetimes.chain(parameters).collect(),
        span,
    }
}

/// `ty`, a field's type, with each `Self` the declaration's own type `own`
/// at the place `Self` is written (`own_type`).
fn own_self(
    ty: &mut rawr_runtime::item::type_ref::Type,
    own: &rawr_runtime::item::type_ref::Segment,
) {
    use rawr_runtime::item::type_ref::{Argument, Type};
    match ty {
        Type::Path(path) => {
            if let [segment] = &mut *path.segments
                && segment.name.text == "Self"
                && segment.arguments.is_empty()
            {
                let span = segment.span;
                *segment = own.clone();
                segment.span = span;
                segment.name.span = span;
                return;
            }
            for segment in path.segments.iter_mut() {
                for argument in segment.arguments.iter_mut() {
                    if let Argument::Type(ty) = argument {
                        own_self(ty, own);
                    }
                }
            }
        }
        Type::Tuple { members, .. } => {
            for member in members.iter_mut() {
                own_self(member, own);
            }
        }
        Type::Reference { target, .. } => own_self(target, own),
        Type::Unit(_) => {}
    }
}

/// The equalities among a list of generic parameters that `where` bounds
/// wrote without their traits (`K::Owned: 'static` of `K: ToOwned`), each
/// with the projection `resolve_projections` finds the trait of, as it
/// finds a signature's `K::Owned`: from the traits that `K`'s bounds name,
/// as rustc resolves their paths, std's from the std table (D711).
struct Unwritten(Vec<UnwrittenEquality>);

struct UnwrittenEquality {
    /// The parameter whose bound it is: `K`.
    owner: usize,
    /// Its place among the parameter's equalities.
    equality: usize,
    /// `K::Owned`, of no trait until it is resolved.
    projection: resolved::Type,
}

impl Unwritten {
    fn of(generics: &[item::Generic]) -> Self {
        let mut unwritten = Vec::new();
        for (owner, generic) in generics.iter().enumerate() {
            for (equality, (trait_name, name, _)) in generic.projections.iter().enumerate() {
                if trait_name.text != rawr_runtime::item::type_ref::UNWRITTEN_TRAIT {
                    continue;
                }
                let base = resolved::Type::Path(resolved::Path {
                    name: generic.name.text.clone(),
                    target: resolved::Target::Parameter,
                    arguments: Box::default(),
                    span: generic.name.span,
                });
                unwritten.push(UnwrittenEquality {
                    owner,
                    equality,
                    projection: resolved::Type::Path(resolved::Path {
                        name: name.text.clone(),
                        target: resolved::Target::Projection(Box::new(base), None),
                        arguments: Box::default(),
                        span: name.span,
                    }),
                });
            }
        }
        Self(unwritten)
    }

    fn projections(&mut self) -> impl Iterator<Item = &mut resolved::Type> {
        self.0.iter_mut().map(|unwritten| &mut unwritten.projection)
    }

    /// `function`'s parameters and outlives bounds, settled ([`Self::settle`]).
    fn settle_function(self, function: &mut item::Function) {
        let renamed = self.settle(&mut function.generics);
        rename(&mut [], &mut function.lifetimes.bounds, &renamed);
    }

    /// `generics` with each equality given the trait its projection
    /// resolved to, and the parameter lifted for it named for that trait,
    /// as rustc prints `<K as ToOwned>::Owned`: each lifted parameter's old
    /// name and new.
    fn settle(self, generics: &mut [item::Generic]) -> Vec<(ImmutableString, ImmutableString)> {
        let mut renamed = Vec::new();
        for UnwrittenEquality {
            owner,
            equality,
            projection,
        } in self.0
        {
            let resolved::Type::Path(resolved::Path {
                target: resolved::Target::Projection(_, Some(found)),
                ..
            }) = projection
            else {
                unreachable!("`resolve_projections` gives each projection its trait or fails");
            };
            let generic = &mut generics[owner];
            let mut equalities = generic.projections.to_vec();
            let (trait_name, name, lifted) = &mut equalities[equality];
            if let resolved::Type::Path(lifted) = lifted {
                let settled =
                    ImmutableString::from(rawr_runtime::item::type_ref::projection_parameter(
                        &generic.name.text,
                        &found,
                        &name.text,
                    ));
                renamed.push((
                    std::mem::replace(&mut lifted.name, settled.clone()),
                    settled,
                ));
            }
            trait_name.text = found;
            generic.projections = equalities.into_boxed_slice();
        }
        rename(generics, &mut [], &renamed);
        renamed
    }
}

/// Each parameter of `generics` and each outlives bound of `bounds` named
/// by an old name in `renamed`, by its new name.
fn rename(
    generics: &mut [item::Generic],
    bounds: &mut [(ImmutableString, ImmutableString)],
    renamed: &[(ImmutableString, ImmutableString)],
) {
    let new = |old: &ImmutableString| {
        renamed
            .iter()
            .find(|(from, _)| from == old)
            .map(|(_, to)| to.clone())
    };
    for generic in generics {
        if let Some(to) = new(&generic.name.text) {
            generic.name.text = to;
        }
    }
    for (longer, _) in bounds {
        if let Some(to) = new(longer) {
            *longer = to;
        }
    }
}

/// `ty` with the trait parameter `Self` replaced by `owner`, and `Self::Name`
/// by the impl's associated type `Name` in `associated`.
fn substitute_self(
    ty: &resolved::Type,
    owner: &resolved::Type,
    associated: &[(rawr_runtime::item::Name, resolved::Type)],
    trait_name: &ImmutableString,
) -> resolved::Type {
    match ty {
        _ if is_self(ty) => owner.clone(),
        resolved::Type::Path(path)
            if let resolved::Target::Projection(base, projected) = &path.target =>
        {
            if is_self(base)
                && projected
                    .as_ref()
                    .is_none_or(|projected| projected == trait_name)
                && let Some((_, bound)) = associated.iter().find(|(name, _)| name.text == path.name)
            {
                return bound.clone();
            }
            resolved::Type::Path(resolved::Path {
                target: resolved::Target::Projection(
                    Box::new(substitute_self(base, owner, associated, trait_name)),
                    projected.clone(),
                ),
                ..path.clone()
            })
        }
        resolved::Type::Path(path) => resolved::Type::Path(resolved::Path {
            arguments: path
                .arguments
                .iter()
                .map(|argument| match argument {
                    resolved::Argument::Type(ty) => {
                        resolved::Argument::Type(substitute_self(ty, owner, associated, trait_name))
                    }
                    resolved::Argument::Lifetime(span) => resolved::Argument::Lifetime(*span),
                })
                .collect(),
            ..path.clone()
        }),
        resolved::Type::Tuple { members, span } => resolved::Type::Tuple {
            members: members
                .iter()
                .map(|member| substitute_self(member, owner, associated, trait_name))
                .collect(),
            span: *span,
        },
        resolved::Type::Reference {
            mutable,
            lifetime,
            target,
            span,
        } => resolved::Type::Reference {
            mutable: *mutable,
            lifetime: *lifetime,
            target: Box::new(substitute_self(target, owner, associated, trait_name)),
            span: *span,
        },
        resolved::Type::Unit(span) => resolved::Type::Unit(*span),
    }
}

/// `ty` with each projection of `owner` (`Self::Name`, `Owner::Name`) of a
/// trait `implemented` accepts written as the type the impl's
/// `associated` gives it.
fn given_projections(
    ty: &resolved::Type,
    owner: &resolved::Type,
    associated: &[(rawr_runtime::item::Name, resolved::Type)],
    implemented: impl Fn(&ImmutableString) -> bool + Copy,
) -> resolved::Type {
    let given = |ty| given_projections(ty, owner, associated, implemented);
    match ty {
        resolved::Type::Path(path)
            if let resolved::Target::Projection(base, projected) = &path.target
                && (is_self(base) || canonical_type_name(base) == canonical_type_name(owner))
                && projected.as_ref().is_none_or(implemented)
                && let Some((_, bound)) =
                    associated.iter().find(|(name, _)| name.text == path.name) =>
        {
            bound.clone()
        }
        resolved::Type::Path(path) => resolved::Type::Path(resolved::Path {
            arguments: path
                .arguments
                .iter()
                .map(|argument| match argument {
                    resolved::Argument::Type(ty) => resolved::Argument::Type(given(ty)),
                    resolved::Argument::Lifetime(span) => resolved::Argument::Lifetime(*span),
                })
                .collect(),
            ..path.clone()
        }),
        resolved::Type::Tuple { members, span } => resolved::Type::Tuple {
            members: members.iter().map(given).collect(),
            span: *span,
        },
        resolved::Type::Reference {
            mutable,
            lifetime,
            target,
            span,
        } => resolved::Type::Reference {
            mutable: *mutable,
            lifetime: *lifetime,
            target: Box::new(given(target)),
            span: *span,
        },
        resolved::Type::Unit(span) => resolved::Type::Unit(*span),
    }
}

/// `ty` with each trait parameter in `parameters` replaced by its argument:
/// `T` by `i64` in `impl Convert<i64> for C`.
fn substitute_parameters(
    ty: &resolved::Type,
    parameters: &[(ImmutableString, resolved::Type)],
) -> resolved::Type {
    if parameters.is_empty() {
        return ty.clone();
    }
    match ty {
        resolved::Type::Path(path) if path.target == resolved::Target::Parameter => parameters
            .iter()
            .find(|(name, _)| *name == path.name)
            .map_or_else(|| ty.clone(), |(_, argument)| argument.clone()),
        // `&T` of `T = str` is `&str`, which `str` already is.
        resolved::Type::Reference {
            mutable: false,
            target,
            ..
        } if matches!(&**target, resolved::Type::Path(path)
            if path.target == resolved::Target::Parameter
                && parameters
                    .iter()
                    .any(|(name, argument)| *name == path.name && argument.is_str())) =>
        {
            substitute_parameters(target, parameters)
        }
        resolved::Type::Path(path) => resolved::Type::Path(resolved::Path {
            arguments: path
                .arguments
                .iter()
                .map(|argument| match argument {
                    resolved::Argument::Type(ty) => {
                        resolved::Argument::Type(substitute_parameters(ty, parameters))
                    }
                    resolved::Argument::Lifetime(span) => resolved::Argument::Lifetime(*span),
                })
                .collect(),
            target: match &path.target {
                resolved::Target::Projection(base, trait_name) => resolved::Target::Projection(
                    Box::new(substitute_parameters(base, parameters)),
                    trait_name.clone(),
                ),
                target => target.clone(),
            },
            ..path.clone()
        }),
        resolved::Type::Tuple { members, span } => resolved::Type::Tuple {
            members: members
                .iter()
                .map(|member| substitute_parameters(member, parameters))
                .collect(),
            span: *span,
        },
        resolved::Type::Reference {
            mutable,
            lifetime,
            target,
            span,
        } => resolved::Type::Reference {
            mutable: *mutable,
            lifetime: *lifetime,
            target: Box::new(substitute_parameters(target, parameters)),
            span: *span,
        },
        resolved::Type::Unit(span) => resolved::Type::Unit(*span),
    }
}

/// The functions `impl Trait for Owner` provides, as Rust checks them: each
/// one a member of the trait with the trait's signature (`Self` being the
/// owner), every required one present, and each provided one the impl does
/// not override taken from the trait's default (`true`: from the trait).
/// `associated` holds the impl's associated types and those of its
/// `supertraits`' impls for the owner.
fn trait_impl_functions(
    declared: &item::Trait,
    owner_name: &str,
    owner: &resolved::Type,
    functions: &[item::Function],
    associated: &[(rawr_runtime::item::Name, resolved::Type)],
    supertraits: &std::collections::BTreeSet<ImmutableString>,
    parameters: &[(ImmutableString, resolved::Type)],
    span: Span,
) -> Result<Vec<(item::Function, bool)>, Error> {
    // `Self` is the owner, and each trait parameter its argument.
    // The trait's parameters first, then `Self`: the owner may name a
    // parameter of the impl's that shares a trait parameter's name, as
    // `impl<T> From<[T; 2]> for Point<T>` does `From<T>`'s.
    let substitute = |ty: &resolved::Type| {
        substitute_self(
            &substitute_parameters(ty, parameters),
            owner,
            associated,
            &declared.name.text,
        )
    };
    // Each associated type the trait declares, and no other; a
    // supertrait's, which its impl gives (no span), is the owner's too.
    for (name, _) in associated {
        if name.span != Span::NONE
            && !declared
                .associated
                .iter()
                .any(|declared| declared.text == name.text)
        {
            return Err(Error::InvalidMethodSignature {
                owner: owner_name.into(),
                method: name.text.clone(),
                reason: format!("is not a member of trait `{}`", declared.name.text).into(),
                signature: name.span,
            });
        }
    }
    let receiver_kind = |function: &item::Function| {
        function.receiver.as_ref().map(|receiver| match receiver {
            rawr_runtime::item::Receiver::Shared(_) => 0,
            rawr_runtime::item::Receiver::Mutable(_) => 1,
            rawr_runtime::item::Receiver::Owned(_)
            | rawr_runtime::item::Receiver::OwnedMutable(_) => 2,
            // An impl's `self: Box<Self>` matches only its trait's.
            rawr_runtime::item::Receiver::Boxed { .. } => 3,
        })
    };
    let signature = |function: &item::Function, from_trait: bool| {
        let ty = |ty: &resolved::Type| {
            if from_trait {
                canonical_type_name(&substitute(ty))
            } else {
                // `&mut Self::Target` in a `DerefMut` impl is the type the
                // owner's `Deref` impl gives, as rustc normalizes it.
                canonical_type_name(&given_projections(ty, owner, associated, |trait_name| {
                    *trait_name == declared.name.text || supertraits.contains(trait_name)
                }))
            }
        };
        let parameters = function
            .parameters
            .iter()
            .map(|parameter| ty(&parameter.ty))
            .collect::<Vec<_>>();
        let output = function
            .output
            .as_ref()
            .map_or_else(|| "()".to_string(), ty);
        (
            receiver_kind(function),
            parameters,
            output,
            function.generics.len(),
            function.body.constant,
        )
    };
    let mut implemented = Vec::new();
    for function in functions {
        let Some(required) = declared
            .functions
            .iter()
            .find(|required| required.name.text == function.name.text)
        else {
            // A std trait's function whose signature rawr can't read yet:
            // the impl's own signature is what its uses check.
            if declared
                .std
                .is_some_and(|definition| std_trait::member(definition, &function.name.text))
            {
                implemented.push((function.clone(), false));
                continue;
            }
            return Err(Error::InvalidMethodSignature {
                owner: owner_name.into(),
                method: function.name.text.clone(),
                reason: format!("is not a member of trait `{}`", declared.name.text).into(),
                signature: function.name.span,
            });
        };
        // An impl may refine the trait's `impl Trait` output to a type
        // meeting its bounds (RFC 3245), which its body proves.
        let unrefined = match (&function.output, &required.output) {
            (Some(written), Some(declared)) => {
                Some(written.unrefined(&substitute(declared))).filter(|output| output != written)
            }
            _ => None,
        };
        let refined = match unrefined {
            Some(output) => std::borrow::Cow::Owned(item::Function {
                output: Some(output),
                ..function.clone()
            }),
            None => std::borrow::Cow::Borrowed(function),
        };
        if signature(&refined, false) != signature(required, true) {
            return Err(Error::InvalidMethodSignature {
                owner: owner_name.into(),
                method: function.name.text.clone(),
                reason: format!(
                    "has an incompatible type for trait `{}`: its signature differs from the \
                     trait's",
                    declared.name.text
                )
                .into(),
                signature: function.name.span,
            });
        }
        implemented.push((function.clone(), false));
    }
    let mut missing = declared
        .associated
        .iter()
        .filter(|required| {
            !associated
                .iter()
                .any(|(name, _)| name.text == required.text)
        })
        .map(|required| format!("`{}`", required.text))
        .collect::<Vec<_>>();
    for (required, provided) in declared.functions.iter().zip(declared.provided.iter()) {
        if functions
            .iter()
            .any(|function| function.name.text == required.name.text)
        {
            continue;
        }
        if !provided {
            missing.push(format!("`{}`", required.name.text));
            continue;
        }
        if !provided {
            continue;
        }
        // A std trait's default is std's to run, never lowered here,
        // unless rawr runs it from std's body (`std_trait::body`).
        if declared
            .std
            .is_some_and(|definition| std_trait::body(definition, &required.name.text).is_none())
        {
            continue;
        }
        // The default body, checked and lowered for this owner.
        let mut function = required.clone();
        for parameter in function.parameters.iter_mut() {
            parameter.ty = substitute(&parameter.ty);
        }
        function.output = function.output.as_ref().map(substitute);
        implemented.push((function, true));
    }
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Err(Error::StdPath {
            code: "E0046",
            message: format!("not all trait items implemented, missing: {missing}").into(),
            label: Some(format!("missing {missing} in implementation").into()),
            note: None,
            reference: span,
        });
    }
    Ok(implemented)
}

/// A field's or a payload's type that names one of the program's types
/// declaring lifetimes with none of them (`w: Wrapper` of `Wrapper<'a>`):
/// rustc's E0106, at the type's name.
fn elided_lifetimes(items: &[item::Shell]) -> Result<(), LocatedError> {
    let lifetimes = items
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Struct(own) => Some((own.definition, own.lifetimes)),
            item::Kind::Enum(own) => Some((own.definition, own.lifetimes)),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    for shell in items {
        let unnamed = match &shell.kind {
            item::Kind::Struct(own) => &own.unnamed,
            item::Kind::Enum(own) => &own.unnamed,
            _ => continue,
        };
        if let Some((_, span)) = unnamed
            .iter()
            .find(|(definition, _)| lifetimes.get(definition).is_some_and(|count| *count > 0))
        {
            return Err(LocatedError::primary(
                shell.source,
                Error::BorrowConflict {
                    code: "E0106",
                    message: "missing lifetime specifier".into(),
                    access: *span,
                    borrow: Span::NONE,
                },
            ));
        }
    }
    Ok(())
}

/// Each type `ty` names by one segment with no lifetime argument that
/// `types` says is one of the program's, with where its name is: one
/// declaring a lifetime leaves it out ([`elided_lifetimes`]). A function
/// type's or a trait object's own arguments may leave it out.
fn unnamed_lifetimes(
    ty: &rawr_runtime::item::type_ref::Type,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    unnamed: &mut Vec<(type_def::Id, Span)>,
) {
    use rawr_runtime::item::type_ref::{is_fn_type, Argument, Type, DYN_SEGMENT};
    match ty {
        Type::Unit(_) => {}
        Type::Tuple { members, .. } => {
            for member in members {
                unnamed_lifetimes(member, types, unnamed);
            }
        }
        Type::Reference { target, .. } => unnamed_lifetimes(target, types, unnamed),
        Type::Path(path) => {
            if path.segments.first().is_some_and(|segment| {
                is_fn_type(&segment.name.text) || segment.name.text == DYN_SEGMENT
            }) {
                return;
            }
            if let [segment] = &path.segments[..]
                && !segment
                    .arguments
                    .iter()
                    .any(|argument| matches!(argument, Argument::Lifetime(_)))
                && let Some(resolved::Target::Script { definition, .. }) =
                    types.get(segment.name.text.as_str())
            {
                unnamed.push((*definition, segment.name.span));
            }
            for argument in path
                .segments
                .iter()
                .flat_map(|segment| segment.arguments.iter())
            {
                if let Argument::Type(ty) = argument {
                    unnamed_lifetimes(ty, types, unnamed);
                }
            }
        }
    }
}

fn resolve_functions(items: &mut [item::Shell]) -> Result<(), LocatedError> {
    for shell in items {
        let item::Kind::Function(function) = &mut shell.kind else {
            continue;
        };
        validate_method_signature(None, function, true)
            .map_err(|error| LocatedError::primary(shell.source, error))?;
        function.body.lowering = item::Lowering::NominalFunction;
    }
    Ok(())
}

/// The type names in scope inside an item declaring generics (when it
/// declares any), and its parameters with their bounds.
type GenericScope = (
    Option<BTreeMap<ImmutableString, resolved::Target>>,
    Box<[item::Generic]>,
);

/// The type names in scope inside an item declaring `generics` (when it
/// declares any), and its parameters with their bounds. Rawr's bounds are
/// the built-in derivable traits; it has no user traits.
/// A [`GenericScope`] with the parameters lifted for a type's `where`
/// bounds on other types apart.
type BoundedScope = (
    Option<BTreeMap<ImmutableString, resolved::Target>>,
    Box<[item::Generic]>,
    Box<[item::Generic]>,
);

/// [`generic_scope`] of a type's `generics` and the parameters lifted for
/// its `where` bounds on other types, which name them: each resolved, the
/// lifted ones apart.
fn bounded_scope(
    generics: Box<[rawr_runtime::item::GenericParam]>,
    where_bounds: Box<[rawr_runtime::item::GenericParam]>,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<BoundedScope, Error> {
    let declared = generics.len();
    let all = generics
        .into_vec()
        .into_iter()
        .chain(where_bounds.into_vec())
        .collect();
    let (scope, resolved) = generic_scope(
        all,
        types,
        host,
        #[cfg(feature = "rust-import")]
        native,
    )?;
    let mut resolved = resolved.into_vec();
    let bounds = resolved.split_off(declared.min(resolved.len()));
    Ok((
        scope,
        resolved.into_boxed_slice(),
        bounds.into_boxed_slice(),
    ))
}

/// The one trait of `named`, those whose paths end as a projection's
/// trait is written, that the projection means. Where a supertrait the
/// bound elaborates to ends so too, as both iced_widget's `menu::Catalog`
/// and its supertrait `scrollable::Catalog` declare `Class`, it is the one
/// a bound of `parameter` among `generics` writes, the one in scope.
fn written_bound<'a>(
    named: impl Iterator<Item = &'a ImmutableString>,
    generics: &[item::Generic],
    parameter: &str,
) -> Option<&'a ImmutableString> {
    let named = named.collect::<Vec<_>>();
    if let [found] = named[..] {
        return Some(found);
    }
    let mut bound = named.into_iter().filter(|found| {
        generics
            .iter()
            .filter(|generic| generic.name.text == parameter)
            .any(|generic| {
                generic.traits.iter().any(|name| name.text == **found)
                    || generic.native_traits.contains(found)
            })
    });
    let found = bound.next()?;
    bound.next().is_none().then_some(found)
}

/// The path of each crate trait of `bounds`, written from the crate's
/// root (`item::Generic::native_traits`).
fn native_traits(
    bounds: &[rawr_runtime::item::type_ref::Path],
    host: &host::Registry,
) -> Box<[ImmutableString]> {
    bounds
        .iter()
        .filter(|bound| bound.segments.len() > 1)
        .map(|bound| {
            bound
                .segments
                .iter()
                .map(|segment| segment.name.text.as_str())
                .collect::<Vec<_>>()
                .join("::")
        })
        .filter(|path| crate_trait_associated(host, path).is_some())
        .map(ImmutableString::from)
        .collect()
}

/// The identity of the crate trait at `path`, when a facade has its header.
pub fn crate_trait_identity(host: &host::Registry, path: &str) -> Option<[u8; 32]> {
    #[cfg(feature = "rust-import")]
    {
        let parsed = host::path::Path::parse(path).ok()?;
        Some(host.trait_header(&parsed)?.identity())
    }
    #[cfg(not(feature = "rust-import"))]
    {
        let _ = (host, path);
        None
    }
}

/// The root through which a crate module run from source reaches a
/// dependency: the program's hidden dependency on it.
#[cfg(feature = "rust-import")]
const SOURCE_DEPENDENCY: &str = "__rawr_source_";

/// The traits rustc elaborates as supertraits of the crate trait at
/// `path`, each by its path, or a std trait by its known name, when a
/// facade has its header.
pub fn crate_trait_supertraits(host: &host::Registry, path: &str) -> Vec<ImmutableString> {
    #[cfg(feature = "rust-import")]
    {
        // A header names a supertrait from its crate's own root, as
        // `iced_widget::text_input::Catalog`: a trait the program reaches
        // through its hidden dependency on that crate is spelled through it
        // as the bound is (`__rawr_source_iced_widget::text_input::Catalog`).
        let hidden = path
            .split_once("::")
            .filter(|(root, _)| root.starts_with(SOURCE_DEPENDENCY))
            .is_some();
        let spelled = |supertrait: &ImmutableString| -> ImmutableString {
            let known = |path: &str| {
                host::path::Path::parse(path)
                    .ok()
                    .and_then(|parsed| host.trait_header(&parsed))
                    .is_some()
            };
            if !hidden || known(supertrait) {
                return supertrait.clone();
            }
            let through = format!("{SOURCE_DEPENDENCY}{supertrait}");
            if known(&through) {
                through.into()
            } else {
                supertrait.clone()
            }
        };
        host::path::Path::parse(path)
            .ok()
            .and_then(|parsed| host.trait_header(&parsed))
            .map(|header| {
                // A std trait by the name the program's items know it by.
                header
                    .supertraits()
                    .iter()
                    .map(|path| std_trait::printed(path).map_or_else(|| spelled(path), Into::into))
                    .collect()
            })
            .unwrap_or_default()
    }
    #[cfg(not(feature = "rust-import"))]
    {
        let _ = (host, path);
        Vec::new()
    }
}

/// The names of the associated types of the crate trait at `path`, when a
/// facade has its header.
pub fn crate_trait_associated(host: &host::Registry, path: &str) -> Option<Box<[ImmutableString]>> {
    #[cfg(feature = "rust-import")]
    {
        let parsed = host::path::Path::parse(path).ok()?;
        Some(host.trait_header(&parsed)?.associated().into())
    }
    #[cfg(not(feature = "rust-import"))]
    {
        let _ = (host, path);
        None
    }
}

fn generic_scope(
    generics: Box<[rawr_runtime::item::GenericParam]>,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &host::Registry,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<GenericScope, Error> {
    if generics.is_empty() {
        return Ok((None, Box::default()));
    }
    let mut scope = types.clone();
    let mut resolved = Vec::with_capacity(generics.len());
    let mut names = BTreeMap::new();
    let mut projections = Vec::with_capacity(generics.len());
    let mut arguments = Vec::with_capacity(generics.len());
    let mut defaults = Vec::with_capacity(generics.len());
    let mut fixed = Vec::with_capacity(generics.len());
    for parameter in generics.into_vec() {
        projections.push(parameter.projections);
        defaults.push(parameter.default);
        fixed.push(parameter.fixed);
        if let Some(previous_declaration) =
            names.insert(parameter.name.text.clone(), parameter.name.span)
        {
            return Err(Error::DuplicateMember {
                owner: ImmutableString::new(),
                member: parameter.name.text.clone(),
                declaration: parameter.name.span,
                previous_declaration,
            });
        }
        let (bounds, mut traits, mut trait_arguments) =
            resolve_bounds_with_arguments(&parameter.bounds)?;
        // A crate trait's bound, as a type's `Theme: Catalog` is, is
        // rustc's to prove (D629): the parameter keeps its path alone.
        let native_traits = native_traits(&parameter.bounds, host);
        let native_spans = parameter
            .bounds
            .iter()
            .filter(|bound| {
                let path = bound
                    .segments
                    .iter()
                    .map(|segment| segment.name.text.as_str())
                    .collect::<Vec<_>>()
                    .join("::");
                native_traits.iter().any(|native| native.as_str() == path)
            })
            .filter_map(|bound| bound.segments.last().map(|last| last.name.span))
            .collect::<Vec<_>>();
        let crate_named = traits
            .iter()
            .filter(|name| native_spans.contains(&name.span))
            .map(|name| name.text.clone())
            .collect::<Vec<_>>();
        traits = traits
            .into_vec()
            .into_iter()
            .filter(|name| !native_spans.contains(&name.span))
            .collect();
        trait_arguments.retain(|(trait_name, _)| !crate_named.contains(&trait_name.text));
        let written = parameter
            .bounds
            .iter()
            .filter_map(|bound| {
                let name = &bound.segments.last()?.name.text;
                let kind = match name.as_str() {
                    "Send" => rawr_runtime::capability::Kind::Send,
                    name => rawr_runtime::capability::Kind::from_name(name)?,
                };
                Some((kind, bound.span))
            })
            .collect();
        // Each trait's name is at its last segment.
        let written_traits = parameter
            .bounds
            .iter()
            .filter_map(|bound| {
                let last = &bound.segments.last()?.name;
                let name = traits.iter().find(|name| name.span == last.span)?;
                Some((name.text.clone(), bound.span))
            })
            .collect();
        arguments.push(trait_arguments);
        scope.insert(parameter.name.text.clone(), resolved::Target::Parameter);
        let constant = parameter
            .constant
            .map(|ty| {
                type_ref::resolve(
                    ty,
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )
            })
            .transpose()?;
        resolved.push(item::Generic {
            native_traits,
            constant,
            name: parameter.name,
            bounds,
            written,
            traits,
            written_traits,
            projections: Box::default(),
            trait_arguments: Box::default(),
            default: None,
            host: false,
            crate_bounds: Box::default(),
            lifted: parameter.lifted,
            fixed: None,
            position_defaults: Box::default(),
        });
    }
    // `trait Add<Rhs = Self>`: a default may name `Self` and the earlier
    // parameters. Their scope is made only for parameters that have one:
    // most have none, and the scope is every type the module names.
    if defaults.iter().any(Option::is_some) {
        let mut default_scope = scope.clone();
        default_scope
            .entry("Self".into())
            .or_insert(resolved::Target::Parameter);
        for (generic, default) in resolved.iter_mut().zip(defaults) {
            generic.default = default
                .map(|ty| {
                    type_ref::resolve(
                        ty,
                        &default_scope,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )
                })
                .transpose()?;
        }
    }
    // `T: Convert<U>`: each generic trait's arguments, with every parameter
    // in scope.
    for (generic, arguments) in resolved.iter_mut().zip(arguments) {
        let mut resolved_arguments = Vec::<item::TraitArgument>::new();
        for (trait_name, types) in arguments {
            let types = types
                .into_iter()
                .map(|ty| {
                    type_ref::resolve(
                        ty,
                        &scope,
                        host,
                        #[cfg(feature = "rust-import")]
                        native,
                    )
                })
                .collect::<Result<_, _>>()?;
            resolved_arguments.push((trait_name.text, types));
        }
        generic.trait_arguments = resolved_arguments.into_boxed_slice();
    }
    // `Vec<T>: Debug`: the type, with every parameter in scope.
    for (generic, fixed) in resolved.iter_mut().zip(fixed) {
        generic.fixed = fixed
            .map(|ty| {
                type_ref::resolve(
                    ty,
                    &scope,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )
            })
            .transpose()?;
    }
    // `T: Shape<Output = U>`: each equality's type, with every parameter in
    // scope.
    for (generic, projections) in resolved.iter_mut().zip(projections) {
        generic.projections = projections
            .into_vec()
            .into_iter()
            .map(|(trait_name, name, ty)| {
                type_ref::resolve(
                    ty,
                    &scope,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )
                .map(|ty| (trait_name, name, ty))
            })
            .collect::<Result<_, _>>()?;
    }
    Ok((Some(scope), resolved.into_boxed_slice()))
}

/// The arguments the user traits of a bound list take, unresolved:
/// `(Convert, [i64])` of `Convert<i64>`.
type BoundArguments = Vec<(
    rawr_runtime::item::Name,
    Vec<rawr_runtime::item::type_ref::Type>,
)>;

/// The capabilities and user traits of a bound list (`Clone + Shape`),
/// with each generic trait's type arguments.
fn resolve_bounds_with_arguments(
    bounds_written: &[rawr_runtime::item::type_ref::Path],
) -> Result<
    (
        rawr_runtime::capability::Set,
        Box<[rawr_runtime::item::Name]>,
        BoundArguments,
    ),
    Error,
> {
    let mut bounds = Vec::new();
    let mut traits = Vec::new();
    let mut trait_arguments = Vec::new();
    for bound in bounds_written {
        // `Send`, `Sync` and the other auto traits, bare or by their std
        // path. A `Send` bound refuses what rawr knows isn't `Send`, as an
        // `Rc` (`Parser::not_send`); the others ask nothing, as rustc
        // reads them for every type that has them.
        if rawr_runtime::parser::item::is_auto_trait(bound)
            || rawr_runtime::parser::item::is_sized_trait(bound)
        {
            if bound
                .segments
                .last()
                .is_some_and(|segment| segment.name.text.as_str() == "Send")
            {
                bounds.push(rawr_runtime::capability::Kind::Send);
            }
            continue;
        }

        // `Debug`, or `std::fmt::Debug` as Rust spells it in full.
        let kind = match &bound.segments[..] {
            [prefix @ .., segment]
                if segment.arguments.is_empty()
                    && prefix.iter().all(|module| {
                        module.arguments.is_empty()
                            && matches!(
                                module.name.text.as_str(),
                                "std"
                                    | "core"
                                    | "fmt"
                                    | "clone"
                                    | "cmp"
                                    | "default"
                                    | "marker"
                                    | "hash"
                            )
                    }) =>
            {
                rawr_runtime::capability::Kind::from_name(&segment.name.text)
            }
            _ => None,
        };
        // `PartialOrd: PartialEq` and `Ord: Eq`, as in Rust.
        match bound
            .segments
            .last()
            .map(|segment| segment.name.text.as_str())
        {
            Some("PartialOrd") if kind.is_none() => {
                bounds.push(rawr_runtime::capability::Kind::PartialEq)
            }
            Some("Ord") if kind.is_none() => bounds.extend([
                rawr_runtime::capability::Kind::PartialEq,
                rawr_runtime::capability::Kind::Eq,
            ]),
            _ => {}
        }
        let Some(kind) = kind else {
            // A user trait, by name; it is checked against the crate's
            // trait declarations once every item is resolved.
            if let [segment] = &bound.segments[..]
                && segment.arguments.is_empty()
            {
                traits.push(segment.name.clone());
                continue;
            }
            // `Convert<i64>` or `IntoView<'a, Message>`: a generic user
            // trait and its type arguments. Its lifetimes are the enclosing
            // impl's or fn's, which rawr erases as rustc's borrow check
            // has already judged them.
            if let [segment] = &bound.segments[..]
                && !matches!(segment.name.text.as_str(), "Fn" | "FnMut" | "FnOnce")
                && !rawr_runtime::item::type_ref::is_fn_type(&segment.name.text)
            {
                traits.push(segment.name.clone());
                let arguments = type_arguments(segment);
                if !arguments.is_empty() {
                    trait_arguments.push((segment.name.clone(), arguments));
                }
                continue;
            }
            if let Some(name) = std_path::trait_path(&bound.segments)
                && name_arguments_empty(&bound.segments)
            {
                traits.push(name);
                continue;
            }
            // A crate's trait by its module path, as `text::IntoFragment<'a>`
            // or `advanced::widget::Widget<M, T, R>`: the trait its last
            // segment names, checked as a trait of one segment is.
            if let [prefix @ .., last] = &bound.segments[..]
                && !prefix.is_empty()
                && prefix.iter().all(|module| module.arguments.is_empty())
            {
                traits.push(last.name.clone());
                let arguments = type_arguments(last);
                if !arguments.is_empty() {
                    trait_arguments.push((last.name.clone(), arguments));
                }
                continue;
            }
            return Err(Error::UnsupportedNominalSyntax {
                construct: "a trait bound path other than a built-in trait or a trait \
                            declared in the crate"
                    .into(),
                source: bound.span,
            });
        };
        bounds.push(kind);
        // `Copy` implies `Clone`, and `Eq` implies `PartialEq`, as in Rust.
        match kind {
            rawr_runtime::capability::Kind::Copy => {
                bounds.push(rawr_runtime::capability::Kind::Clone)
            }
            rawr_runtime::capability::Kind::Eq => {
                bounds.push(rawr_runtime::capability::Kind::PartialEq)
            }
            _ => {}
        }
    }
    Ok((
        rawr_runtime::capability::Set::from_explicit(bounds),
        traits.into_boxed_slice(),
        trait_arguments,
    ))
}

/// A bound segment's type arguments, without its lifetimes: `[Message]` of
/// `IntoView<'a, Message>`.
fn type_arguments(
    segment: &rawr_runtime::item::type_ref::Segment,
) -> Vec<rawr_runtime::item::type_ref::Type> {
    segment
        .arguments
        .iter()
        .filter_map(|argument| match argument {
            rawr_runtime::item::type_ref::Argument::Type(ty) => Some(ty.clone()),
            rawr_runtime::item::type_ref::Argument::Lifetime(_) => None,
        })
        .collect()
}

/// rustc's E0405 for a trait name nothing in scope declares.
pub fn unknown_trait(name: &rawr_runtime::item::Name) -> Error {
    Error::UnknownTrait {
        name: name.text.clone(),
        reference: name.span,
        imports: Box::default(),
    }
}

/// Whether a path's last segment writes no arguments.
fn name_arguments_empty(segments: &[rawr_runtime::item::type_ref::Segment]) -> bool {
    segments
        .last()
        .is_some_and(|last| last.arguments.is_empty())
}

/// The trait of `impl Trait for Type`: Rawr recognises `From<T>`, the
/// conversion `.into()` and `?` use.
fn resolve_trait(
    path: rawr_runtime::item::type_ref::Path,
    types: &BTreeMap<ImmutableString, resolved::Target>,
    host: &rawr_runtime::host::Registry,
    #[cfg(feature = "rust-import")] native: Option<native::Site<'_>>,
) -> Result<item::TraitImpl, Error> {
    let span = path.span;
    // `impl Trait for Type` of a trait declared in the crate, by name, or
    // of a facade trait script types may implement, by its declared name
    // through the scope (`impl component::Component<'a, M> for C`); an
    // unimported name is unknown once every item is resolved.
    // `impl Convert<i64> for C`: a generic trait's arguments. A std trait
    // the facade holds too is std's, by the name the program knows it by
    // (`std::io::Write`), below.
    if let Some(last) = path.segments.last()
        && (path.segments.len() == 1
            || std_path::trait_path(&path.segments).is_none()
                && type_ref::host_trait(&path, types, host).is_some_and(|definition| {
                    matches!(definition.shape(), host::type_def::Shape::Trait(_))
                }))
    {
        let arguments = last
            .arguments
            .iter()
            .filter_map(|argument| match argument {
                rawr_runtime::item::type_ref::Argument::Type(ty) => Some(type_ref::resolve(
                    ty.clone(),
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )),
                rawr_runtime::item::type_ref::Argument::Lifetime(_) => None,
            })
            .collect::<Result<_, _>>()?;
        return Ok(item::TraitImpl::User {
            name: last.name.clone(),
            arguments,
        });
    }
    // A std trait by its path: `std::fmt::Display`, `fmt::Write` after
    // `use std::fmt;`, `std::convert::From<T>`.
    if let Some(last) = path.segments.last()
        && let Some(name) = std_path::trait_path(&path.segments)
    {
        let arguments = last
            .arguments
            .iter()
            .filter_map(|argument| match argument {
                rawr_runtime::item::type_ref::Argument::Type(ty) => Some(type_ref::resolve(
                    ty.clone(),
                    types,
                    host,
                    #[cfg(feature = "rust-import")]
                    native,
                )),
                rawr_runtime::item::type_ref::Argument::Lifetime(_) => None,
            })
            .collect::<Result<_, _>>()?;
        return Ok(item::TraitImpl::User { name, arguments });
    }
    // `impl canvas::Program<Message> for Arc`: a dependency's trait, by its
    // path from the crate's root once `use`s are followed
    // (`package::qualify_opaque_bounds`). Native code calls the impl's
    // functions through the owner's proxy (D594).
    #[cfg(feature = "rust-import")]
    if let Some(last) = path.segments.last()
        && path.segments.len() > 1
        && path.segments[..path.segments.len() - 1]
            .iter()
            .all(|segment| segment.arguments.is_empty())
    {
        let qualified: ImmutableString = path
            .segments
            .iter()
            .map(|segment| segment.name.text.as_str())
            .collect::<Vec<_>>()
            .join("::")
            .into();
        let header = host::path::Path::parse(qualified.clone())
            .ok()
            .and_then(|parsed| {
                host.trait_header(&parsed)
                    .map(|header| header.path().to_string())
            });
        if let Some(trait_path) = header {
            let arguments = last
                .arguments
                .iter()
                .filter_map(|argument| match argument {
                    rawr_runtime::item::type_ref::Argument::Type(ty) => {
                        Some(type_ref::resolve(ty.clone(), types, host, native))
                    }
                    rawr_runtime::item::type_ref::Argument::Lifetime(_) => None,
                })
                .collect::<Result<_, _>>()?;
            let lifetime_names = last
                .arguments
                .iter()
                .filter_map(|argument| match argument {
                    rawr_runtime::item::type_ref::Argument::Lifetime(lifetime) => {
                        Some(lifetime.name.text.clone())
                    }
                    rawr_runtime::item::type_ref::Argument::Type(_) => None,
                })
                .collect::<Box<[_]>>();
            return Ok(item::TraitImpl::Native {
                path: trait_path.into(),
                name: last.name.clone(),
                arguments,
                lifetimes: lifetime_names.len(),
                lifetime_names,
            });
        }
        let error = Error::UnknownType {
            name: qualified.clone(),
            reference: span,
            path: false,
            imports: Box::default(),
        };
        if let Some(site) = native.filter(|site| site.missing_binding(host, &qualified)) {
            site.record(&error);
            return Err(error);
        }
        // A crate macro's `$crate::Trait` names a crate the program may not
        // name, through its hidden segment: the trait is a crate's, which
        // the next pass demands.
        if host::path::is_hidden(&qualified) {
            return Err(error);
        }
    }
    // A module path the crate's modules resolve is the trait's one segment
    // by now (`Resolver::write_trait_names`): any other names nothing, as
    // a type path through it would, which the package restates as rustc
    // does (E0433 through a module nothing names).
    // A path into std is std's trait or rustc's E0405 at its last segment.
    if let Some(last) = path.segments.last()
        && path.segments.len() > 1
        && path.segments[..path.segments.len() - 1]
            .iter()
            .all(|segment| segment.arguments.is_empty())
    {
        let name: ImmutableString = path
            .segments
            .iter()
            .map(|segment| segment.name.text.as_str())
            .collect::<Vec<_>>()
            .join("::")
            .into();
        std_path::check(
            &name,
            rawr_runtime::std_table::Namespace::Type,
            "trait",
            last.name.span,
        )?;
        return Err(Error::UnknownType {
            name,
            reference: span,
            path: false,
            imports: Box::default(),
        });
    }
    Err(Error::UnsupportedNominalSyntax {
        construct: "an `impl` of a trait path that names no crate or std trait".into(),
        source: span,
    })
}

/// `ty` with each `Self::Name` that names one of `associated`, an impl's
/// associated types, written as that type.
fn self_associated(
    ty: &mut rawr_runtime::item::type_ref::Type,
    associated: &[(rawr_runtime::item::Name, rawr_runtime::item::type_ref::Type)],
) {
    use rawr_runtime::item::type_ref::{Argument, Type};
    match ty {
        Type::Unit(_) => {}
        Type::Tuple { members, .. } => {
            for member in members.iter_mut() {
                self_associated(member, associated);
            }
        }
        Type::Reference { target, .. } => self_associated(target, associated),
        Type::Path(path) => {
            if let [first, second] = &path.segments[..]
                && first.name.text == "Self"
                && first.arguments.is_empty()
                && second.arguments.is_empty()
                && let Some((_, given)) = associated
                    .iter()
                    .find(|(name, _)| name.text == second.name.text)
            {
                *ty = given.clone();
                return;
            }
            for segment in path.segments.iter_mut() {
                for argument in segment.arguments.iter_mut() {
                    if let Argument::Type(argument) = argument {
                        self_associated(argument, associated);
                    }
                }
            }
        }
    }
}

/// The error for `dyn Trait` at `span` when the trait `declared` is not
/// dyn compatible by Rust's rules; `None` when it is.
pub fn dyn_incompatibility(
    declared: &item::Trait,
    bindings: &[ImmutableString],
    span: Span,
    traits: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
) -> Option<Error> {
    // Each supertrait must be dyn compatible too; `Clone`, `Copy` and
    // `Default` need `Self: Sized`, and `PartialEq`/`Eq` name `Self`.
    let name = &declared.name.text;
    let (bounds, supers) = &declared.supertraits;
    if declared.sized {
        return Some(Error::InvalidMethodSignature {
            owner: name.clone(),
            method: "Sized".into(),
            reason: format!(
                "the trait `{name}` is not dyn compatible, so `dyn {name}` is not a type: it \
                 requires `Self: Sized` (E0038)"
            )
            .into(),
            signature: span,
        });
    }
    if let Some(kind) = bounds.iter().find(|kind| {
        matches!(
            kind,
            rawr_runtime::capability::Kind::Clone
                | rawr_runtime::capability::Kind::Copy
                | rawr_runtime::capability::Kind::Default
                | rawr_runtime::capability::Kind::PartialEq
                | rawr_runtime::capability::Kind::Eq
        )
    }) {
        return Some(Error::InvalidMethodSignature {
            owner: name.clone(),
            method: kind.name().into(),
            reason: format!(
                "the trait `{name}` is not dyn compatible, so `dyn {name}` is not a type: its \
                 supertrait `{}` requires `Self: Sized` or uses `Self` as a type parameter",
                kind.name()
            )
            .into(),
            signature: span,
        });
    }
    for parent in supers.iter() {
        let Some((_, parent)) = traits.get(&parent.text) else {
            continue;
        };
        if let Some(associated) = parent.associated.first() {
            return Some(Error::UnsupportedNominalSyntax {
                construct: format!(
                    "`dyn {name}` whose supertrait `{}` has the associated type `{}`",
                    parent.name.text, associated.text
                )
                .into(),
                source: span,
            });
        }
        let mut own = parent.clone();
        own.supertraits = (rawr_runtime::capability::Set::new(), Box::default());
        if let Some(error) = dyn_incompatibility(&own, &[], span, traits) {
            return Some(error);
        }
    }
    dyn_own_incompatibility(declared, bindings, span)
}

/// `dyn_incompatibility` of the trait's own items.
fn dyn_own_incompatibility(
    declared: &item::Trait,
    bindings: &[ImmutableString],
    span: Span,
) -> Option<Error> {
    fn mentions_self(ty: &resolved::Type) -> bool {
        match ty {
            resolved::Type::Unit(_) => false,
            resolved::Type::Tuple { members, .. } => members.iter().any(mentions_self),
            resolved::Type::Reference { target, .. } => mentions_self(target),
            resolved::Type::Path(path) => {
                (path.name == "Self" && path.target == resolved::Target::Parameter)
                    || path.arguments.iter().any(|argument| match argument {
                        resolved::Argument::Type(ty) => mentions_self(ty),
                        resolved::Argument::Lifetime(_) => false,
                    })
            }
        }
    }
    let name = &declared.name.text;
    let error = |member: &ImmutableString, reason: &str| Error::InvalidMethodSignature {
        owner: name.clone(),
        method: member.clone(),
        reason: format!(
            "the trait `{name}` is not dyn compatible, so `dyn {name}` is not a type: {reason}"
        )
        .into(),
        signature: span,
    };
    // `dyn Shape<Output = i64>`: every associated type is given (E0191),
    // and only those.
    if let Some(associated) = declared
        .associated
        .iter()
        .find(|associated| !bindings.contains(&associated.text))
    {
        return Some(Error::InvalidMethodSignature {
            owner: name.clone(),
            method: associated.text.clone(),
            reason: format!(
                "the value of the associated type `{}` in `{name}` must be specified: write \
                 `dyn {name}<{} = ..>` (E0191)",
                associated.text, associated.text
            )
            .into(),
            signature: span,
        });
    }
    if let Some(unknown) = bindings.iter().find(|binding| {
        !declared
            .associated
            .iter()
            .any(|name| name.text == **binding)
    }) {
        return Some(Error::UnknownMember {
            owner: name.clone(),
            member: unknown.clone(),
            reference: span,
        });
    }
    // A method `where Self: Sized` is no method of `dyn Trait`.
    for function in declared
        .functions
        .iter()
        .filter(|function| function.sized_self.is_none())
    {
        let member = &function.name.text;
        if function.body.constant {
            return Some(error(member, "it contains this associated const"));
        }
        if function.receiver.is_none() {
            return Some(error(
                member,
                "this associated function has no `self` parameter",
            ));
        }
        if !function.generics.is_empty() {
            return Some(error(member, "this method has generic type parameters"));
        }
        if !function.opaque_outputs.is_empty() {
            return Some(error(
                member,
                "this method references an `impl Trait` type in its return type",
            ));
        }
        if function
            .parameters
            .iter()
            .any(|parameter| mentions_self(&parameter.ty))
            || function.output.as_ref().is_some_and(mentions_self)
        {
            return Some(error(
                member,
                "this method references the `Self` type in its parameters or return type",
            ));
        }
    }
    None
}

/// Fill each script type's defaulted arguments into the item headers that
/// write it without them, as rustc reads a type: `-> Preedit` of `struct
/// Preedit<T = String>` is `-> Preedit<String>`, and a default naming an
/// earlier parameter takes that parameter's argument. A missing argument
/// without a default stays missing, for the arity check to report. The
/// types of `context`, a program `items` join, are read too, and only
/// `items` are filled.
fn fill_type_defaults((context, items): (&[item::Shell], &mut [item::Shell])) {
    let declared = context
        .iter()
        .chain(items.iter())
        .filter_map(|shell| match &shell.kind {
            item::Kind::Struct(item) => Some((item.definition, item.generics.clone())),
            item::Kind::Enum(item) => Some((item.definition, item.generics.clone())),
            _ => None,
        })
        .filter(|(_, generics)| generics.iter().any(|generic| generic.default.is_some()))
        .collect::<BTreeMap<_, _>>();
    if declared.is_empty() {
        return;
    }
    fn fill(ty: &mut resolved::Type, declared: &BTreeMap<type_def::Id, Box<[item::Generic]>>) {
        match ty {
            resolved::Type::Unit(_) => {}
            resolved::Type::Tuple { members, .. } => {
                for member in members.iter_mut() {
                    fill(member, declared);
                }
            }
            resolved::Type::Reference { target, .. } => fill(target, declared),
            resolved::Type::Path(path) => {
                let mut arguments = path.arguments.to_vec();
                for argument in &mut arguments {
                    if let resolved::Argument::Type(ty) = argument {
                        fill(ty, declared);
                    }
                }
                if let resolved::Target::Script { definition, .. } = &path.target
                    && let Some(generics) = declared.get(definition)
                {
                    let mut written = arguments
                        .iter()
                        .filter_map(|argument| match argument {
                            resolved::Argument::Type(ty) => Some(ty.clone()),
                            resolved::Argument::Lifetime(_) => None,
                        })
                        .collect::<Vec<_>>();
                    for generic in generics.iter().skip(written.len()) {
                        let Some(default) = &generic.default else {
                            break;
                        };
                        let parameters = generics
                            .iter()
                            .map(|generic| generic.name.text.clone())
                            .zip(written.iter().cloned())
                            .collect::<Vec<_>>();
                        let filled = substitute_parameters(default, &parameters);
                        written.push(filled.clone());
                        arguments.push(resolved::Argument::Type(filled));
                    }
                }
                path.arguments = arguments.into_boxed_slice();
            }
        }
    }
    header_types(items, &mut |ty| fill(ty, &declared));
}

/// Apply `visit` to each type an item header of `items` writes: fields,
/// variant payloads, impl owners, function parameters and outputs, and
/// the types their bounds name.
fn header_types(items: &mut [item::Shell], visit: &mut dyn FnMut(&mut resolved::Type)) {
    // A bound's trait arguments and associated types, as `Size` of an
    // argument's `impl Into<Size>`.
    fn generics(generics: &mut [item::Generic], visit: &mut dyn FnMut(&mut resolved::Type)) {
        for generic in generics {
            for (_, arguments) in generic.trait_arguments.iter_mut() {
                for ty in arguments.iter_mut() {
                    visit(ty);
                }
            }
            for (_, _, ty) in generic.projections.iter_mut() {
                visit(ty);
            }
        }
    }
    fn function(function: &mut item::Function, visit: &mut dyn FnMut(&mut resolved::Type)) {
        generics(&mut function.generics, visit);
        for parameter in &mut function.parameters {
            visit(&mut parameter.ty);
        }
        if let Some(output) = &mut function.output {
            visit(output);
        }
    }
    for shell in items {
        match &mut shell.kind {
            item::Kind::Struct(item) => {
                for field in &mut item.fields {
                    visit(&mut field.ty);
                }
            }
            item::Kind::Enum(item) => {
                for variant in &mut item.variants {
                    for ty in &mut variant.payload {
                        visit(ty);
                    }
                }
            }
            item::Kind::Impl(item) => {
                visit(&mut item.owner);
                generics(&mut item.generics, visit);
                for each in item.functions.iter_mut() {
                    function(each, visit);
                }
            }
            item::Kind::Trait(item) => {
                for each in item.functions.iter_mut() {
                    function(each, visit);
                }
            }
            item::Kind::Function(item) => function(item, visit),
            item::Kind::Use(_) => {}
        }
    }
}

/// Fill each program trait's defaulted arguments into the trait objects
/// item headers write without them, as rustc reads `dyn Operation` of
/// `trait Operation<T = ()>` as `dyn Operation<()>`, in `items` and in the
/// signatures of `traits`, which the impls' are compared with. A default
/// naming `Self` is the object itself.
fn fill_dyn_defaults(
    items: &mut [item::Shell],
    traits: &mut BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
) {
    let defaulted = traits
        .iter()
        .filter(|(name, (_, declared))| {
            !resolved::is_native_trait(name)
                && declared
                    .generics
                    .iter()
                    .any(|generic| generic.default.is_some())
        })
        .map(|(name, (_, declared))| (name.clone(), declared.clone()))
        .collect::<BTreeMap<_, _>>();
    if defaulted.is_empty() {
        return;
    }
    fn fill(ty: &mut resolved::Type, defaulted: &BTreeMap<ImmutableString, item::Trait>) {
        match ty {
            resolved::Type::Unit(_) => {}
            resolved::Type::Tuple { members, .. } => {
                for member in members.iter_mut() {
                    fill(member, defaulted);
                }
            }
            resolved::Type::Reference { target, .. } => fill(target, defaulted),
            resolved::Type::Path(_) => {
                let written = ty.dyn_arguments().into_iter().cloned().collect::<Vec<_>>();
                let filled = ty
                    .dyn_trait()
                    .and_then(|name| defaulted.get(name))
                    .filter(|declared| written.len() < declared.generics.len())
                    .map(|declared| with_trait_defaults(declared, &written, ty));
                let resolved::Type::Path(path) = ty else {
                    return;
                };
                if let Some(filled) = filled {
                    // The defaults go after the written arguments, before
                    // the bindings.
                    let at = path
                        .arguments
                        .iter()
                        .position(|argument| {
                            matches!(argument, resolved::Argument::Type(resolved::Type::Path(binding))
                                if binding.name.starts_with(rawr_runtime::item::type_ref::BINDING_PREFIX))
                        })
                        .unwrap_or(path.arguments.len());
                    let mut arguments = path.arguments.to_vec();
                    arguments.splice(
                        at..at,
                        filled[written.len()..]
                            .iter()
                            .cloned()
                            .map(resolved::Argument::Type),
                    );
                    path.arguments = arguments.into_boxed_slice();
                }
                for argument in path.arguments.iter_mut() {
                    if let resolved::Argument::Type(ty) = argument {
                        fill(ty, defaulted);
                    }
                }
            }
        }
    }
    header_types(items, &mut |ty| fill(ty, &defaulted));
    for (_, declared) in traits.values_mut() {
        for function in declared.functions.iter_mut() {
            for parameter in &mut function.parameters {
                fill(&mut parameter.ty, &defaulted);
            }
            if let Some(output) = &mut function.output {
                fill(output, &defaulted);
            }
        }
    }
}

/// Each use of a script type in an item header gives it exactly as many
/// type arguments as it declares generic parameters, as Rust requires; each
/// `dyn Trait` names a crate trait that can be made into an object. The
/// types of `context`, a program `items` join, are read too, and only
/// `items` are checked.
fn check_generic_arity(
    (context, items): (&[item::Shell], &[item::Shell]),
    traits: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
    past: &mut Past<'_>,
) -> Result<(), LocatedError> {
    let arity = context
        .iter()
        .chain(items)
        .filter_map(|shell| match &shell.kind {
            item::Kind::Struct(item) => Some((item.definition, item.generics.len())),
            item::Kind::Enum(item) => Some((item.definition, item.generics.len())),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    fn check(
        ty: &resolved::Type,
        arity: &BTreeMap<type_def::Id, usize>,
        traits: &BTreeMap<ImmutableString, (program::source::Id, item::Trait)>,
    ) -> Result<(), Error> {
        match ty {
            resolved::Type::Unit(_) => Ok(()),
            resolved::Type::Tuple { members, .. } => members
                .iter()
                .try_for_each(|member| check(member, arity, traits)),
            resolved::Type::Reference { target, .. } => check(target, arity, traits),
            // A native trait's object: the crate checked the trait.
            resolved::Type::Path(_) if ty.dyn_trait().is_some_and(resolved::is_native_trait) => ty
                .dyn_arguments()
                .into_iter()
                .chain(ty.dyn_bindings().into_iter().map(|(_, ty)| ty))
                .try_for_each(|ty| check(ty, arity, traits)),
            resolved::Type::Path(path) if let Some(name) = ty.dyn_trait() => {
                let Some((_, declared)) = traits.get(name) else {
                    return Err(Error::UnknownType {
                        name: name.into(),
                        reference: path.span,
                        path: false,
                        imports: Box::default(),
                    });
                };
                let bindings = ty.dyn_bindings();
                let names = bindings
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<_>>();
                if let Some(error) = dyn_incompatibility(declared, &names, path.span, traits) {
                    return Err(error);
                }
                // `dyn Convert<i64>`: one argument per trait parameter.
                let positional = ty.dyn_arguments();
                if positional.len() != declared.generics.len() {
                    return Err(Error::InvalidTypeArguments {
                        ty: name.into(),
                        expected: declared.generics.len(),
                        actual: positional.len(),
                        reference: path.span,
                    });
                }
                positional
                    .into_iter()
                    .chain(bindings.into_iter().map(|(_, ty)| ty))
                    .try_for_each(|ty| check(ty, arity, traits))
            }
            resolved::Type::Path(path) => {
                let arguments = path
                    .arguments
                    .iter()
                    .filter_map(|argument| match argument {
                        resolved::Argument::Type(ty) => Some(ty),
                        resolved::Argument::Lifetime(_) => None,
                    })
                    .collect::<Vec<_>>();
                if let resolved::Target::Script { definition, .. } = &path.target
                    && let Some(expected) = arity.get(definition)
                    && *expected != arguments.len()
                {
                    return Err(Error::InvalidTypeArguments {
                        ty: path.name.clone(),
                        expected: *expected,
                        actual: arguments.len(),
                        reference: path.span,
                    });
                }
                arguments
                    .into_iter()
                    .try_for_each(|ty| check(ty, arity, traits))
            }
        }
    }
    let function = |function: &item::Function| -> Result<(), Error> {
        function
            .parameters
            .iter()
            .try_for_each(|parameter| check(&parameter.ty, &arity, traits))?;
        function
            .output
            .as_ref()
            .map_or(Ok(()), |output| check(output, &arity, traits))
    };
    for shell in items {
        let checked = match &shell.kind {
            item::Kind::Struct(item) => item
                .fields
                .iter()
                .try_for_each(|field| check(&field.ty, &arity, traits)),
            item::Kind::Enum(item) => item.variants.iter().try_for_each(|variant| {
                variant
                    .payload
                    .iter()
                    .try_for_each(|ty| check(ty, &arity, traits))
            }),
            item::Kind::Impl(item) => check(&item.owner, &arity, traits)
                .and_then(|()| item.functions.iter().try_for_each(function)),
            item::Kind::Trait(item) => item.functions.iter().try_for_each(function),
            item::Kind::Function(item) => function(item),
            item::Kind::Use(_) => Ok(()),
        };
        past.item(checked.map_err(|error| LocatedError::primary(shell.source, error)))?;
    }
    Ok(())
}

/// The type arguments of an impl's owner: `T` of `impl<T> Pair<T>`.
fn owner_arguments(ty: &resolved::Type) -> Box<[resolved::Type]> {
    // A tuple's members are its arguments: `A` and `B` of `(A, B)`.
    if let resolved::Type::Tuple { members, .. } = ty {
        return members.clone();
    }
    let resolved::Type::Path(path) = ty else {
        return Box::default();
    };
    path.arguments
        .iter()
        .filter_map(|argument| match argument {
            resolved::Argument::Type(ty) => Some(ty.clone()),
            resolved::Argument::Lifetime(_) => None,
        })
        .collect()
}

/// The type whose impls an impl for `ty` is among: `Point` of `impl
/// Describe for &Point`, which is `Point`'s impl for the Self type `&Point`.
fn referent(ty: &resolved::Type) -> &resolved::Type {
    match ty {
        resolved::Type::Reference { target, .. } => target,
        ty => ty,
    }
}

/// The impls of one owner that declare one member, by their Self types
/// (`resolve_methods`): `Foo<i32>` and `Foo<i64>` may each declare
/// `Describe::describe`, as rustc's impls are keyed by their full Self type.
#[derive(Default)]
struct Declarations(BTreeMap<(type_def::Id, ImmutableString), Vec<Declared>>);

/// One impl's declaration of a member.
struct Declared {
    /// The impl's Self type.
    self_ty: resolved::Type,
    /// Where it is written.
    source: program::source::Id,
    span: Span,
}

impl Declarations {
    /// `member` of `owner` in the impl for `self_ty`, written at `span` of
    /// `source`; where an earlier impl's Self type overlaps `self_ty`,
    /// that impl's declaration instead.
    fn declare(
        &mut self,
        owner: type_def::Id,
        member: ImmutableString,
        self_ty: &resolved::Type,
        source: program::source::Id,
        span: Span,
    ) -> Result<(), (program::source::Id, Span)> {
        let declared = self.0.entry((owner, member)).or_default();
        if let Some(previous) = declared
            .iter()
            .find(|declared| overlaps(&declared.self_ty, self_ty))
        {
            return Err((previous.source, previous.span));
        }
        declared.push(Declared {
            self_ty: self_ty.clone(),
            source,
            span,
        });
        Ok(())
    }
}

/// Whether some type is both `left` and `right`, each impl's parameters
/// any type: `Foo<T>` and `Foo<i32>` overlap, `Foo<i32>` and `Foo<i64>`
/// don't. A type this can't tell apart (a projection, an alias) overlaps
/// everything.
fn overlaps(left: &resolved::Type, right: &resolved::Type) -> bool {
    use rawr_runtime::resolved::{Argument, Target, Type};
    let open = |ty: &Type| {
        matches!(ty, Type::Path(path) if !matches!(
            path.target,
            Target::Builtin | Target::Host { .. } | Target::Script { .. }
        ))
    };
    if open(left) || open(right) {
        return true;
    }
    match (left, right) {
        (Type::Unit(_), Type::Unit(_)) => true,
        (Type::Tuple { members: left, .. }, Type::Tuple { members: right, .. }) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| overlaps(left, right))
        }
        (
            Type::Reference {
                mutable: left_mutable,
                target: left,
                ..
            },
            Type::Reference {
                mutable: right_mutable,
                target: right,
                ..
            },
        ) => left_mutable == right_mutable && overlaps(left, right),
        // `&str` is `String` marked borrowed, and a type apart from it.
        (Type::Path(_), Type::Path(_)) if left.is_str() != right.is_str() => false,
        (Type::Path(left), Type::Path(right)) => {
            let head = match (&left.target, &right.target) {
                (
                    Target::Script {
                        definition: left, ..
                    },
                    Target::Script {
                        definition: right, ..
                    },
                ) => left == right,
                (Target::Builtin, Target::Builtin) | (Target::Host { .. }, Target::Host { .. }) => {
                    left.name == right.name
                }
                _ => false,
            };
            let types = |path: &resolved::Path| {
                path.arguments
                    .iter()
                    .filter_map(|argument| match argument {
                        Argument::Type(ty) => Some(ty.clone()),
                        Argument::Lifetime(_) => None,
                    })
                    .collect::<Vec<_>>()
            };
            let (left, right) = (types(left), types(right));
            head && left.len() == right.len()
                && left
                    .iter()
                    .zip(&right)
                    .all(|(left, right)| overlaps(left, right))
        }
        _ => false,
    }
}

/// Each of `definitions` that shares its key with another, keyed again by
/// its impl's Self type: `<Foo<i32> as Describe>::describe` beside
/// `<Foo<i64> as Describe>::describe`. A key no other definition has stays
/// as it is.
fn key_by_self_type(definitions: &mut [method::Definition], self_types: &[resolved::Type]) {
    let mut keys = BTreeMap::<rawr_runtime::item::Key, usize>::new();
    for definition in definitions.iter() {
        *keys.entry(definition.key().clone()).or_default() += 1;
    }
    for (definition, self_ty) in definitions.iter_mut().zip(self_types) {
        if keys.get(definition.key()).is_none_or(|count| *count < 2) {
            continue;
        }
        let name = definition.key().name();
        let self_name = resolved::full_type_name(self_ty);
        let qualified = match name.rsplit_once("::") {
            Some((trait_name, function)) => format!("<{self_name} as {trait_name}>::{function}"),
            None => format!("<{self_name}>::{name}"),
        };
        let key = definition.key().renamed(qualified.into());
        definition.rekey(key);
    }
}

fn impl_owner(ty: &resolved::Type) -> Result<(type_def::Id, ImmutableString), Error> {
    let resolved::Type::Path(path) = ty else {
        return Err(Error::InvalidImplOwner {
            owner: type_name(ty),
            reference: type_span(ty),
        });
    };
    let resolved::Target::Script { definition, .. } = path.target else {
        return Err(Error::InvalidImplOwner {
            owner: path.name.clone(),
            reference: path.span,
        });
    };
    Ok((definition, path.name.clone()))
}

/// `owner` is the type of an associated function, `None` for a free one.
fn validate_method_signature(
    owner: Option<&str>,
    function: &item::Function,
    copied: bool,
) -> Result<(), Error> {
    let free = owner.is_none();
    let owner = owner.unwrap_or_default();
    // A free function's one `&mut` parameter is its receiver at runtime
    // (`lower_nominal::this_parameter`).
    let mut receiver_free = free;
    for parameter in &function.parameters {
        if let resolved::Type::Reference { mutable, .. } = parameter.ty {
            // Invocation-scoped references are validated once the full program
            // is available below.
            if direct_mutable_invocation(&parameter.ty) {
                continue;
            }
            // Shared borrows are passed by value, as an iced style
            // function's `&Theme`.
            if !mutable {
                continue;
            }
            // Further `&mut` parameters of a free function or an inherent
            // method are copied in and back out by the call
            // (`lower_nominal::copied_parameters`).
            if std::mem::take(&mut receiver_free) || copied {
                continue;
            }
            return Err(Error::InvalidMethodSignature {
                owner: owner.into(),
                method: function.name.text.clone(),
                reason: "mutable references are supported only for `self` receivers and the \
                         parameters of free functions and inherent methods"
                    .into(),
                signature: type_span(&parameter.ty),
            });
        }
    }
    // A `const` of a reference type (`const ALL: &[T] = &[..]`) is its
    // value, as references are at runtime; so is a shared reference a
    // function returns (`fn name(&self) -> &String`, `Index::index`). A
    // returned `&mut T` or `Option<&mut T>` borrows the `&mut self`
    // receiver, or a free function's first `&mut` parameter: the function
    // gives the path to the place below it (`lower_nominal::places`).
    // Another `&mut` in an output would be a copy, which Rust's aliasing
    // would not be.
    // `IndexMut::index_mut` is declared; changing through it is inlined.
    if function.body.constant || function.name.text == "index_mut" {
        return Ok(());
    }
    let Some(output) = function.output.as_ref() else {
        return Ok(());
    };
    let receiver = if free {
        function.parameters.iter().any(|parameter| {
            matches!(
                parameter.ty,
                resolved::Type::Reference { mutable: true, .. }
            ) && !direct_mutable_invocation(&parameter.ty)
        })
    } else {
        matches!(
            function.receiver,
            Some(rawr_runtime::item::Receiver::Mutable(_))
        )
    };
    match unsupported_mutable_output(output, receiver) {
        Some(reason) => Err(Error::InvalidMethodSignature {
            owner: owner.into(),
            method: function.name.text.clone(),
            reason: reason.into(),
            signature: type_span(output),
        }),
        None => Ok(()),
    }
}

/// Why rawr can't take a function whose output is `output`, when it holds
/// a `&mut`: `receiver` says whether the function has a `&mut` receiver,
/// or a free function's `&mut` parameter, for a returned `&mut T` or
/// `Option<&mut T>` to borrow. The check and the writer of a crate
/// module's bindings ask it alike, so the writer leaves out a binding the
/// check would refuse (D1156.4).
pub fn unsupported_mutable_output(output: &resolved::Type, receiver: bool) -> Option<&'static str> {
    let borrowed = match output {
        resolved::Type::Reference { mutable: true, .. } => true,
        resolved::Type::Path(path) if path.name == "Option" => matches!(
            path.arguments.as_ref(),
            [resolved::Argument::Type(resolved::Type::Reference {
                mutable: true,
                ..
            })]
        ),
        _ => false,
    };
    if borrowed && receiver {
        return None;
    }
    if borrowed {
        return Some(
            "a `&mut` output that borrows anything other than a `&mut self` receiver or a \
             free function's `&mut` parameter is not supported in Rawr yet",
        );
    }
    borrows_mutably(output).then_some(
        "outputs holding `&mut` other than `&mut T` and `Option<&mut T>` are not supported in \
         Rawr yet",
    )
}

/// Whether a value of type `ty` holds a `&mut` (a callable's inputs are
/// its own).
fn borrows_mutably(ty: &resolved::Type) -> bool {
    match ty {
        resolved::Type::Unit(_) => false,
        resolved::Type::Reference {
            mutable, target, ..
        } => *mutable || borrows_mutably(target),
        resolved::Type::Tuple { members, .. } => members.iter().any(borrows_mutably),
        resolved::Type::Path(path)
            if matches!(path.name.as_str(), "Fn" | "FnMut" | "FnOnce")
                || rawr_runtime::item::type_ref::is_fn_type(&path.name) =>
        {
            false
        }
        resolved::Type::Path(path) => path.arguments.iter().any(|argument| match argument {
            resolved::Argument::Type(ty) => borrows_mutably(ty),
            resolved::Argument::Lifetime(_) => false,
        }),
    }
}

/// `resolved::full_type_name` with each host type by its facade path, as a trait's
/// signature and an impl's compare however each imports the type.
fn canonical_type_name(ty: &resolved::Type) -> String {
    resolved::type_name_of(ty, true)
}

pub fn type_span(ty: &resolved::Type) -> Span {
    match ty {
        resolved::Type::Unit(span)
        | resolved::Type::Tuple { span, .. }
        | resolved::Type::Reference { span, .. } => *span,
        resolved::Type::Path(path) => path.span,
    }
}

fn type_name(ty: &resolved::Type) -> ImmutableString {
    match ty {
        resolved::Type::Unit(_) => "()".into(),
        resolved::Type::Tuple { members, .. } => format!(
            "({})",
            members.iter().map(type_name).collect::<Vec<_>>().join(", ")
        )
        .into(),
        resolved::Type::Path(path) => path.name.clone(),
        resolved::Type::Reference { target, .. } => type_name(target),
    }
}

fn declared_type(
    name: &rawr_runtime::item::Name,
    types: &BTreeMap<ImmutableString, resolved::Target>,
) -> (type_def::Id, type_def::Key) {
    let target = types
        .get(name.text.as_str())
        .expect("predeclared nominal types retain their definition identity");

    match target {
        resolved::Target::Script {
            definition,
            identity: type_def::Identity::Script(key),
        } => (*definition, key.clone()),
        resolved::Target::Builtin
        | resolved::Target::Host { .. }
        | resolved::Target::Parameter
        | resolved::Target::Opaque(_)
        | resolved::Target::Projection(..)
        | resolved::Target::Alias(_)
        | resolved::Target::Std(_)
        | resolved::Target::Script {
            identity: type_def::Identity::Host(_),
            ..
        } => unreachable!("declared nominal types always have script identities"),
    }
}

#[cfg(test)]
mod tests {
    use super::item::Kind;
    use super::{resolve, resolve_with, AllocationOrder, Category, Error, Namespace, Program};
    use rawr_runtime::resolved::{Target, Type};
    use rawr_runtime::{host, program, type_def, Engine};
    use std::any::TypeId;

    /// A failure in a piece of crate source a compile appended (D1187.3)
    /// keeps the report rustc prints against the piece's crate file: its
    /// path, line and expected and found types, which no source the load
    /// read could give it (#2747).
    #[test]
    fn a_failure_in_an_appended_piece_keeps_its_place_in_the_crate_file() {
        use rawr_runtime::{diagnostic, source, Position, Span};
        let evidence =
            |identity: &str, text: &str| diagnostic::Source::new(identity, text).unwrap();
        let loaded = program::Source::from_resolved(
            source::Map::new("fn main() {}\n"),
            evidence("src/main.rs", "fn main() {}\n"),
        );
        let text = "fn f() {\n    let state = tree.state;\n}\n";
        let (sources, piece) = loaded.appended(
            source::Map::new(text),
            evidence("widget/src/button.rs#Button", text),
        );
        let error = Error::TypeMismatch {
            expected: "a `&mut` place".into(),
            actual: "&mut State".into(),
            expression: Span::new(Position::new(2, 17), Position::new(2, 26)),
        };
        let failure = super::LoweringFailure::original(piece, error.into()).placed(&sources);
        let (_, error) = failure.into_parts();
        let rendered = diagnostic::render(error.kept().expect("the piece's report is kept"));
        for expected in [
            "error[E0308]: mismatched types",
            "widget/src/button.rs#Button:2:17",
            "let state = tree.state;",
            "found `&mut State`",
        ] {
            assert!(rendered.contains(expected), "{expected}: {rendered}");
        }
    }

    /// A parameter's default names `Self` and the earlier parameters, and
    /// parameters with no default, whose items make no scope for one,
    /// resolve as they did.
    #[test]
    fn a_default_names_self_and_parameters_with_none_resolve_without_its_scope() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "fn pick<T, U>(first: T, second: U) -> T { first }\n\
                 trait Add<Rhs = Self> { fn add(self, rhs: Rhs) -> Self; }\n\
                 trait Mix<A, B = A> { fn mix(self, a: A, b: B) -> B; }",
            )
            .unwrap();
        let program = resolve(unit, &host::Registry::new()).unwrap();
        let Kind::Function(pick) = &program.items()[0].kind else {
            panic!("expected a resolved function");
        };
        let (Kind::Trait(add), Kind::Trait(mix)) =
            (&program.items()[1].kind, &program.items()[2].kind)
        else {
            panic!("expected resolved traits");
        };
        let named = |generics: &[super::item::Generic]| {
            generics
                .iter()
                .map(|generic| generic.name.text.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(named(&pick.generics), ["T", "U"]);
        assert!(pick
            .generics
            .iter()
            .all(|generic| generic.default.is_none()));
        let parameter = |default: &Option<Type>| matches!(default, Some(Type::Path(path)) if matches!(path.target, Target::Parameter));
        assert_eq!(named(&add.generics), ["Rhs"]);
        assert!(parameter(&add.generics[0].default), "`Rhs = Self`");
        assert_eq!(named(&mix.generics), ["A", "B"]);
        assert!(mix.generics[0].default.is_none());
        assert!(parameter(&mix.generics[1].default), "`B = A`");
    }

    #[test]
    fn forward_item_names_resolve_in_headers() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("struct Envelope { message: Message } enum Message { Tick, Move(i64) }")
            .unwrap();
        let program = resolve(unit, &host::Registry::new()).unwrap();

        let Kind::Struct(envelope) = &program.items()[0].kind else {
            panic!("expected resolved struct");
        };
        let Kind::Enum(message) = &program.items()[1].kind else {
            panic!("expected resolved enum");
        };
        let Type::Path(message_field) = &envelope.fields[0].ty else {
            panic!("expected resolved path");
        };

        assert!(matches!(
            &message_field.target,
            Target::Script {
                definition,
                identity: type_def::Identity::Script(key),
            } if *definition == message.definition && key == &message.key
        ));
        assert_eq!(program.type_count(), 2);
        assert_ne!(program.items()[0].id, program.items()[1].id);
        assert_eq!(program.types()[1].id(), message.definition);
    }

    #[test]
    fn duplicate_items_report_both_declaration_spans() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("struct Counter;\nstruct Counter;")
            .unwrap();
        let Err(error) = resolve(unit, &host::Registry::new()) else {
            panic!("expected duplicate item error");
        };

        assert_eq!(error.category(), Category::DuplicateItem);
        assert_eq!(error.name(), "Counter");
        assert_eq!(error.primary_span().start().line(), Some(2));
        assert_eq!(error.secondary_span().unwrap().start().line(), Some(1));
        assert!(matches!(error, Error::DuplicateItem { .. }));
    }

    #[test]
    fn unknown_header_types_report_name_position_and_category() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("struct Envelope {\n    message: Missing,\n}")
            .unwrap();
        let Err(error) = resolve(unit, &host::Registry::new()) else {
            panic!("expected unknown type error");
        };

        assert_eq!(error.category(), Category::UnknownType);
        assert_eq!(error.name(), "Missing");
        assert_eq!(error.primary_span().start().line(), Some(2));
        assert_eq!(error.primary_span().start().position(), Some(14));
        assert_eq!(error.secondary_span(), None);
        assert!(error
            .to_string()
            .contains("cannot find type `Missing` in this scope"));
    }

    #[test]
    fn registered_host_types_resolve_with_script_arguments() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "enum Message { Tick } pub fn view() -> iced::widget::Column<'_, Message> { () }",
            )
            .unwrap();
        let mut registry = host::Registry::new();
        registry
            .register_type::<Column>("iced::widget::Column")
            .unwrap();
        let program = resolve(unit, &registry).unwrap();

        let Kind::Function(view) = &program.items()[1].kind else {
            panic!("expected resolved function");
        };
        let Some(Type::Path(output)) = &view.output else {
            panic!("expected resolved function output");
        };

        assert!(matches!(
            &output.target,
            Target::Host { definition, .. }
                if definition.native_identity() == Some(TypeId::of::<Column>())
        ));
        assert_eq!(output.arguments.len(), 2);
    }

    #[test]
    fn staged_headers_resolve_every_nominal_reference_to_stable_identity() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "struct State { event: Event } enum Event { Replace(Box<State>) } impl State { fn update(&mut self, event: Event) -> State { () } } pub fn boot(event: Event) -> State { () }",
            )
            .unwrap();
        let program = resolve(unit, &host::Registry::new()).unwrap();
        let state_identity =
            type_def::Identity::Script(definition(&program, "State").key().clone());
        let event_identity =
            type_def::Identity::Script(definition(&program, "Event").key().clone());

        let Kind::Struct(state) = &program.items()[0].kind else {
            panic!("expected struct");
        };
        assert_eq!(path_identity(&state.fields[0].ty), &event_identity);

        let Kind::Enum(event) = &program.items()[1].kind else {
            panic!("expected enum");
        };
        let Type::Path(boxed) = &event.variants[0].payload[0] else {
            panic!("expected `Box<State>`");
        };
        let [rawr_runtime::resolved::Argument::Type(boxed)] = &*boxed.arguments else {
            panic!("expected `Box<State>`'s argument");
        };
        assert_eq!(path_identity(boxed), &state_identity);

        let Kind::Impl(state_impl) = &program.items()[2].kind else {
            panic!("expected impl");
        };
        assert_eq!(path_identity(&state_impl.owner), &state_identity);
        assert_eq!(
            path_identity(&state_impl.functions[0].parameters[0].ty),
            &event_identity
        );
        assert_eq!(
            path_identity(state_impl.functions[0].output.as_ref().unwrap()),
            &state_identity
        );

        let Kind::Function(boot) = &program.items()[3].kind else {
            panic!("expected function");
        };
        assert_eq!(path_identity(&boot.parameters[0].ty), &event_identity);
        assert_eq!(
            path_identity(boot.output.as_ref().unwrap()),
            &state_identity
        );
    }

    #[test]
    fn resolver_owns_ids_and_the_statements_outside_items() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("struct Counter; let answer = 40 + 2; answer")
            .unwrap();
        let program = resolve(unit, &host::Registry::new()).unwrap();

        assert_eq!(program.item_count(), 1);
        assert_eq!(program.types()[0].item(), program.items()[0].id);
        assert_eq!(program.types()[0].name(), "Counter");
        assert_eq!(
            program.source().text(),
            "struct Counter; let answer = 40 + 2; answer"
        );
    }

    #[test]
    fn typed_function_bodies_are_marked_for_nominal_lowering() {
        let engine = Engine::new();
        let unit = engine.parse_unit("pub fn work() { 40 + 2 }").unwrap();
        let program = resolve(unit, &host::Registry::new()).unwrap();

        let Kind::Function(function) = &program.items()[0].kind else {
            panic!("expected resolved function");
        };

        assert_eq!(
            function.body.lowering,
            super::item::Lowering::NominalFunction
        );
        assert!(!function.body.span.is_none());
    }

    #[test]
    fn stable_keys_and_schemas_ignore_dense_allocation_order() {
        let engine = Engine::new();
        let source = "struct Envelope { message: Message } enum Message { Tick, Move(i64) } pub fn consume(value: Envelope) {}";
        let namespace = Namespace::new("counter", &["model"]);
        let host = host::Registry::new();
        let source_order = resolve_with(
            engine.parse_unit(source).unwrap(),
            &host,
            &namespace,
            AllocationOrder::Source,
        )
        .unwrap();
        let reverse_order = resolve_with(
            engine.parse_unit(source).unwrap(),
            &host,
            &namespace,
            AllocationOrder::Reverse,
        )
        .unwrap();

        for name in ["Envelope", "Message"] {
            let source_definition = definition(&source_order, name);
            let reverse_definition = definition(&reverse_order, name);

            assert_eq!(source_definition.key(), reverse_definition.key());
            assert_eq!(source_definition.schema(), reverse_definition.schema());
            // A type's id comes from its key, whatever the order (#1726).
            assert_eq!(source_definition.id(), reverse_definition.id());

            let source_value = nominal_value(&source_order, name);
            let reverse_value = nominal_value(&reverse_order, name);

            match (&source_value.union(), &reverse_value.union()) {
                (
                    rawr_runtime::types::dynamic::Union::Struct(source, ..),
                    rawr_runtime::types::dynamic::Union::Struct(reverse, ..),
                ) => {
                    assert_eq!(source.identity(), reverse.identity());
                    assert_eq!(source.schema(), reverse.schema());
                }
                (
                    rawr_runtime::types::dynamic::Union::Enum(source, ..),
                    rawr_runtime::types::dynamic::Union::Enum(reverse, ..),
                ) => {
                    assert_eq!(source.identity(), reverse.identity());
                    assert_eq!(source.schema(), reverse.schema());
                }
                _ => panic!("expected matching nominal runtime forms"),
            }
        }

        let mut changed_item_ids = 0;
        for name in ["Envelope", "Message", "consume"] {
            let source_item = named_item(&source_order, name);
            let reverse_item = named_item(&reverse_order, name);

            assert_eq!(source_item.key, reverse_item.key);
            changed_item_ids += usize::from(source_item.id != reverse_item.id);
        }
        assert_eq!(changed_item_ids, 2);

        let Kind::Struct(envelope) = &source_order.items()[0].kind else {
            panic!("expected resolved struct");
        };
        let Type::Path(message) = &envelope.fields[0].ty else {
            panic!("expected resolved path");
        };
        let Kind::Struct(reverse_envelope) = &reverse_order.items()[0].kind else {
            panic!("expected resolved struct");
        };
        let Type::Path(reverse_message) = &reverse_envelope.fields[0].ty else {
            panic!("expected resolved path");
        };

        assert_eq!(message.target, reverse_message.target);
        assert_eq!(
            script_identity(&message.target),
            script_identity(&reverse_message.target)
        );
    }

    #[test]
    fn rename_move_and_package_changes_replace_stable_identity() {
        let engine = Engine::new();
        let host = host::Registry::new();
        let root = Namespace::new("counter", &[]);
        let moved = Namespace::new("counter", &["model"]);
        let other_package = Namespace::new("counter_components", &[]);
        let counter = resolve_with(
            engine.parse_unit("struct Counter { value: i64 }").unwrap(),
            &host,
            &root,
            AllocationOrder::Source,
        )
        .unwrap();
        let renamed = resolve_with(
            engine.parse_unit("struct Tally { value: i64 }").unwrap(),
            &host,
            &root,
            AllocationOrder::Source,
        )
        .unwrap();
        let moved = resolve_with(
            engine.parse_unit("struct Counter { value: i64 }").unwrap(),
            &host,
            &moved,
            AllocationOrder::Source,
        )
        .unwrap();
        let repackaged = resolve_with(
            engine.parse_unit("struct Counter { value: i64 }").unwrap(),
            &host,
            &other_package,
            AllocationOrder::Source,
        )
        .unwrap();

        let counter = definition(&counter, "Counter");
        let renamed = definition(&renamed, "Tally");
        let moved = definition(&moved, "Counter");
        let repackaged = definition(&repackaged, "Counter");

        assert_eq!(counter.key().to_string(), "counter::Counter");
        assert_eq!(moved.key().to_string(), "counter::model::Counter");
        assert_ne!(counter.key(), renamed.key());
        assert_ne!(counter.key(), moved.key());
        assert_ne!(counter.key(), repackaged.key());
        assert_ne!(counter.schema(), renamed.schema());
        assert_ne!(counter.schema(), moved.schema());
        assert_ne!(counter.schema(), repackaged.schema());
    }

    #[test]
    fn ordered_schema_shape_and_capabilities_change_fingerprint() {
        let cases = [
            "struct Shape { left: i64, right: bool }",
            "struct Shape { right: bool, left: i64 }",
            "struct Shape { first: i64, right: bool }",
            "struct Shape { left: bool, right: bool }",
            "#[derive(Clone)] struct Shape { left: i64, right: bool }",
            "#[derive(Clone, Copy)] struct Shape { left: i64, right: bool }",
        ];
        assert_distinct_schemas("Shape", &cases);

        let cases = [
            "enum Event { Ready, Changed(i64) }",
            "enum Event { Changed(i64), Ready }",
            "enum Event { Idle, Changed(i64) }",
            "enum Event { Ready, Changed(bool) }",
            "enum Event { Ready, Changed(i64, bool) }",
            "#[derive(Debug)] enum Event { Ready, Changed(i64) }",
        ];
        assert_distinct_schemas("Event", &cases);
    }

    #[test]
    fn method_keys_and_signatures_ignore_dense_type_allocation_order() {
        let engine = Engine::new();
        let host = host::Registry::new();
        let namespace = Namespace::new("counter", &["model"]);
        let source = r#"
            struct Counter { value: i64 }
            enum Message { Tick }
            impl Counter {
                fn update(&mut self, message: Message) {}
                fn value(&self) -> i64 { self.value }
            }
        "#;
        let source_order = resolve_with(
            engine.parse_unit(source).unwrap(),
            &host,
            &namespace,
            AllocationOrder::Source,
        )
        .unwrap();
        let reverse_order = resolve_with(
            engine.parse_unit(source).unwrap(),
            &host,
            &namespace,
            AllocationOrder::Reverse,
        )
        .unwrap();

        let stable = |program: &Program| {
            program
                .methods()
                .iter()
                .map(|method| {
                    (
                        method.key().clone(),
                        method.fingerprint().clone(),
                        method.owner_identity().clone(),
                        method.owner_schema().clone(),
                    )
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(stable(&source_order), stable(&reverse_order));
        assert_eq!(source_order.method_count(), 2);
        assert_eq!(
            source_order.methods()[0].owner(),
            reverse_order.methods()[0].owner()
        );
    }

    fn assert_distinct_schemas(name: &str, cases: &[&str]) {
        let engine = Engine::new();
        let host = host::Registry::new();
        let namespace = Namespace::new("schema_tests", &[]);
        let fingerprints: Vec<program::schema::Fingerprint> = cases
            .iter()
            .map(|source| {
                let program = resolve_with(
                    engine.parse_unit(source).unwrap(),
                    &host,
                    &namespace,
                    AllocationOrder::Source,
                )
                .unwrap();
                definition(&program, name).schema().clone()
            })
            .collect();

        for (index, fingerprint) in fingerprints.iter().enumerate() {
            assert!(
                fingerprints[index + 1..]
                    .iter()
                    .all(|other| other != fingerprint),
                "schema case {index} unexpectedly matched a later case"
            );
        }
    }

    fn definition<'a>(program: &'a Program, name: &str) -> &'a type_def::Definition {
        program
            .types()
            .iter()
            .find(|definition| definition.name() == name)
            .unwrap()
    }

    fn nominal_value(program: &Program, name: &str) -> rawr_runtime::Dynamic {
        let definition = definition(program, name);
        let shell = named_item(program, name);

        match &shell.kind {
            Kind::Struct(item) => {
                let fields = item
                    .fields
                    .iter()
                    .map(|field| value_for_type(program, &field.ty))
                    .collect();
                let identity = type_def::Identity::Script(definition.key().clone());
                let model = crate::model::new(program::GenerationId::issue(), program);
                let proof = model
                    .prove_struct(&identity, definition.schema(), fields)
                    .unwrap();
                rawr_runtime::types::nominal::Struct::construct(
                    &model,
                    &identity,
                    definition.schema(),
                    proof,
                )
                .unwrap()
                .into()
            }
            Kind::Enum(item) => {
                let variant = item
                    .variants
                    .iter()
                    .position(|variant| variant.payload.is_empty())
                    .expect("test enum has a zero-payload variant");
                let identity = type_def::Identity::Script(definition.key().clone());
                let variant = rawr_runtime::types::nominal::variant::Id::from_name(
                    &item.variants[variant].name,
                );
                let model = crate::model::new(program::GenerationId::issue(), program);
                let proof = model
                    .prove_enum(&identity, definition.schema(), &variant, Default::default())
                    .unwrap();
                rawr_runtime::types::nominal::Enum::construct(
                    &model,
                    &identity,
                    definition.schema(),
                    &variant,
                    proof,
                )
                .unwrap()
                .into()
            }
            Kind::Use(_) | Kind::Impl(_) | Kind::Trait(_) | Kind::Function(_) => {
                panic!("expected nominal item")
            }
        }
    }

    fn value_for_type(program: &Program, ty: &Type) -> rawr_runtime::Dynamic {
        match ty {
            Type::Unit(_) => rawr_runtime::Dynamic::UNIT,
            Type::Tuple { .. } => panic!("test schemas contain no tuples"),
            Type::Reference { .. } => panic!("test schemas contain no references"),
            Type::Path(path) => match &path.target {
                Target::Builtin => match path.name.as_str() {
                    "bool" => false.into(),
                    "char" => '\0'.into(),
                    "i64" => 0_i64.into(),
                    "String" => rawr_runtime::ImmutableString::new().into(),
                    "f64" => 0.0_f64.into(),
                    _ => panic!("unexpected builtin in test schema"),
                },
                Target::Parameter | Target::Opaque(_) | Target::Projection(..) => {
                    panic!("test schemas contain no generic parameters")
                }
                Target::Script { identity, .. } => {
                    let type_def::Identity::Script(key) = identity else {
                        panic!("script target must carry script identity");
                    };
                    nominal_value(program, key.name())
                }
                Target::Host { .. } => panic!("test schemas contain no host values"),
                Target::Alias(_) | Target::Std(_) => panic!("test schemas contain no aliases"),
            },
        }
    }

    fn named_item<'a>(program: &'a Program, name: &str) -> &'a super::item::Shell {
        program
            .items()
            .iter()
            .find(|item| item.key.as_ref().is_some_and(|key| key.name() == name))
            .unwrap()
    }

    fn script_identity(target: &Target) -> &type_def::Identity {
        let Target::Script { identity, .. } = target else {
            panic!("expected script target");
        };
        identity
    }

    fn path_identity(ty: &Type) -> &type_def::Identity {
        let Type::Path(path) = ty else {
            panic!("expected path type");
        };
        script_identity(&path.target)
    }

    struct Column;

    /// A function's parameter written bare where an alias defaults the
    /// position takes the alias's default there, at the arguments written
    /// before it (D1121.8): `T` of `label` takes `Plain` from `Labeled`, and
    /// `U` of `pair` takes `Wrapped<T>` from `Paired`'s second position.
    /// Each position counts, so `both`'s `T` has two defaults to agree on.
    #[test]
    fn a_parameter_at_an_aliases_defaulted_position_takes_its_default() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "struct Plain; struct Other; struct Wrapped<T>(T); struct Label<T>(T); \
                 struct Pair<T, U>(T, U);
                 type Labeled<T = Plain> = Label<T>;
                 type Marked<T = Other> = Label<T>;
                 type Paired<T, U = Wrapped<T>> = Pair<T, U>;
                 fn label<T>(value: T) -> Labeled<T> { Label(value) }
                 fn pair<T, U>(pair: Paired<T, U>) -> Paired<T, U> { pair }
                 fn both<T>(value: Labeled<T>) -> Marked<T> { value }",
            )
            .unwrap();
        let program = resolve(unit, &host::Registry::new()).unwrap();
        let defaults = |name: &str| {
            program
                .items()
                .iter()
                .find_map(|shell| match &shell.kind {
                    Kind::Function(function) if function.name.text == name => Some(
                        function
                            .generics
                            .iter()
                            .map(|generic| {
                                let names = generic
                                    .position_defaults
                                    .iter()
                                    .map(|default| format!("{default:?}"))
                                    .collect::<Vec<_>>();
                                (generic.name.text.to_string(), names)
                            })
                            .collect::<Vec<_>>(),
                    ),
                    _ => None,
                })
                .unwrap()
        };
        let label = defaults("label");
        assert_eq!(label[0].1.len(), 1, "{label:?}");
        assert!(label[0].1[0].contains("\"Plain\""), "{label:?}");
        let pair = defaults("pair");
        assert!(pair[0].1.is_empty(), "{pair:?}");
        assert_eq!(pair[1].1.len(), 2, "{pair:?}");
        assert!(
            pair[1].1[0].contains("\"Wrapped\"") && pair[1].1[0].contains("\"T\""),
            "{pair:?}"
        );
        let both = defaults("both");
        assert_eq!(both[0].1.len(), 2, "{both:?}");
        assert!(both[0].1[0].contains("\"Plain\"") && both[0].1[1].contains("\"Other\""));
    }
}
