//! The names a crate's modules bind, and what a kept resolution reads of
//! them (#1876).
//!
//! Every read goes through a method here, which notes it, with what it
//! found, for each resolution under way that is kept (`recorded`). A kept
//! resolution is reused only while each of its reads finds the same
//! (`hold`): its output is then what resolving it again gives.
//!
//! Each table's module has a change stamp, which moves when what the
//! module holds in that table changes from one compile to the next
//! (`stamp`). A kept resolution whose read modules all keep their stamps
//! reads the same of them without reading them again (#2698). A glob reads
//! only the names a module binds, never what they bind (D1167.2).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::rebase::{Identities, Rebase, Rebased, Sources};
use super::{Address, Declaration, Export, Target};
use crate::graph;
use rawr_resolve::extern_prelude::Prelude;
use rawr_runtime::{type_def, ImmutableString, Span};

/// The tables a stamp marks the modules of, each shared with what
/// [`Tables::keep`] took of it and copied when it is first written after,
/// so a piece the compile's reveal appends copies only the tables it
/// writes (D1187.2, #2698).
pub(super) struct Tables {
    declarations: Arc<BTreeMap<Address, Declaration>>,
    exports: Arc<BTreeMap<Address, Export>>,
    /// Private `use` bindings, so a path may start with an imported module.
    aliases: Arc<BTreeMap<Address, Export>>,
    /// A second private `use` of a name `aliases` binds, in Rust's other
    /// namespace: the function `use badge::{self, badge};` binds beside
    /// the module (`through_alias`).
    other_aliases: Arc<BTreeMap<Address, Export>>,
    /// The names each module's private glob imports bind (`use super::*;`,
    /// `use Shape::*;`), which its declarations and explicit imports
    /// shadow, as in Rust.
    globs: Arc<BTreeMap<Address, Export>>,
    /// A glob's name an explicit re-export of the module binds too: the
    /// glob's binding, which holds the name in the namespaces the
    /// re-export doesn't, as a glob's function `text` beside `pub use
    /// crate::m as text;` (`Resolver::with_glob_values`).
    beside_globs: Arc<BTreeMap<Address, Export>>,
    /// Each crate enum's variant names, for `use Shape::Circle;` and
    /// `use Shape::*;`.
    enum_variants: BTreeMap<type_def::Id, Box<[ImmutableString]>>,
    packages: Box<[graph::Package]>,
    /// The crates the entry package's paths may start with
    /// (`Resolver::prelude`).
    prelude: Option<Prelude>,
    /// The reads of each kept resolution under way, innermost last.
    readers: RefCell<Vec<Reads>>,
    /// Each module's change stamp in each table, once the tables are
    /// whole ([`Tables::stamp`]).
    stamps: Option<BTreeMap<Part, u64>>,
    /// What [`Tables::keep`] took of them for the next compile, which a
    /// piece the compile's reveal appends resolves against
    /// ([`Tables::restore`], D1187.2).
    kept: Option<Arc<Contents>>,
}

/// What the tables held before a piece the compile's reveal appends
/// declared its unit ([`Tables::before`]), which a piece the program
/// doesn't admit restores (D1178).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(super) struct Before {
    declarations: Arc<BTreeMap<Address, Declaration>>,
    exports: Arc<BTreeMap<Address, Export>>,
    aliases: Arc<BTreeMap<Address, Export>>,
    other_aliases: Arc<BTreeMap<Address, Export>>,
    globs: Arc<BTreeMap<Address, Export>>,
    beside_globs: Arc<BTreeMap<Address, Export>>,
    enum_variants: BTreeMap<type_def::Id, Box<[ImmutableString]>>,
}

/// What the tables held when a compile last resolved, with each module's
/// change stamp in each table: what the next compile's stamps start from.
pub(super) struct History {
    contents: Option<Arc<Contents>>,
    /// The sources of the compile whose ids `contents` hold.
    sources: Option<Sources>,
    stamps: BTreeMap<Part, u64>,
    /// The last stamp a part was given.
    last: u64,
}

/// The tables a stamp marks the modules of, as a compile that resolved
/// left them.
struct Contents {
    declarations: Arc<BTreeMap<Address, Declaration>>,
    exports: Arc<BTreeMap<Address, Export>>,
    aliases: Arc<BTreeMap<Address, Export>>,
    other_aliases: Arc<BTreeMap<Address, Export>>,
    globs: Arc<BTreeMap<Address, Export>>,
    beside_globs: Arc<BTreeMap<Address, Export>>,
}

/// One table.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Table {
    Declarations,
    Exports,
    Aliases,
    OtherAliases,
    Globs,
    BesideGlobs,
}

/// One module of a package in one table: what a change stamp marks.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct Part {
    table: Table,
    package: ImmutableString,
    modules: Box<[ImmutableString]>,
}

/// The stamp of each part a kept resolution read, as it was when it read
/// them, in the order of the parts; a part that held nothing has stamp 0.
pub(super) struct Stamped(Box<[(Part, u64)]>);

/// What a kept resolution read, each with what it found.
#[derive(Clone, Default)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) struct Reads(BTreeMap<Read, Answer>);

impl Tables {
    /// The root of each package, at its id's index: what a kept
    /// resolution's package ids name (#2736).
    #[cfg(feature = "rust-import")]
    pub(super) fn package_roots(&self) -> Box<[Box<str>]> {
        self.packages
            .iter()
            .map(|package| package.root().to_string_lossy().into())
            .collect()
    }
}

/// One read of the tables.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Read {
    Declaration(Address),
    Export(Address),
    Alias(Address),
    OtherAlias(Address),
    Glob(Address),
    BesideGlob(Address),
    /// The declarations of one module of a package.
    Declared(ImmutableString, Box<[ImmutableString]>),
    /// The names one module of a package declares, each with how far it
    /// reaches: what a glob reads of its declarations.
    DeclaredNames(ImmutableString, Box<[ImmutableString]>),
    /// The names one kind of import binds in one module of a package:
    /// what a glob reads of its imports.
    BoundNames(Imports, ImmutableString, Box<[ImmutableString]>),
    Variants(type_def::Id),
    /// How many imports there are: a walk through them that meets a cycle
    /// ends after as many steps (`Resolver::origin`).
    Walk,
    /// Whether a path of a package is native (`Package::is_native_path`).
    Native(graph::Id, Box<[ImmutableString]>),
    /// Whether a path of a package names native code
    /// (`Package::names_native`).
    NamesNative(graph::Id, Box<[ImmutableString]>),
    Crate(graph::Id),
    Name(graph::Id),
    /// Whether the extern prelude has a crate of the name.
    Reach(ImmutableString),
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Imports {
    Exports,
    Aliases,
    Globs,
}

/// A kept resolution's read that finds otherwise than it found
/// (`Tables::hold`): it says which, by what it reads.
pub(super) struct Changed<'r>(&'r Read);

impl std::fmt::Display for Changed<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let module = |package: &str, modules: &[ImmutableString]| {
            std::iter::once(package)
                .chain(modules.iter().map(ImmutableString::as_str))
                .collect::<Vec<_>>()
                .join("::")
        };
        let at = |address: &Address| {
            format!(
                "{}::{}",
                module(&address.package, &address.modules),
                address.name
            )
        };
        match self.0 {
            Read::Declaration(address) => write!(formatter, "the declaration {}", at(address)),
            Read::Export(address) => write!(formatter, "the re-export {}", at(address)),
            Read::Alias(address) => write!(formatter, "the use {}", at(address)),
            Read::OtherAlias(address) => {
                write!(formatter, "the use in the other namespace {}", at(address))
            }
            Read::Glob(address) => write!(formatter, "the glob binding {}", at(address)),
            Read::BesideGlob(address) => {
                write!(
                    formatter,
                    "the glob binding beside a re-export {}",
                    at(address)
                )
            }
            Read::Declared(package, modules) => write!(
                formatter,
                "the declarations of the module {}",
                module(package, modules)
            ),
            Read::DeclaredNames(package, modules) => write!(
                formatter,
                "the names the module {} declares",
                module(package, modules)
            ),
            Read::BoundNames(imports, package, modules) => write!(
                formatter,
                "the names the {} of the module {} bind",
                imports.plural(),
                module(package, modules)
            ),
            Read::Variants(definition) => write!(formatter, "the variants of {definition:?}"),
            Read::Walk => formatter.write_str("the number of imports"),
            Read::Native(package, path) => write!(
                formatter,
                "whether {package:?}'s path {} is native",
                path.join("::")
            ),
            Read::NamesNative(package, path) => write!(
                formatter,
                "whether {package:?}'s path {} names native code",
                path.join("::")
            ),
            Read::Crate(package) => write!(formatter, "the crate of {package:?}"),
            Read::Name(package) => write!(formatter, "the name of {package:?}"),
            Read::Reach(root) => write!(formatter, "whether the extern prelude has {root}"),
        }
    }
}

impl Imports {
    /// What the imports of this kind are called.
    const fn plural(self) -> &'static str {
        match self {
            Self::Exports => "re-exports",
            Self::Aliases => "uses",
            Self::Globs => "glob bindings",
        }
    }

    const fn table(self) -> Table {
        match self {
            Self::Exports => Table::Exports,
            Self::Aliases => Table::Aliases,
            Self::Globs => Table::Globs,
        }
    }
}

impl Read {
    /// The part of the tables the read reads, when it reads one module of
    /// a table.
    fn part(&self) -> Option<Part> {
        self.place().map(|(table, package, modules)| Part {
            table,
            package: package.clone(),
            modules: modules.into(),
        })
    }

    /// [`Self::part`], borrowed from the read: its table, package and
    /// module, ordered as a [`Part`] is.
    fn place(&self) -> Option<(Table, &ImmutableString, &[ImmutableString])> {
        fn at(table: Table, address: &Address) -> (Table, &ImmutableString, &[ImmutableString]) {
            (table, &address.package, &address.modules)
        }
        Some(match self {
            Self::Declaration(address) => at(Table::Declarations, address),
            Self::Export(address) => at(Table::Exports, address),
            Self::Alias(address) => at(Table::Aliases, address),
            Self::OtherAlias(address) => at(Table::OtherAliases, address),
            Self::Glob(address) => at(Table::Globs, address),
            Self::BesideGlob(address) => at(Table::BesideGlobs, address),
            Self::Declared(package, modules) | Self::DeclaredNames(package, modules) => {
                (Table::Declarations, package, &**modules)
            }
            Self::BoundNames(imports, package, modules) => (imports.table(), package, &**modules),
            Self::Variants(_)
            | Self::Walk
            | Self::Native(..)
            | Self::NamesNative(..)
            | Self::Crate(_)
            | Self::Name(_)
            | Self::Reach(_) => return None,
        })
    }

    /// Whether the read lists the names a module binds: what a glob reads
    /// of the module (D1167.2).
    const fn lists(&self) -> bool {
        matches!(self, Self::DeclaredNames(..) | Self::BoundNames(..))
    }
}

/// What a [`Read`] found.
#[derive(Clone, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Answer {
    Declaration(Option<Declared>),
    Export(Option<Export>),
    Declarations(Vec<(Address, Declared)>),
    Reaches(Vec<(ImmutableString, rawr_resolve::Reach)>),
    Names(Vec<ImmutableString>),
    Variants(Option<Box<[ImmutableString]>>),
    Count(usize),
    Holds(bool),
    Name(Option<ImmutableString>),
}

/// What a resolution that is kept reads of a declaration: whether it is
/// public, and what it declares. Where it is reaches only the errors a
/// resolution reports, and one that fails is never kept, so a line
/// written above an item keeps the resolutions that read the item.
#[derive(Clone, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Declared {
    reach: rawr_resolve::Reach,
    target: Target,
}

impl Declared {
    fn of(declaration: &Declaration) -> Self {
        Self {
            reach: declaration.reach.clone(),
            target: declaration.target.clone(),
        }
    }

    /// Whether it is what `declaration` declares.
    fn is(&self, declaration: &Declaration) -> bool {
        self.reach == declaration.reach && self.target == declaration.target
    }
}

impl Export {
    /// Whether it is `other`, wherever each `use` is written: where an
    /// import is reaches only the errors a resolution reports, and one
    /// that fails is never kept, and a type alias it names holds its places
    /// as they lie from where it is named (`resolved::Alias`). So a line
    /// written above a `use` keeps the resolutions that read it (D1167.2).
    pub(super) fn is(&self, other: &Self) -> bool {
        self.source == other.source
            && self.context.source == other.context.source
            && self.is_in_any_source(other)
    }

    /// [`Self::is`] of `was`, an earlier compile's, read with the current
    /// compile's ids through `rebase`, without copying it.
    fn is_rebased(&self, was: &Self, rebase: &Rebase) -> bool {
        rebase.source(was.source) == Some(self.source)
            && rebase.source(was.context.source) == Some(self.context.source)
            && self.is_in_any_source(was)
    }

    /// [`Self::is`] but for the sources each import and its context are
    /// of.
    fn is_in_any_source(&self, other: &Self) -> bool {
        let Self {
            source: _,
            context,
            path,
            span,
            written,
            reach,
            glob,
        } = self;
        let super::Context {
            source: _,
            package,
            namespace,
        } = context;
        let origin = span.start();
        let other_origin = other.span.start();
        *package == other.context.package
            && *namespace == other.context.namespace
            && *path == other.path
            && span.relative_to(origin) == other.span.relative_to(other_origin)
            && written.relative_to(origin) == other.written.relative_to(other_origin)
            && *reach == other.reach
            && *glob == other.glob
    }

    /// Whether `now` and `found` are both absent, or the same import
    /// ([`Self::is`]).
    fn alike(now: Option<&Self>, found: Option<&Self>) -> bool {
        match (now, found) {
            (Some(now), Some(found)) => now.is(found),
            (now, found) => now.is_none() && found.is_none(),
        }
    }
}

impl Reads {
    /// Whether one of these reads something of the module `modules` of
    /// `package`: a name it declares or imports, or the names it lists.
    #[cfg(feature = "rust-import")]
    pub(super) fn reaches(&self, package: &str, modules: &[ImmutableString]) -> bool {
        self.0.keys().any(|read| match read {
            Read::Declaration(address)
            | Read::Export(address)
            | Read::Alias(address)
            | Read::OtherAlias(address)
            | Read::Glob(address)
            | Read::BesideGlob(address) => {
                address.package.as_str() == package && *address.modules == *modules
            }
            Read::Declared(at_package, at)
            | Read::DeclaredNames(at_package, at)
            | Read::BoundNames(_, at_package, at) => {
                at_package.as_str() == package && **at == *modules
            }
            _ => false,
        })
    }
}

#[cfg(test)]
impl Reads {
    /// Whether one of these reads the name `name` of the entry package's
    /// module `modules`, by any kind of read of an address.
    pub(super) fn names(&self, modules: &[&str], name: &str) -> bool {
        self.0.keys().any(|read| match read {
            Read::Declaration(address)
            | Read::Export(address)
            | Read::Alias(address)
            | Read::OtherAlias(address)
            | Read::Glob(address)
            | Read::BesideGlob(address) => {
                address.name == name
                    && address
                        .modules
                        .iter()
                        .map(ImmutableString::as_str)
                        .eq(modules.iter().copied())
            }
            _ => false,
        })
    }
}

#[cfg(test)]
impl Reads {
    /// Whether one of these lists what the module `modules` of the entry
    /// package binds: its declarations, or the names its declarations or
    /// imports bind, as a glob of it reads them.
    pub(super) fn lists(&self, modules: &[&str]) -> bool {
        self.0.keys().any(|read| match read {
            Read::Declared(_, at) | Read::DeclaredNames(_, at) | Read::BoundNames(_, _, at) => at
                .iter()
                .map(ImmutableString::as_str)
                .eq(modules.iter().copied()),
            _ => false,
        })
    }
}

#[cfg(test)]
impl Reads {
    /// These reads with one more, which names `mark` and finds what it
    /// found while no crate is named `mark`: a kept result that holds it
    /// after a compile was reused there.
    pub(super) fn mark(&mut self, mark: &str) {
        self.0
            .insert(Read::Reach(mark.into()), Answer::Holds(false));
    }

    /// Whether these hold the read [`Self::mark`] adds.
    pub(super) fn marked(&self, mark: &str) -> bool {
        self.0.contains_key(&Read::Reach(mark.into()))
    }
}

impl Reads {
    /// These reads and `other`'s, each read `other` holds with what it
    /// found there.
    pub(super) fn merged(mut self, other: Self) -> Self {
        self.0.extend(other.0);
        self
    }
}

impl Rebased for Reads {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        self.0
            .into_iter()
            .map(|(read, answer)| {
                let answer = match answer {
                    Answer::Export(export) => Answer::Export(export.rebased(rebase)?),
                    answer => answer,
                };
                Some((read, answer))
            })
            .collect::<Option<_>>()
            .map(Self)
    }
}

impl Tables {
    pub(super) fn new(packages: Box<[graph::Package]>, prelude: Option<Prelude>) -> Self {
        Self {
            declarations: Arc::default(),
            exports: Arc::default(),
            aliases: Arc::default(),
            other_aliases: Arc::default(),
            globs: Arc::default(),
            beside_globs: Arc::default(),
            enum_variants: BTreeMap::new(),
            packages,
            prelude,
            readers: RefCell::new(Vec::new()),
            stamps: None,
            kept: None,
        }
    }

    /// Stamp each module of each table, now that the tables are whole: a
    /// module that holds what it held when `history`'s compile resolved
    /// keeps its stamp, and any other takes a new one. What it held is
    /// read with the ids of `identities`, the current compile's (D1167.4).
    pub(super) fn stamp(&mut self, history: &mut History, identities: &Identities) {
        let earlier = history.contents.as_deref();
        let rebase = history
            .sources
            .as_ref()
            .and_then(|sources| identities.rebase(sources));
        let mut stamps = BTreeMap::new();
        let mut stamping = Stamping {
            history: &history.stamps,
            last: &mut history.last,
            stamps: &mut stamps,
        };
        stamping.table(
            Table::Declarations,
            &self.declarations,
            earlier.map(|earlier| &*earlier.declarations),
            |now, was| now.reach == was.reach && now.target == was.target,
        );
        let tables = [
            (
                Table::Exports,
                &*self.exports,
                earlier.map(|earlier| &*earlier.exports),
            ),
            (
                Table::Aliases,
                &*self.aliases,
                earlier.map(|earlier| &*earlier.aliases),
            ),
            (
                Table::OtherAliases,
                &*self.other_aliases,
                earlier.map(|earlier| &*earlier.other_aliases),
            ),
            (
                Table::Globs,
                &*self.globs,
                earlier.map(|earlier| &*earlier.globs),
            ),
            (
                Table::BesideGlobs,
                &*self.beside_globs,
                earlier.map(|earlier| &*earlier.beside_globs),
            ),
        ];
        for (table, now, was) in tables {
            stamping.table(table, now, was, |now, was| match &rebase {
                None => now.is(was),
                Some(rebase) => now.is_rebased(was, rebase),
            });
        }
        self.stamps = Some(stamps);
    }

    /// Keep what the tables hold and their stamps in `history`, for the
    /// next compile's stamps: what a compile that resolved leaves.
    pub(super) fn keep(&mut self, history: &mut History, sources: Sources) {
        let Some(stamps) = self.stamps.take() else {
            return;
        };
        history.stamps = stamps;
        history.sources = Some(sources);
        let contents = Arc::new(Contents {
            declarations: std::mem::take(&mut self.declarations),
            exports: std::mem::take(&mut self.exports),
            aliases: std::mem::take(&mut self.aliases),
            other_aliases: std::mem::take(&mut self.other_aliases),
            globs: std::mem::take(&mut self.globs),
            beside_globs: std::mem::take(&mut self.beside_globs),
        });
        history.contents = Some(Arc::clone(&contents));
        self.kept = Some(contents);
    }

    /// The tables as [`Self::keep`] took them, for a piece the compile's
    /// reveal appends (D1187.2): shared with what the next compile's
    /// stamps start from, each copied only when a piece first writes it
    /// (#2698).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn restore(&mut self) {
        let Some(contents) = self.kept.take() else {
            return;
        };
        self.declarations = Arc::clone(&contents.declarations);
        self.exports = Arc::clone(&contents.exports);
        self.aliases = Arc::clone(&contents.aliases);
        self.other_aliases = Arc::clone(&contents.other_aliases);
        self.globs = Arc::clone(&contents.globs);
        self.beside_globs = Arc::clone(&contents.beside_globs);
    }

    /// What the tables hold now, before a piece declares its unit: what
    /// [`Self::roll_back`] restores when the program doesn't admit the
    /// piece (D1178). Each table stays shared until the piece writes it.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn before(&self) -> Before {
        Before {
            declarations: Arc::clone(&self.declarations),
            exports: Arc::clone(&self.exports),
            aliases: Arc::clone(&self.aliases),
            other_aliases: Arc::clone(&self.other_aliases),
            globs: Arc::clone(&self.globs),
            beside_globs: Arc::clone(&self.beside_globs),
            enum_variants: self.enum_variants.clone(),
        }
    }

    /// The tables as they were `before` a piece the program didn't admit
    /// declared its unit, so a later piece meets none of its names
    /// (D1178).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn roll_back(&mut self, before: Before) {
        let Before {
            declarations,
            exports,
            aliases,
            other_aliases,
            globs,
            beside_globs,
            enum_variants,
        } = before;
        self.declarations = declarations;
        self.exports = exports;
        self.aliases = aliases;
        self.other_aliases = other_aliases;
        self.globs = globs;
        self.beside_globs = beside_globs;
        self.enum_variants = enum_variants;
    }

    /// The stamp of each part `reads` reads, once the tables are stamped.
    pub(super) fn stamped(&self, reads: &Reads) -> Option<Stamped> {
        let stamps = self.stamps.as_ref()?;
        let parts = reads
            .0
            .keys()
            .filter_map(Read::part)
            .collect::<std::collections::BTreeSet<_>>();
        Some(Stamped(
            parts
                .into_iter()
                .map(|part| {
                    let stamp = stamps.get(&part).copied().unwrap_or(0);
                    (part, stamp)
                })
                .collect(),
        ))
    }

    /// What `read` gives, with what it read of the tables.
    pub(super) fn recorded<T>(&self, read: impl FnOnce() -> T) -> (T, Reads) {
        /// Takes the reader back off, as `read` ends or unwinds.
        struct Reader<'t>(&'t RefCell<Vec<Reads>>);

        impl Drop for Reader<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().pop();
            }
        }

        self.readers.borrow_mut().push(Reads::default());
        let reader = Reader(&self.readers);
        let value = read();
        let reads = self
            .readers
            .borrow_mut()
            .last_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        drop(reader);
        (value, reads)
    }

    /// Whether each of `reads` finds what it found: the resolution that
    /// read them gives what it gave. A read of a part whose stamp is as
    /// `stamped` holds it finds it without reading it again. A resolution
    /// under way that reuses it reads them too. Else the first read that
    /// finds otherwise (D1167.1).
    pub(super) fn hold<'r>(
        &self,
        reads: &'r Reads,
        stamped: Option<&Stamped>,
    ) -> Result<(), Changed<'r>> {
        if let Some(read) = self.stale(reads, stamped).next() {
            return Err(Changed(read));
        }
        self.reread(reads);
        Ok(())
    }

    /// Whether each of `reads` that finds otherwise than it found is a
    /// read of the names a module binds, as a glob reads them, or one
    /// `rest` doesn't hold: `Ok(true)` when one finds otherwise, `Ok(false)`
    /// when none does. Else the first other read that finds otherwise
    /// (D1167.1). It notes nothing for a resolution under way.
    pub(super) fn listing<'r>(
        &self,
        reads: &'r Reads,
        stamped: Option<&Stamped>,
        rest: &Reads,
    ) -> Result<bool, Changed<'r>> {
        let mut listed = false;
        for read in self.stale(reads, stamped) {
            if !read.lists() && rest.0.contains_key(read) {
                return Err(Changed(read));
            }
            listed = true;
        }
        Ok(listed)
    }

    /// Each of `reads` that finds otherwise than it found. A read of a
    /// part whose stamp is as `stamped` holds it finds it without reading
    /// it again, so a save that moves one module's stamp reads again only
    /// what each kept resolution read of that module (#2698).
    fn stale<'r>(
        &self,
        reads: &'r Reads,
        stamped: Option<&Stamped>,
    ) -> impl Iterator<Item = &'r Read> {
        let held = self.stamps.as_ref().zip(stamped).map(|(stamps, stamped)| {
            let moved = stamped
                .0
                .iter()
                .any(|(part, stamp)| stamps.get(part).copied().unwrap_or(0) != *stamp);
            (stamps, stamped, moved)
        });
        reads
            .0
            .iter()
            .filter(move |(read, _)| {
                let Some((stamps, stamped, moved)) = held else {
                    return true;
                };
                let Some(place) = read.place() else {
                    return true;
                };
                if !moved {
                    return false;
                }
                // A part `stamped` doesn't hold, or whose stamp moved, is
                // read again.
                stamped
                    .0
                    .binary_search_by(|(part, _)| {
                        (part.table, &part.package, &*part.modules).cmp(&place)
                    })
                    .map_or(true, |at| {
                        let (part, stamp) = &stamped.0[at];
                        stamps.get(part).copied().unwrap_or(0) != *stamp
                    })
            })
            .filter(|(read, answer)| !self.finds(read, answer))
            .map(|(read, _)| read)
    }

    /// Note `reads`, with what each found, for each resolution under way
    /// that is kept, which reuses what read them.
    fn reread(&self, reads: &Reads) {
        for reader in self.readers.borrow_mut().iter_mut() {
            for (read, answer) in &reads.0 {
                if !reader.0.contains_key(read) {
                    reader.0.insert(read.clone(), answer.clone());
                }
            }
        }
    }

    /// Note `read` for each resolution under way that is kept.
    fn note(&self, read: impl FnOnce() -> Read) {
        let mut readers = self.readers.borrow_mut();
        if readers.is_empty() {
            return;
        }
        let read = read();
        let mut found = None;
        for reader in readers.iter_mut() {
            if !reader.0.contains_key(&read) {
                let answer = found.get_or_insert_with(|| self.answer(&read)).clone();
                reader.0.insert(read.clone(), answer);
            }
        }
    }

    /// The table of one kind of import.
    fn imports_of(&self, imports: Imports) -> &BTreeMap<Address, Export> {
        match imports {
            Imports::Exports => &self.exports,
            Imports::Aliases => &self.aliases,
            Imports::Globs => &self.globs,
        }
    }

    /// Whether `read` finds `answer` now, which it reads where the tables
    /// hold it.
    fn finds(&self, read: &Read, answer: &Answer) -> bool {
        match (read, answer) {
            (Read::Declaration(address), Answer::Declaration(found)) => {
                match (self.declarations.get(address), found) {
                    (Some(declaration), Some(found)) => found.is(declaration),
                    (declaration, found) => declaration.is_none() && found.is_none(),
                }
            }
            (Read::Export(address), Answer::Export(found)) => {
                Export::alike(self.exports.get(address), found.as_ref())
            }
            (Read::Alias(address), Answer::Export(found)) => {
                Export::alike(self.aliases.get(address), found.as_ref())
            }
            (Read::OtherAlias(address), Answer::Export(found)) => {
                Export::alike(self.other_aliases.get(address), found.as_ref())
            }
            (Read::Glob(address), Answer::Export(found)) => {
                Export::alike(self.globs.get(address), found.as_ref())
            }
            (Read::BesideGlob(address), Answer::Export(found)) => {
                Export::alike(self.beside_globs.get(address), found.as_ref())
            }
            (Read::Declared(package, modules), Answer::Declarations(found)) => {
                let mut declared = in_module(&self.declarations, package, modules);
                found.iter().all(|(address, found)| {
                    declared
                        .next()
                        .is_some_and(|(at, declaration)| at == address && found.is(declaration))
                }) && declared.next().is_none()
            }
            (Read::DeclaredNames(package, modules), Answer::Reaches(found)) => {
                in_module(&self.declarations, package, modules)
                    .map(|(address, declaration)| (&address.name, &declaration.reach))
                    .eq(found.iter().map(|(name, reach)| (name, reach)))
            }
            (Read::BoundNames(kind, package, modules), Answer::Names(found)) => {
                in_module(self.imports_of(*kind), package, modules)
                    .map(|(address, _)| &address.name)
                    .eq(found.iter())
            }
            (Read::Variants(definition), Answer::Variants(found)) => {
                self.enum_variants.get(definition) == found.as_ref()
            }
            _ => self.answer(read) == *answer,
        }
    }

    /// What `read` finds now.
    fn answer(&self, read: &Read) -> Answer {
        match read {
            Read::Declaration(address) => {
                Answer::Declaration(self.declarations.get(address).map(Declared::of))
            }
            Read::Export(address) => Answer::Export(self.exports.get(address).cloned()),
            Read::Alias(address) => Answer::Export(self.aliases.get(address).cloned()),
            Read::OtherAlias(address) => Answer::Export(self.other_aliases.get(address).cloned()),
            Read::Glob(address) => Answer::Export(self.globs.get(address).cloned()),
            Read::BesideGlob(address) => Answer::Export(self.beside_globs.get(address).cloned()),
            Read::Declared(package, modules) => Answer::Declarations(
                in_module(&self.declarations, package, modules)
                    .map(|(address, declaration)| (address.clone(), Declared::of(declaration)))
                    .collect(),
            ),
            Read::DeclaredNames(package, modules) => Answer::Reaches(
                in_module(&self.declarations, package, modules)
                    .map(|(address, declaration)| (address.name.clone(), declaration.reach.clone()))
                    .collect(),
            ),
            Read::BoundNames(imports, package, modules) => Answer::Names(
                in_module(self.imports_of(*imports), package, modules)
                    .map(|(address, _)| address.name.clone())
                    .collect(),
            ),
            Read::Variants(definition) => {
                Answer::Variants(self.enum_variants.get(definition).cloned())
            }
            Read::Walk => Answer::Count(self.imports()),
            Read::Native(package, path) => {
                Answer::Holds(self.packages[package.index()].is_native_path(path))
            }
            Read::NamesNative(package, path) => {
                Answer::Holds(self.packages[package.index()].names_native(path))
            }
            Read::Crate(package) => Answer::Name(
                self.packages[package.index()]
                    .rust_crate()
                    .map(ImmutableString::from),
            ),
            Read::Name(package) => Answer::Name(Some(self.packages[package.index()].name().into())),
            Read::Reach(root) => Answer::Holds(self.reach(root)),
        }
    }

    pub(super) fn declaration(&self, address: &Address) -> Option<&Declaration> {
        self.note(|| Read::Declaration(address.clone()));
        self.declarations.get(address)
    }

    pub(super) fn export(&self, address: &Address) -> Option<&Export> {
        self.note(|| Read::Export(address.clone()));
        self.exports.get(address)
    }

    pub(super) fn alias(&self, address: &Address) -> Option<&Export> {
        self.note(|| Read::Alias(address.clone()));
        self.aliases.get(address)
    }

    pub(super) fn other_alias(&self, address: &Address) -> Option<&Export> {
        self.note(|| Read::OtherAlias(address.clone()));
        self.other_aliases.get(address)
    }

    pub(super) fn glob(&self, address: &Address) -> Option<&Export> {
        self.note(|| Read::Glob(address.clone()));
        self.globs.get(address)
    }

    /// The glob binding of a name an explicit re-export binds too.
    pub(super) fn beside_glob(&self, address: &Address) -> Option<&Export> {
        self.note(|| Read::BesideGlob(address.clone()));
        self.beside_globs.get(address)
    }

    /// The declarations of the module `modules` of `package`, in the order
    /// of their names.
    pub(super) fn declared_in<'t>(
        &'t self,
        package: &'t ImmutableString,
        modules: &'t [ImmutableString],
    ) -> impl Iterator<Item = (&'t Address, &'t Declaration)> + 't {
        self.note(|| Read::Declared(package.clone(), modules.into()));
        in_module(&self.declarations, package, modules)
    }

    /// The names the module `modules` of `package` declares, each with how
    /// far it reaches, in their order: what a glob of the module reads of
    /// its declarations (D1167.2).
    pub(super) fn declared_names<'t>(
        &'t self,
        package: &'t ImmutableString,
        modules: &'t [ImmutableString],
    ) -> impl Iterator<Item = (&'t ImmutableString, &'t rawr_resolve::Reach)> + 't {
        self.note(|| Read::DeclaredNames(package.clone(), modules.into()));
        in_module(&self.declarations, package, modules)
            .map(|(address, declaration)| (&address.name, &declaration.reach))
    }

    /// The names the re-exports of the module `modules` of `package` bind:
    /// what a glob of the module reads of them.
    pub(super) fn exported_names<'t>(
        &'t self,
        package: &'t ImmutableString,
        modules: &'t [ImmutableString],
    ) -> impl Iterator<Item = &'t ImmutableString> + 't {
        self.bound_names(Imports::Exports, package, modules)
    }

    /// The names the private `use`s of the module `modules` of `package`
    /// bind: what a glob from inside the module reads of them.
    pub(super) fn aliased_names<'t>(
        &'t self,
        package: &'t ImmutableString,
        modules: &'t [ImmutableString],
    ) -> impl Iterator<Item = &'t ImmutableString> + 't {
        self.bound_names(Imports::Aliases, package, modules)
    }

    /// The names the private globs of the module `modules` of `package`
    /// bind: what a glob from inside the module reads of them.
    pub(super) fn globbed_names<'t>(
        &'t self,
        package: &'t ImmutableString,
        modules: &'t [ImmutableString],
    ) -> impl Iterator<Item = &'t ImmutableString> + 't {
        self.bound_names(Imports::Globs, package, modules)
    }

    fn bound_names<'t>(
        &'t self,
        imports: Imports,
        package: &'t ImmutableString,
        modules: &'t [ImmutableString],
    ) -> impl Iterator<Item = &'t ImmutableString> + 't {
        self.note(|| Read::BoundNames(imports, package.clone(), modules.into()));
        in_module(self.imports_of(imports), package, modules).map(|(address, _)| &address.name)
    }

    /// The variants of the crate enum `definition`, when it is one.
    pub(super) fn variants(&self, definition: &type_def::Id) -> Option<&[ImmutableString]> {
        self.note(|| Read::Variants(*definition));
        self.enum_variants.get(definition).map(AsRef::as_ref)
    }

    /// How many imports bind names, which no read notes: a walk through
    /// them that takes them all notes it ([`Self::walked_imports`]).
    pub(super) fn imports(&self) -> usize {
        self.aliases.len() + self.exports.len() + self.globs.len()
    }

    /// A walk through the imports took [`Self::imports`] steps.
    pub(super) fn walked_imports(&self) {
        self.note(|| Read::Walk);
    }

    /// The program's path a crate-source program `module` of `package`
    /// names by `crate`, or by `super` `supers` times, with `rest` after it
    /// (`Package::crate_source_path`).
    pub(super) fn crate_source_path(
        &self,
        package: graph::Id,
        module: &str,
        supers: usize,
        rest: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        self.packages[package.index()].crate_source_path(module, supers, rest)
    }

    /// Give the program module `module` of `package`, of the crate module
    /// at `path`, the root a compile's pieces of it read by
    /// (`Package::crate_source_piece`). Whether it has one now.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn crate_source_piece(
        &mut self,
        package: graph::Id,
        module: &ImmutableString,
        path: &[ImmutableString],
    ) -> bool {
        self.packages[package.index()].crate_source_piece(module, path)
    }

    /// `Package::crate_source_asking` of `package`.
    pub(super) fn crate_source_asking<T>(
        &self,
        package: graph::Id,
        look: impl FnOnce() -> T,
    ) -> (T, graph::roots::Asked) {
        self.packages[package.index()].crate_source_asking(look)
    }

    /// `Package::crate_source_answers` of `package`.
    pub(super) fn crate_source_answers(
        &self,
        package: graph::Id,
        asked: &graph::roots::Asked,
    ) -> bool {
        self.packages[package.index()].crate_source_answers(asked)
    }

    /// The program's name for the crate the crate module whose program
    /// module of `package` is `module` names `name` by
    /// (`Package::crate_source_extern`).
    pub(super) fn crate_source_extern(
        &self,
        package: graph::Id,
        module: &str,
        name: &str,
    ) -> Option<ImmutableString> {
        self.packages[package.index()]
            .crate_source_extern(module, name)
            .cloned()
    }

    /// Where a path of the program module `module` of `package` that
    /// starts at a module `name` its crate module declares goes, with
    /// `rest` after it (`Package::crate_source_child`).
    pub(super) fn crate_source_child(
        &self,
        package: graph::Id,
        module: &str,
        name: &str,
        rest: &[ImmutableString],
    ) -> Option<(Vec<ImmutableString>, Vec<ImmutableString>)> {
        self.packages[package.index()].crate_source_child(module, name, rest)
    }

    /// `spelled` of `package` through the routes of the modules on it no
    /// other crate can name (`Package::crate_source_routed`).
    pub(super) fn crate_source_routed(
        &self,
        package: graph::Id,
        spelled: Vec<ImmutableString>,
    ) -> Vec<ImmutableString> {
        self.packages[package.index()].crate_source_routed(spelled)
    }

    /// The program module path `spelled` of `package` goes through
    /// (`Package::crate_source_module`).
    pub(super) fn crate_source_module(
        &self,
        package: graph::Id,
        spelled: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        self.packages[package.index()].crate_source_module(spelled)
    }

    /// The program module path of the item `path` of `package` names
    /// through another module's re-export (`Package::crate_source_route`).
    pub(super) fn crate_source_route(
        &self,
        package: graph::Id,
        path: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        self.packages[package.index()].crate_source_route(path)
    }

    /// The program's path to the item the compile runs from source in
    /// place of the native type whose identity is `native`
    /// (`Package::crate_source_sourced`).
    pub(super) fn crate_source_sourced(
        &self,
        package: graph::Id,
        native: &rawr_runtime::host::type_def::Identity,
    ) -> Option<&str> {
        self.packages[package.index()].crate_source_sourced(native)
    }

    /// Whether the program module `module` of `package` holds only
    /// prepared bindings (`Package::crate_source_prepared`).
    pub(super) fn crate_source_prepared(&self, package: graph::Id, module: &str) -> bool {
        self.packages[package.index()].crate_source_prepared(module)
    }

    /// Whether the program module `module` of `package` stands for a
    /// descendant of `ancestor`'s crate module, or for it
    /// (`Package::crate_source_descends`).
    pub(super) fn crate_source_descends(
        &self,
        package: graph::Id,
        module: &str,
        ancestor: &str,
    ) -> bool {
        self.packages[package.index()].crate_source_descends(module, ancestor)
    }

    /// Whether the program module `module` of `package` stands for the
    /// module its crate module is globbed into
    /// (`Package::crate_source_mounted`).
    pub(super) fn crate_source_mounted(&self, package: graph::Id, module: &str) -> bool {
        self.packages[package.index()].crate_source_mounted(module)
    }

    /// The package `package`'s name.
    pub(super) fn package_name(&self, package: graph::Id) -> &str {
        self.note(|| Read::Name(package));
        self.packages[package.index()].name()
    }

    /// The crate name `package`'s native code is built as, when it has
    /// native code.
    pub(super) fn rust_crate(&self, package: graph::Id) -> Option<&str> {
        self.note(|| Read::Crate(package));
        self.packages[package.index()].rust_crate()
    }

    /// Whether `path` of `package` is native (`Package::is_native_path`).
    pub(super) fn is_native_path(&self, package: graph::Id, path: &[ImmutableString]) -> bool {
        self.note(|| Read::Native(package, path.into()));
        self.packages[package.index()].is_native_path(path)
    }

    /// Whether `path` of `package` names native code
    /// (`Package::names_native`).
    pub(super) fn names_native(&self, package: graph::Id, path: &[ImmutableString]) -> bool {
        self.note(|| Read::NamesNative(package, path.into()));
        self.packages[package.index()].names_native(path)
    }

    /// Whether the extern prelude has a crate `root`: none has when there
    /// is no prelude, whose host decides what a path reaches.
    pub(super) fn reaches(&self, root: &str) -> bool {
        self.note(|| Read::Reach(root.into()));
        self.reach(root)
    }

    fn reach(&self, root: &str) -> bool {
        self.prelude
            .as_ref()
            .is_some_and(|crates| crates.reach(root, Span::NONE).is_ok())
    }

    /// The extern prelude, which no read notes: a resolution's own.
    pub(super) const fn prelude(&self) -> Option<&Prelude> {
        self.prelude.as_ref()
    }

    /// The packages, which no read notes: what a whole program reads.
    pub(super) fn packages(&self) -> &[graph::Package] {
        &self.packages
    }

    /// Every declaration, which no read notes: what the whole program
    /// reads (`Resolver::shared_trait_names`).
    pub(super) fn declarations(&self) -> impl Iterator<Item = &Declaration> {
        self.declarations.values()
    }

    /// Every declaration at its address, which no read notes: what a
    /// suggested import reads (`Resolver::own_candidates`).
    pub(super) fn addressed(&self) -> impl Iterator<Item = (&Address, &Declaration)> {
        self.declarations.iter()
    }

    /// Every re-export, which no read notes: what the whole program reads
    /// (`Resolver::validate_exports`).
    pub(super) fn exports(&self) -> impl Iterator<Item = (&Address, &Export)> {
        self.exports.iter()
    }

    /// The re-export at `address`, which no read notes: what declaring a
    /// unit's `use` checks it meets (`Resolver::declare_unit`).
    pub(super) fn held_export(&self, address: &Address) -> Option<&Export> {
        self.exports.get(address)
    }

    /// Each name of the module `modules` of `package` that a public glob
    /// re-exports, which no read notes: what a piece of the module leaves
    /// its own `use` of out (`Resolver::resolve_piece`).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn globbed_exports(
        &self,
        package: &ImmutableString,
        modules: &[ImmutableString],
    ) -> std::collections::BTreeSet<String> {
        in_module(&self.exports, package, modules)
            .filter(|(_, export)| export.glob)
            .map(|(address, _)| address.name.to_string())
            .collect()
    }

    /// Whether a declaration or an import binds `address`, which no read
    /// notes: what binding glob imports reads (`Resolver::predeclare_globs`).
    pub(super) fn binds(&self, address: &Address) -> bool {
        self.declarations.contains_key(address)
            || self.exports.contains_key(address)
            || self.aliases.contains_key(address)
            || self.globs.contains_key(address)
    }

    /// The declaration at `address` and whether a re-export binds it,
    /// which no read notes: what replaying a unit's kept declaring checks
    /// it meets nothing (`declared`).
    pub(super) fn held(&self, address: &Address) -> (Option<&Declaration>, bool) {
        (
            self.declarations.get(address),
            self.exports.contains_key(address),
        )
    }

    /// Declare `declaration` at `address`; the declaration there before,
    /// when there was one.
    pub(super) fn declare(
        &mut self,
        address: Address,
        declaration: Declaration,
    ) -> Option<Declaration> {
        Arc::make_mut(&mut self.declarations).insert(address, declaration)
    }

    pub(super) fn declaration_mut(&mut self, address: &Address) -> Option<&mut Declaration> {
        Arc::make_mut(&mut self.declarations).get_mut(address)
    }

    /// Re-export `export` at `address`; the re-export there before, when
    /// there was one.
    pub(super) fn export_at(&mut self, address: Address, export: Export) -> Option<Export> {
        Arc::make_mut(&mut self.exports).insert(address, export)
    }

    /// Bind a private `use` at `address`: in the other namespace when a
    /// `use` already binds it.
    pub(super) fn alias_at(&mut self, address: Address, export: Export) {
        let aliases = if self.aliases.contains_key(&address) {
            &mut self.other_aliases
        } else {
            &mut self.aliases
        };
        Arc::make_mut(aliases).insert(address, export);
    }

    /// Bind a glob import's name at `address`: a re-export when the glob is
    /// public.
    pub(super) fn glob_at(&mut self, address: Address, export: Export, public: bool) {
        let bound = if public {
            &mut self.exports
        } else {
            &mut self.globs
        };
        Arc::make_mut(bound).insert(address, export);
    }

    /// Keep a glob's binding of `address`, which an explicit re-export
    /// binds too (`beside_globs`).
    pub(super) fn glob_beside(&mut self, address: Address, export: Export) {
        Arc::make_mut(&mut self.beside_globs).insert(address, export);
    }

    pub(super) fn declare_variants(
        &mut self,
        definition: type_def::Id,
        variants: Box<[ImmutableString]>,
    ) {
        self.enum_variants.insert(definition, variants);
    }
}

/// The entries of `map` at the module `modules` of `package`, in the
/// order of their names: a range of the map, never a scan of it (#1850).
fn in_module<'m, V>(
    map: &'m BTreeMap<Address, V>,
    package: &'m ImmutableString,
    modules: &'m [ImmutableString],
) -> impl Iterator<Item = (&'m Address, &'m V)> + 'm {
    let from = Address {
        package: package.clone(),
        modules: modules.into(),
        name: ImmutableString::new(),
    };
    map.range(from..)
        .take_while(move |(address, _)| address.package == *package && *address.modules == *modules)
}

impl History {
    /// No compile resolved yet.
    pub(super) const fn new() -> Self {
        Self {
            contents: None,
            sources: None,
            stamps: BTreeMap::new(),
            last: 0,
        }
    }
}

/// The stamps of one compile's tables, as they are given.
struct Stamping<'h> {
    /// The stamps of the compile `history` keeps the contents of.
    history: &'h BTreeMap<Part, u64>,
    last: &'h mut u64,
    stamps: &'h mut BTreeMap<Part, u64>,
}

impl Stamping<'_> {
    /// Stamp each module of `table`, which holds `now` and held `was`
    /// when the history's compile resolved: a module whose entries are
    /// each `same` as they were keeps its stamp.
    fn table<V>(
        &mut self,
        table: Table,
        now: &BTreeMap<Address, V>,
        was: Option<&BTreeMap<Address, V>>,
        same: impl Fn(&V, &V) -> bool,
    ) {
        let mut modules = Vec::<(&ImmutableString, &[ImmutableString])>::new();
        for address in now.keys() {
            if modules.last().is_none_or(|(package, at)| {
                *package != &address.package || **at != *address.modules
            }) {
                modules.push((&address.package, &address.modules));
            }
        }
        for (package, modules) in modules {
            let part = Part {
                table,
                package: package.clone(),
                modules: modules.into(),
            };
            let kept = was.is_some_and(|was| {
                let mut earlier = in_module(was, package, modules);
                in_module(now, package, modules).all(|(address, value)| {
                    earlier
                        .next()
                        .is_some_and(|(at, held)| at == address && same(value, held))
                }) && earlier.next().is_none()
            });
            let stamp = match self.history.get(&part) {
                Some(stamp) if kept => *stamp,
                _ => {
                    *self.last += 1;
                    *self.last
                }
            };
            self.stamps.insert(part, stamp);
        }
    }
}
