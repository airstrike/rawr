//! Crate modules whose generic code rawr runs from the crate's own source,
//! as rustc compiles a crate's generic code again for each program that
//! instantiates it. The rest of such a module stays native, as rustc
//! compiles it once in the crate's own library: its concrete functions,
//! its concrete types and their impls, and its statics.
//!
//! Each such module is a module of the program too ([`name`]): the
//! crate's file with only its generic items and its `use` declarations
//! left, at their places, so positions stay the file's, and a public glob
//! import of the native module after them ([`generic::text`]). A generic
//! body reads the module's concrete items through that glob, which its
//! local items shadow, as rustc's do. The runner's canonical copy of the
//! crate keeps its visibility as written and gives each module the
//! forwarders of its private items ([`canonical`]), which a private glob
//! of the module's registry path gives the program module, so its bodies
//! reach them as rustc lets the module's own. The program module stands for the
//! crate's: every path into the crate module from outside it is a path
//! into the program module (`resolve::package`), so a path to a generic
//! item is the program's item and a path to a concrete one goes on through
//! the glob to the crate's.
//!
//! An item is generic when it has type or const parameters, as an
//! argument-position `impl Trait` gives it one, or when it is an impl of a
//! generic type the module keeps: its methods act on the type rawr runs.
//! A function or type that has only lifetime parameters is concrete.
//!
//! No list names the modules (D1120.1). A round's checks find the crate
//! generic instances the program runs from source and keep their modules
//! for the next round (`keep_in`), and the runner is prepared with the
//! concrete items the linked crates' generic bodies name (`prepared`).

use crate::ImmutableString;

pub(crate) mod bound;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) mod canonical;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check meets crate items through it from D1120's next step on"
    )
)]
pub(crate) mod fetch;
pub(crate) mod generic;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check reads the crate index from D1120's next step on"
    )
)]
pub(crate) mod index;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) mod interpreted;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) mod linked;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) mod located;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) mod prepared;
pub(crate) mod provided;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check reads the crate index from D1120's next step on"
    )
)]
pub(crate) mod reach;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check reads the crate index from D1120's next step on"
    )
)]
pub(crate) mod written;

/// The concrete items a runner is prepared with, by the program's path to
/// each one's module: an item by its name, an impl's member as
/// `impl#N::name`, `N` the impl's place among its module's impls
/// (`prepared`, D1120.5).
#[derive(Debug, Default)]
pub(crate) struct Prepared {
    pub(crate) modules:
        std::collections::BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>>,
    /// The program's path to each generic item a linked crate's generic
    /// bodies reach, which the crates' API is resolved for from the first
    /// start: a later save that runs a module from source names none the
    /// runner's API wasn't resolved for, so it needs no other runner
    /// (D1120.5).
    pub(crate) paths: std::collections::BTreeSet<String>,
    /// The file under rawr's home that holds the configuration's refused
    /// items (`prepared::refuse`, D1120.4), none of which `modules` holds.
    pub(crate) refusals: Option<std::path::PathBuf>,
    /// The items the configuration's check refused, by module.
    pub(crate) refused:
        std::collections::BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>>,
    /// The text of `refusals` that `refused` was read from: an input of the
    /// check, which binds none of them, so the program's snapshot names it
    /// by its digest and a check the store replays had the same refusals.
    pub(crate) refused_text: Option<String>,
    /// Each other path the program names a module of `modules` by, with
    /// the path its items are bound at (D1123.1): `iced::widget::container`
    /// is `__rawr_source_iced_widget::container`, so a save that names
    /// `iced::widget::container::rounded_box` finds the one the runner
    /// binds.
    pub(crate) spellings: std::collections::BTreeMap<String, String>,
    /// Each crate module the prepared walk reaches a body that runs from
    /// source in, which exists from the start as a routing shell
    /// (D1130.1): its items enter the check only as an instance needs
    /// them ([`Prepared::included`]).
    #[cfg_attr(
        not(all(feature = "rust-import", not(target_arch = "wasm32"))),
        allow(
            dead_code,
            reason = "only a Cargo package's start includes per instance"
        )
    )]
    pub(crate) kept: std::collections::BTreeSet<Box<[ImmutableString]>>,
    /// What a check includes from source with each from-source item the
    /// walk reaches, by its [`seed`] (D1130.1).
    #[cfg_attr(
        not(all(feature = "rust-import", not(target_arch = "wasm32"))),
        allow(
            dead_code,
            reason = "only a Cargo package's start includes per instance"
        )
    )]
    pub(crate) included: std::collections::BTreeMap<String, Inclusion>,
    /// Each generic impl of a prepared module at each instance of its type
    /// the configuration fixes, by its module and `impl#N`: each of its
    /// parameters with the type it takes there, spelled by the program's
    /// path (D1130.2). Its members are the module's names (`modules`).
    pub(crate) instances: std::collections::BTreeMap<Box<[ImmutableString]>, bound::Instances>,
    /// Each linked crate whose cell of calls was missing when this set
    /// was computed (D1132.2): its manifest directory and the cell's file.
    /// A set computed with one missing is never kept, so the start that
    /// writes the cells computes it again from their rows (D1132.1).
    #[cfg_attr(
        not(all(feature = "rust-import", not(target_arch = "wasm32"))),
        allow(
            dead_code,
            reason = "only a Cargo package's start names its crates' calls"
        )
    )]
    pub(crate) called: Vec<(std::path::PathBuf, std::path::PathBuf)>,
}

/// What a check includes from source with one from-source item, once an
/// instance needs it (D1130.1): the names its module's program module
/// keeps for it, by the program's path to the module, the items its
/// typed edges reach and a type's impls, by their seeds, and whether its
/// use has no native form (D1137.1).
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
#[derive(Debug, Default)]
pub(crate) struct Inclusion {
    pub(crate) names: std::collections::BTreeSet<(Box<[ImmutableString]>, String)>,
    pub(crate) follows: std::collections::BTreeSet<String>,
    pub(crate) parts: std::collections::BTreeSet<String>,
    pub(crate) private: bool,
}

/// The text a from-source item is kept by as an instance's seed and in a
/// prepared set (D1130.1): its canonical identity, its package's id, its
/// module's path in its package and its name there.
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
pub(crate) fn seed(package: &str, module: &[String], name: &str) -> String {
    format!("{package}|{}|{name}", module.join("::"))
}

#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
impl Prepared {
    /// The names of each module, by the program's path to it, that the
    /// check includes from source for `seeds` (D1130.1): their names, and
    /// those of each item that runs from source with them in turn. That is
    /// a type's impls, and each callee whose use fails wherever it is, as
    /// one no other crate names fails (D1137.1). Any other callee stays a
    /// native use ([`Inclusions::natives`]) that the check judges as it
    /// judges the program's own, and a failing one is a seed of the next
    /// round (D1137.2). A seed the prepared walk didn't reach, a miss of
    /// the prepared set, is included by its own name at its module.
    pub(crate) fn included_for<'s>(
        &self,
        seeds: impl IntoIterator<Item = (&'s str, &'s [ImmutableString])>,
    ) -> Inclusions {
        let mut names = std::collections::BTreeMap::<_, std::collections::BTreeSet<_>>::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut pending = Vec::new();
        for (seed, module) in seeds {
            if self.included.contains_key(seed) {
                pending.push(seed.to_owned());
                continue;
            }
            names
                .entry(Box::from(module))
                .or_default()
                .insert(own_name(seed).to_owned());
        }
        let failing = |next: &&String| {
            self.included
                .get(next.as_str())
                .is_some_and(|callee| callee.private)
        };
        while let Some(seed) = pending.pop() {
            if !seen.insert(seed.clone()) {
                continue;
            }
            let Some(inclusion) = self.included.get(&seed) else {
                continue;
            };
            for (module, name) in &inclusion.names {
                names
                    .entry(module.clone())
                    .or_default()
                    .insert(name.clone());
            }
            pending.extend(
                inclusion
                    .parts
                    .iter()
                    .chain(inclusion.follows.iter().filter(failing))
                    .filter(|next| !seen.contains(*next))
                    .cloned(),
            );
        }
        let mut natives = Vec::new();
        for seed in &seen {
            let Some(inclusion) = self.included.get(seed) else {
                continue;
            };
            let frames = inclusion
                .names
                .iter()
                .map(|(module, _)| name(module))
                .collect::<std::collections::BTreeSet<_>>();
            for callee in inclusion
                .follows
                .iter()
                .filter(|next| !seen.contains(*next))
            {
                let Some(module) = self
                    .included
                    .get(callee)
                    .and_then(|callee| callee.names.first())
                    .map(|(module, _)| module.clone())
                else {
                    continue;
                };
                for frame in &frames {
                    natives.push(Native {
                        frame: frame.clone(),
                        seed: callee.clone(),
                        module: module.clone(),
                    });
                }
            }
        }
        Inclusions { names, natives }
    }
}

/// The name a seed's item is kept by: `impl#N::member` and `Trait::member`
/// by the member's.
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
fn own_name(seed: &str) -> &str {
    let name = seed.rsplit('|').next().unwrap_or(seed);
    name.rsplit("::").next().unwrap_or(name)
}

/// What a check includes from source for its seeds
/// ([`Prepared::included_for`]).
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
#[derive(Debug, Default)]
pub(crate) struct Inclusions {
    /// The names of each module, by the program's path to it.
    pub(crate) names:
        std::collections::BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>>,
    /// Each callee of an included item that stays native.
    pub(crate) natives: Vec<Native>,
}

/// A callee of an included from-source item that stays native, a use the
/// check judges at the item's instance (D1137.1). An error in the item's
/// body at a span that names it, or that names no such callee, makes it a
/// seed of the next round (D1137.2).
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Native {
    /// The program module that holds the calling item's body ([`name`]).
    pub(crate) frame: ImmutableString,
    /// The callee's [`seed`].
    pub(crate) seed: String,
    /// The program's path to the callee's module.
    pub(crate) module: Box<[ImmutableString]>,
}

#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(
        dead_code,
        reason = "only a Cargo package's start includes per instance"
    )
)]
impl Native {
    /// The name the callee is written by: an item's own, a member's.
    pub(crate) fn name(&self) -> &str {
        own_name(&self.seed)
    }
}

/// The program modules of crate modules that bind prepared items, and
/// where the configuration's refused items are kept (D1120.4).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[derive(Debug)]
pub(crate) struct Bindings {
    /// The file of refused items (`prepared::refuse`).
    pub(crate) file: std::path::PathBuf,
    /// Each one's source index among the graph's sources, with its crate
    /// module's path in the prepared set.
    pub(crate) modules: Vec<(usize, Box<[ImmutableString]>)>,
}

impl Prepared {
    /// Whether the configuration's check refused `name` of the prepared
    /// module at `module` (`prepared::refuse`).
    pub(crate) fn refused(&self, module: &[ImmutableString], name: &str) -> bool {
        self.refused
            .get(module)
            .is_some_and(|names| names.contains(name))
    }

    /// Whether some module's refusals hold `name`, an import that names the
    /// same in every module (`generic::refused_import`).
    pub(crate) fn refused_anywhere(&self, name: &str) -> bool {
        !name.contains('@') && self.refused.values().any(|names| names.contains(name))
    }

    /// Whether a module binds the type `name`.
    pub(crate) fn binds_type(&self, name: &str) -> bool {
        self.modules.values().any(|names| names.contains(name))
    }
}

/// The module at the root of a crate's canonical copy that names each
/// module's generated child of forwarders by the module's path
/// (`canonical`). The importer's walks and the check's names never list
/// it (D1120.3): only a from-source body's lowering reaches it.
pub(crate) const REGISTRY: &str = "__rawr_registry";

/// The module in each module's generated child of a canonical copy that
/// re-exports the module's public items (`canonical`): a program module
/// of a module the program can't name reaches them there, through the
/// registry.
pub(crate) const ITEMS: &str = "__rawr_items";

/// The prefix of a program module that holds a crate module's generic items.
const PREFIX: &str = "__rawr_crate";

/// The prefix of the trait that holds the generic inherent methods a
/// crate-source module gives one of its crate's own concrete types: rustc
/// lets no other crate add inherent methods to a type, so the program
/// module holds them as this trait's impl, which is in scope wherever the
/// type is, as inherent methods are.
const INHERENT: &str = "__rawr_inherent__";

/// The prefix of the function that holds a crate trait's provided method
/// (`provided`).
const PROVIDED: &str = "__rawr_provided__";

/// The name of the function that holds the provided method `member` of
/// the crate trait `trait_name` (`provided`).
pub(crate) fn provided(trait_name: &str, member: &str) -> String {
    format!("{PROVIDED}{trait_name}__{member}")
}

/// The prefixes of the forwarders of a struct's private fields
/// (`bound::forwarders`), which no name a crate writes starts with.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const FIELD: &str = "__rawr_field__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const FIELD_MUT: &str = "__rawr_field_mut__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const LITERAL: &str = "__rawr_new__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const UPDATED: &str = "__rawr_with__";

/// The forwarder that lends the field `field` of the struct `owner`,
/// `fn(&Owner) -> &Field`, or with `mutable` its `&mut`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn field(owner: &str, field: &str, mutable: bool) -> String {
    let prefix = if mutable { FIELD_MUT } else { FIELD };
    format!("{prefix}{owner}__{field}")
}

/// The forwarder that builds the struct `owner` from each of its `fields`,
/// in declared order, which its name spells: a literal that names a
/// private field, as the struct's module may write.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn literal(owner: &str, fields: &[&str]) -> String {
    let mut name = format!("{LITERAL}{owner}");
    for field in fields {
        name.push_str("__");
        name.push_str(field);
    }
    name
}

/// The forwarder that builds the struct `owner` from a base and a new value
/// of its field `field`, `Owner { field: value, ..base }`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn updated(owner: &str, field: &str) -> String {
    format!("{UPDATED}{owner}__{field}")
}

/// Whether the function `name` holds a crate trait's provided method
/// (`provided`).
pub(crate) fn is_provided(name: &str) -> bool {
    name.starts_with(PROVIDED)
}

/// Whether the function `name` of the program module at `modules` binds a
/// crate-source module's concrete item (`bound`).
#[cfg(feature = "rust-import")]
pub(crate) fn is_binding(modules: &[ImmutableString], name: &str) -> bool {
    modules.first().is_some_and(|module| is_name(module)) && name.starts_with(bound::BINDING)
}

/// Whether `trait_name` holds a crate-source module's inherent methods.
pub(crate) fn is_inherent(trait_name: &str) -> bool {
    trait_name.starts_with(INHERENT)
}

/// The trait that holds the generic inherent methods of `owner`, a type's
/// name, which a crate-source module gives it, of the module's impl of it
/// after `earlier` others that gave some.
pub(crate) fn inherent(owner: &str, earlier: usize) -> String {
    match earlier {
        0 => format!("{INHERENT}{owner}"),
        earlier => format!("{INHERENT}{owner}__{earlier}"),
    }
}

/// The crates `modules` are of, by the names the program writes them by.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn crates(modules: &[Box<[ImmutableString]>]) -> Vec<ImmutableString> {
    let mut crates = modules
        .iter()
        .filter_map(|path| path.first().cloned())
        .collect::<Vec<_>>();
    crates.sort();
    crates.dedup();
    crates
}

/// The directory in a project's Rawr directory that keeps the crate
/// modules its checks found a program runs generic instances of from
/// source (D1120.2): one file per program, named by [`program_key`], each
/// module a path from the crate's name on its own line. Only the last
/// program's file is kept.
///
/// This is the interim carrier of a round's instances to the next: the
/// next round mounts each module it names. D1120.3's source package per
/// defining crate replaces it.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const KEPT: &str = "crate-source-modules";

/// The key of the program whose own sources are `sources`, each by its
/// path and text: the modules a check finds are a function of it.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn program_key<'a>(
    sources: impl Iterator<Item = (&'a std::path::Path, &'a str)>,
) -> String {
    use sha2::Digest as _;
    let mut sources = sources.collect::<Vec<_>>();
    sources.sort_unstable();
    let mut digest = sha2::Sha256::new();
    for (path, text) in sources {
        digest.update(path.as_os_str().as_encoded_bytes());
        digest.update([0]);
        digest.update(text.as_bytes());
        digest.update([0]);
    }
    digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The crate modules rawr reads generic code from for the program `key`
/// names, in the project whose Rawr directory is `rawr`: those its checks
/// found and kept there.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn modules_in(rawr: &std::path::Path, key: &str) -> Vec<Box<[ImmutableString]>> {
    let mut modules = Vec::new();
    let Ok(text) = std::fs::read_to_string(rawr.join(KEPT).join(key)) else {
        return modules;
    };
    for line in text.lines().filter(|line| !line.starts_with(SEED)) {
        let path = line
            .split("::")
            .map(ImmutableString::from)
            .collect::<Box<[_]>>();
        if path.len() >= 2 && !modules.contains(&path) {
            modules.push(path);
        }
    }
    modules
}

/// The seeds of the instances the checks of the program `key` names found
/// to run from source, kept in `rawr` (D1130.1): each one's [`seed`] and
/// the program's path to its module.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn seeds_in(rawr: &std::path::Path, key: &str) -> Vec<(String, Box<[ImmutableString]>)> {
    let Ok(text) = std::fs::read_to_string(rawr.join(KEPT).join(key)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| line.strip_prefix(SEED)?.split_once('\t'))
        .map(|(seed, module)| {
            (
                seed.to_owned(),
                module.split("::").map(ImmutableString::from).collect(),
            )
        })
        .collect()
}

/// What starts an instance's seed's line among the kept modules' lines.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const SEED: char = '#';

/// Keep `found`, each instance's module and its [`seed`], with the crate
/// modules and seeds kept for the program `key` names in `rawr`, and
/// whether that grew them (D1130.1). Another program's are dropped.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn keep_in(
    rawr: &std::path::Path,
    key: &str,
    found: &[(Box<[ImmutableString]>, String)],
) -> bool {
    let directory = rawr.join(KEPT);
    let file = directory.join(key);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut kept = text.lines().map(str::to_owned).collect::<Vec<_>>();
    let before = kept.len();
    for (path, seed) in found {
        let module = path.join("::");
        for line in [module.clone(), format!("{SEED}{seed}\t{module}")] {
            if !kept.contains(&line) {
                kept.push(line);
            }
        }
    }
    if kept.len() == before {
        return false;
    }
    kept.sort_unstable();
    let mut written = kept.join("\n");
    written.push('\n');
    if let Ok(entries) = std::fs::read_dir(&directory) {
        for entry in entries.flatten() {
            if entry.file_name() != key {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let partial = directory.join(format!("{key}.partial"));
    std::fs::create_dir_all(&directory)
        .and_then(|()| std::fs::write(&partial, written))
        .and_then(|()| std::fs::rename(&partial, &file))
        .is_ok()
}

/// Whether `module` is the name of a program module that holds a crate
/// module's generic items ([`name`]).
pub(crate) fn is_name(module: &str) -> bool {
    module
        .strip_prefix(PREFIX)
        .is_some_and(|rest| rest.starts_with("__"))
}

/// The program module that holds the generic items of the crate module at
/// `path` (`events::tinted` is `__rawr_crate__events__tinted`).
pub(crate) fn name<S: AsRef<str>>(path: &[S]) -> ImmutableString {
    let mut name = String::from(PREFIX);
    for segment in path {
        name.push_str("__");
        name.push_str(segment.as_ref());
    }
    name.into()
}

#[cfg(test)]
mod included_tests {
    use super::{Inclusion, Prepared};
    use crate::ImmutableString;

    /// A seed includes its names, its type's impls and each callee no other
    /// crate names, in turn. A callee other crates name stays native, a use
    /// the check judges. A seed the prepared walk missed is included by its
    /// own name at its module (D1130.1, D1137.1).
    #[test]
    fn a_seed_includes_its_impls_and_only_the_callees_with_no_native_form() {
        let module = |path: &str| -> Box<[ImmutableString]> {
            path.split("::").map(ImmutableString::from).collect()
        };
        let mut prepared = Prepared::default();
        let mut edge = |seed: &str, at: &str, name: &str, follows: &[&str], parts: &[&str]| {
            prepared.included.insert(
                seed.to_owned(),
                Inclusion {
                    names: [(module(at), name.to_owned())].into(),
                    follows: follows.iter().map(|follow| (*follow).to_owned()).collect(),
                    parts: parts.iter().map(|part| (*part).to_owned()).collect(),
                    private: name.starts_with('_'),
                },
            );
        };
        edge(
            "w|container|Container",
            "w::container",
            "Container",
            &["w|layout|positioned", "w|layout|_measured"],
            &["w|container|impl#0::new"],
        );
        edge(
            "w|container|impl#0::new",
            "w::container",
            "Container",
            &["w|style|_styled"],
            &[],
        );
        edge("w|style|_styled", "w::style", "_styled", &[], &[]);
        edge("w|layout|positioned", "w::layout", "positioned", &[], &[]);
        edge("w|layout|_measured", "w::layout", "_measured", &[], &[]);
        edge("w|other|unsafe_read", "w::other", "unsafe_read", &[], &[]);
        let container = module("w::container");
        let missed = module("w::text");
        let inclusions = prepared.included_for([
            ("w|container|Container", &container[..]),
            ("w|text|impl#3::shaped", &missed[..]),
        ]);
        let included = &inclusions.names;
        let names = |at: &str| {
            included
                .get(&module(at))
                .map(|names| names.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        assert_eq!(names("w::container"), ["Container"]);
        assert_eq!(names("w::layout"), ["_measured"]);
        assert_eq!(names("w::style"), ["_styled"]);
        assert_eq!(names("w::text"), ["shaped"]);
        assert!(names("w::other").is_empty());
        let natives = inclusions
            .natives
            .iter()
            .map(|native| (native.frame.to_string(), native.name()))
            .collect::<Vec<_>>();
        assert_eq!(
            natives,
            [(super::name(&container).to_string(), "positioned")]
        );
    }
}
