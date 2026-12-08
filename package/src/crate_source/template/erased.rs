//! A crate body's erased facts (D1188.1): what its erased read
//! (`rawr_lower`'s `body_templates`) finds, apart from the build it reads
//! against. rustc's record of the body's crate (D1131.1) gives each call
//! the body makes, with the generic arguments it takes written in the
//! body's own parameters. Each call's callee is kept by its canonical
//! identity and whether its arguments name the body's parameters; whether
//! the build holds the callee natively is asked at the save
//! ([`Build`]), which decides the read as the parser would: a native item
//! at the body's parameters reaches, a crate function no facade holds
//! reaches wherever it is called, and a function of the body's own module
//! reaches at its parameters once it is compiled per instance. A call of
//! another module's function is a call of its crate's path, which the
//! parser reads as the crate's item whether or not the program declares
//! it. A call the facts can't decide that way leaves the read to the
//! parser.

use serde::{Deserialize, Serialize};

use super::{Place, Target};
use crate::crate_source::index::package::Kind;
use crate::crate_source::index::scope::Crates;

/// The crates whose items rawr's std holds: their calls reach no crate's
/// native item unless a crate's type is among their arguments.
const STD: [&str; 4] = ["std", "core", "alloc", "proc_macro"];

/// The std types a record writes by their bare name.
const PRELUDE: [&str; 8] = [
    "Option", "Result", "Vec", "String", "Box", "Some", "None", "Self",
];

/// One call rustc's record of its crate holds for a body (D1131.1): the
/// callee's identity, its path from its crate's root and its span's start,
/// and the generic arguments it takes, as the body's crate writes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Called {
    pub(crate) callee: String,
    pub(crate) arguments: Vec<String>,
}

/// The type-free facts of a body's erased read: each call it makes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Facts {
    calls: Vec<Call>,
}

/// One call of a body, by what it calls and where its arguments are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Call {
    callee: Callee,
    arguments: Arguments,
}

/// Whether a call's generic arguments name the calling body's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Arguments {
    /// One of them names a parameter, an argument-position `impl Trait`
    /// among them.
    Parameters,
    /// None does: the call is at types the body fixes.
    Fixed,
}

/// What a call calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Callee {
    /// A crate's function.
    Function(Target),
    /// A member of an impl of a crate's type: the type, and the member's
    /// name.
    Member { owner: Target, name: String },
    /// A member of a crate's trait: the trait, and the member's name.
    TraitMember { owner: Target, name: String },
    /// An item of rawr's std, and whether its arguments name a crate's
    /// type.
    Std(Named),
    /// An item the crates' index can't place.
    Unknown,
}

/// Whether a std call's arguments name a crate's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Named {
    CrateType,
    Std,
}

/// Where the build has a crate item: what a save asks of each callee of a
/// body's facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// A facade holds it: the build's native code.
    Native,
    /// No facade holds it: it runs from source.
    Source,
}

/// Whether the program declares a crate function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Declared {
    /// An opened module or an earlier piece declares it: a call of it
    /// from its own module is the program's.
    Program,
    /// Nothing declares it yet.
    Nowhere,
}

/// What a save's build holds of a body's callees. `None` where it can't
/// say, which leaves the read to the parser.
pub(crate) trait Build {
    /// Whether it holds the crate function `function`.
    fn function(&self, function: &Target) -> Option<Held>;
    /// Where the program declares the crate function `function`, as an
    /// opened module or an earlier piece does.
    fn declared(&self, function: &Target) -> Option<Declared>;
    /// Whether it holds the member `name` of the crate type `owner`.
    fn member(&self, owner: &Target, name: &str) -> Option<Held>;
    /// Whether the crate type `owner` is resident (D1156.1).
    fn resident(&self, owner: &Target) -> Option<Held>;
    /// Whether it holds the crate trait `owner`.
    fn trait_(&self, owner: &Target) -> Option<Held>;
}

/// What one call of a body calls, by its callee's canonical identity: a
/// typed call edge a batch follows (D1188.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge<'f> {
    /// A crate's function.
    Function(&'f Target),
    /// A member of an inherent impl of a crate's type: the type, and the
    /// member's name.
    Member { owner: &'f Target, name: &'f str },
}

impl Facts {
    /// Each call's edge, in the order of the calls they were made of
    /// (`Row::calls`): none for a call of a trait's member, of std or of
    /// an item the index can't place, which a batch leaves to the rounds.
    pub(crate) fn edges(&self) -> impl ExactSizeIterator<Item = Option<Edge<'_>>> {
        self.calls.iter().map(|call| match &call.callee {
            Callee::Function(function) => Some(Edge::Function(function)),
            Callee::Member { owner, name } => Some(Edge::Member { owner, name }),
            Callee::TraitMember { .. } | Callee::Std(_) | Callee::Unknown => None,
        })
    }

    /// The facts of the calls `calls` of a body of the package at
    /// `package`, whose own parameters are `parameters`.
    pub(crate) fn of(
        crates: &Crates,
        package: usize,
        calls: &[Called],
        parameters: &[String],
    ) -> Self {
        let calls = calls
            .iter()
            .map(|called| {
                let mentions = called
                    .arguments
                    .iter()
                    .any(|argument| names_parameter(argument, parameters));
                Call {
                    callee: callee(crates, package, called, parameters),
                    arguments: if mentions {
                        Arguments::Parameters
                    } else {
                        Arguments::Fixed
                    },
                }
            })
            .collect();
        Self { calls }
    }

    /// The facts of calls, each of a crate function where its target is
    /// given and of a std item by its record's identity otherwise, of a
    /// body whose parameters are `parameters`.
    #[cfg(test)]
    pub(crate) fn with_functions(parameters: &[&str], calls: &[(Called, Option<Target>)]) -> Self {
        let parameters = parameters
            .iter()
            .map(|parameter| (*parameter).to_owned())
            .collect::<Vec<_>>();
        let calls = calls
            .iter()
            .map(|(called, function)| Call {
                callee: match function {
                    Some(function) => Callee::Function(function.clone()),
                    None => Callee::Std(
                        if called
                            .arguments
                            .iter()
                            .any(|argument| names_crate_type(argument, &parameters))
                        {
                            Named::CrateType
                        } else {
                            Named::Std
                        },
                    ),
                },
                arguments: if called
                    .arguments
                    .iter()
                    .any(|argument| names_parameter(argument, &parameters))
                {
                    Arguments::Parameters
                } else {
                    Arguments::Fixed
                },
            })
            .collect();
        Self { calls }
    }

    /// What the erased read of `caller`'s body finds against `build`:
    /// `None` when a call is one the facts can't decide.
    pub(crate) fn read(&self, caller: &Target, build: &dyn Build) -> Option<rawr_lower::Erased> {
        let mut erased = rawr_lower::Erased::default();
        for call in &self.calls {
            let at_parameters = call.arguments == Arguments::Parameters;
            match &call.callee {
                Callee::Function(function) => {
                    let sibling = function.package == caller.package
                        && function.place.module == caller.place.module;
                    match (
                        build.function(function)?,
                        build.declared(function)?,
                        sibling,
                    ) {
                        (Held::Native, Declared::Nowhere, _) => erased.reaches |= at_parameters,
                        // Another module's function a facade holds that a
                        // piece declares too, as D1188.2's batch declares
                        // one beside the body's: its call names the crate's
                        // path, which reaches at the body's parameters. At
                        // types the body fixes, the verdict there decides
                        // whether it runs from source: the parser's to read.
                        (Held::Native, Declared::Program, false) => {
                            if !at_parameters {
                                return None;
                            }
                            erased.reaches = true;
                        }
                        // A function of its own module joins its piece, or
                        // its module declares it already: its call is the
                        // program's, an instance call once it is compiled
                        // per instance.
                        (Held::Source, _, true) | (Held::Native, Declared::Program, true) => {
                            if at_parameters {
                                erased.siblings.push(function.place.name.as_str().into());
                            }
                        }
                        // Another module's crate function no facade
                        // holds runs from its own piece, wherever it is
                        // called, whether or not a piece declares it yet.
                        (Held::Source, _, false) => erased.reaches = true,
                    }
                }
                Callee::Member { owner, name } => match build.member(owner, name)? {
                    Held::Native => erased.reaches |= at_parameters,
                    Held::Source => match build.resident(owner)? {
                        Held::Native => erased.reaches = true,
                        Held::Source => return None,
                    },
                },
                Callee::TraitMember { owner, .. } => match build.trait_(owner)? {
                    Held::Native => erased.reaches |= at_parameters,
                    Held::Source => return None,
                },
                Callee::Std(Named::CrateType) if at_parameters => return None,
                Callee::Std(_) => {}
                Callee::Unknown => return None,
            }
        }
        erased.siblings.sort();
        erased.siblings.dedup();
        Some(erased)
    }
}

/// The identity rustc's record names the item at `place` of the package
/// at `package` by, its span left out: its crate's name, its module's
/// path and its name, an impl's member under its `{impl#N}`.
pub(crate) fn caller(crates: &Crates, package: usize, place: &Place) -> Option<String> {
    let (library, _) = crates.graph().library(package)?;
    let mut identity = library.to_owned();
    for segment in &place.module {
        identity.push_str("::");
        identity.push_str(segment);
    }
    identity.push_str("::");
    match place.name.split_once("::") {
        Some((impl_, name)) => {
            identity.push('{');
            identity.push_str(impl_);
            identity.push_str("}::");
            identity.push_str(name);
        }
        None => identity.push_str(&place.name),
    }
    Some(identity)
}

/// Each call `record`, a crate's record of calls, holds for the body
/// whose identity is `caller` ([`caller`]).
pub(crate) fn recorded(record: &str, caller: &str) -> Vec<Called> {
    record
        .lines()
        .filter(|line| {
            !line
                .strip_prefix(rawr_import_model::record::TOUCH)
                .is_some_and(|rest| rest.starts_with('\t'))
        })
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let from = fields.next()?;
            let callee = fields.next()?;
            let arguments = fields.next().unwrap_or_default();
            let from = from.split_once('@').map_or(from, |(path, _)| path);
            (from == caller).then(|| Called {
                callee: callee.to_owned(),
                arguments: crate::crate_source::reach::fixed::top_level(arguments),
            })
        })
        .collect()
}

/// What `called`, a call of a body of the package at `package` whose
/// parameters are `parameters`, calls, by the identity its record writes.
fn callee(crates: &Crates, package: usize, called: &Called, parameters: &[String]) -> Callee {
    let path = called
        .callee
        .split_once('@')
        .map_or(called.callee.as_str(), |(path, _)| path);
    let segments = path.split("::").collect::<Vec<_>>();
    let Some((krate, rest)) = segments.split_first() else {
        return Callee::Unknown;
    };
    if STD.contains(krate) {
        let crate_type = called
            .arguments
            .iter()
            .any(|argument| names_crate_type(argument, parameters));
        return Callee::Std(if crate_type {
            Named::CrateType
        } else {
            Named::Std
        });
    }
    let Some(callee_package) = library(crates, package, krate) else {
        return Callee::Unknown;
    };
    let Some((name, owners)) = rest.split_last() else {
        return Callee::Unknown;
    };
    let index = crates.package(callee_package);
    let id = crates.graph().package(callee_package).id.clone();
    let module_of = |path: &[&str]| {
        index.modules.iter().position(|module| {
            module.path.len() == path.len()
                && module
                    .path
                    .iter()
                    .zip(path)
                    .all(|(own, written)| own == written)
        })
    };
    let target = |module: &[&str], name: String| Target {
        package: id.clone(),
        place: Place {
            module: module.iter().map(|segment| (*segment).to_owned()).collect(),
            name,
        },
    };
    // A member of the module's `N`th impl: its self type, which its
    // header names.
    if let Some((impl_, module)) = owners.split_last()
        && let Some(at) = impl_
            .strip_prefix("{impl#")
            .and_then(|rest| rest.strip_suffix('}'))
            .and_then(|at| at.parse::<usize>().ok())
    {
        let Some(module_at) = module_of(module) else {
            return Callee::Unknown;
        };
        let header = crates.header(crate::crate_source::index::scope::ImplId {
            module: crate::crate_source::index::scope::ModuleId {
                package: callee_package,
                module: module_at,
            },
            impl_: at,
        });
        let Some(header) = header else {
            return Callee::Unknown;
        };
        // A member of a trait impl is called through its trait, as the
        // parser reads it; one of a trait the graph doesn't hold, as std's
        // `Clone`, is a call the facts can't decide.
        let written_trait = index.modules[module_at]
            .impls
            .get(at)
            .is_some_and(|impl_| impl_.trait_path.is_some());
        if written_trait {
            let Some(owner) = header.trait_item else {
                return Callee::Unknown;
            };
            let canonical = crates.canonical(owner);
            return Callee::TraitMember {
                owner: Target {
                    package: canonical.package,
                    place: Place {
                        module: canonical.module,
                        name: canonical.name,
                    },
                },
                name: (*name).to_owned(),
            };
        }
        let Some(owner) = header.self_type else {
            return Callee::Unknown;
        };
        let canonical = crates.canonical(owner);
        return Callee::Member {
            owner: Target {
                package: canonical.package,
                place: Place {
                    module: canonical.module,
                    name: canonical.name,
                },
            },
            name: (*name).to_owned(),
        };
    }
    if let Some(module_at) = module_of(owners)
        && index.modules[module_at]
            .items
            .iter()
            .any(|item| item.kind == Kind::Fn && item.name == *name)
    {
        return Callee::Function(target(owners, (*name).to_owned()));
    }
    if let Some((owner, module)) = owners.split_last()
        && let Some(module_at) = module_of(module)
        && index.modules[module_at]
            .items
            .iter()
            .any(|item| item.kind == Kind::Trait && item.name == *owner)
    {
        return Callee::TraitMember {
            owner: target(module, (*owner).to_owned()),
            name: (*name).to_owned(),
        };
    }
    Callee::Unknown
}

/// The package whose library rustc names `krate` in a body of the package
/// at `package`: the package itself, else one it depends on, else any of
/// the graph's.
fn library(crates: &Crates, package: usize, krate: &str) -> Option<usize> {
    let graph = crates.graph();
    let named = |index: usize| graph.library(index).is_some_and(|(name, _)| name == krate);
    if named(package) {
        return Some(package);
    }
    graph
        .dependencies_of(package)
        .map(|(_, index)| index)
        .find(|index| named(*index))
        .or_else(|| graph.library_named(krate))
}

/// The identifiers `written`, a type as a record writes it, names.
fn words(written: &str) -> impl Iterator<Item = &str> {
    written
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
}

/// Whether `argument` names one of `parameters`, or is an argument-position
/// `impl Trait`, a parameter of its own.
fn names_parameter(argument: &str, parameters: &[String]) -> bool {
    argument.starts_with("impl ")
        || argument.contains("&impl ")
        || words(argument).any(|word| parameters.iter().any(|parameter| parameter == word))
}

/// Whether `argument` names a crate's type: a path from a crate other
/// than std's, or a type's bare name no parameter or std type has.
fn names_crate_type(argument: &str, parameters: &[String]) -> bool {
    let pathed = argument
        .split([' ', '<', '>', '(', ')', ',', '&', '[', ']', ';'])
        .any(|path| {
            path.split_once("::")
                .is_some_and(|(first, _)| !STD.contains(&first))
        });
    pathed
        || words(argument).any(|word| {
            word.starts_with(|first: char| first.is_ascii_uppercase())
                && !PRELUDE.contains(&word)
                && !parameters.iter().any(|parameter| parameter == word)
                && !matches!(word, "Fn" | "FnMut" | "FnOnce" | "Sized" | "Send" | "Sync")
        })
}
