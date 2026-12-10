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

use rawr_runtime::naming::INHERENT;
use rawr_runtime::ImmutableString;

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
pub(crate) mod member;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) mod prepared;
pub(crate) mod private;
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
pub(crate) mod template;
#[cfg(feature = "rust-import")]
#[cfg_attr(
    target_arch = "wasm32",
    allow(
        dead_code,
        reason = "a wasm build runs no crate code from source, so it asks only coverage"
    )
)]
pub(crate) mod verdict;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
mod wheel;
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the check reads the crate index from D1120's next step on"
    )
)]
pub(crate) mod written;

/// The target `cargo build` builds the project's crates for when none is
/// named: `CARGO_BUILD_TARGET`, then `build.target` of the Cargo config
/// files read from the current directory, as `rawr run --web` names
/// wasm32. `None` for the host.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn built_for() -> Option<String> {
    let named = std::env::var("CARGO_BUILD_TARGET").ok();
    let directory = std::env::current_dir().unwrap_or_default();
    let cargo_home = rawr_location::env::cargo_home();
    rawr_location::build_target(
        &directory,
        |key| {
            (key == "CARGO_BUILD_TARGET")
                .then_some(named.as_deref())
                .flatten()
        },
        Some(&cargo_home),
    )
}

/// The target a build with no Rust crates builds for: the host.
#[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
pub(crate) fn built_for() -> Option<String> {
    None
}

/// The options rustc sets for the crates the build compiles
/// ([`built_for`]), which select a crate module's items as its native
/// build compiles them: glam's `neon` module is aarch64's, never
/// wasm32's.
pub(crate) fn built_target() -> rawr_runtime::features::cfg::Target {
    match built_for() {
        Some(platform) => rawr_resolve::project::cargo::target_on(&platform),
        None => rawr_resolve::project::cargo::host_target().clone(),
    }
}

/// The concrete items a runner is prepared with, by the program's path to
/// each one's module: an item by its name, an impl's member as
/// `impl#N::name`, `N` the impl's place among its module's impls
/// (`prepared`, D1120.5).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
    /// Each program path to an item through another module's re-export,
    /// with the path it is bound at in the module that declares it
    /// (D1152.5): `iced::widget::container` is
    /// `__rawr_source_iced_widget::helpers::container`, so a save that
    /// runs that module from source binds the program's import there.
    pub(crate) routes: std::collections::BTreeMap<String, String>,
    /// Each `use` of a function the build binds only once a seed includes
    /// it, by the program's path to the name it binds, with the module that
    /// declares the function, by the program's path to it, and its name: a
    /// route or an opened module's `use` of one that runs from source, and a
    /// private `use` of a native one the set binds nowhere. While no seed
    /// includes it, the name binds nothing a check can, so the module's
    /// text leaves it out (`generic::without_unheld_reexports`, #2698).
    pub(crate) sourced: std::collections::BTreeMap<String, (Box<[ImmutableString]>, String)>,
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Inclusion {
    pub(crate) names: std::collections::BTreeSet<(Box<[ImmutableString]>, String)>,
    pub(crate) follows: std::collections::BTreeSet<String>,
    pub(crate) parts: std::collections::BTreeSet<String>,
    pub(crate) private: bool,
    /// Whether it is a type alias, which rustc expands where it is named,
    /// so its module opens with a body that names it (D1152.5).
    pub(crate) alias: bool,
    /// Where the build binds the item, or a member's impl's type then its
    /// name (`prepared::bound_at`): whether the running build holds it,
    /// or holds its type, is read there, by its identity, whichever path
    /// wrote it (D1156.1).
    pub(crate) bound: Option<String>,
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
                .map(|(module, _)| rawr_runtime::naming::name(module))
                .collect::<std::collections::BTreeSet<_>>();
            for callee in inclusion
                .follows
                .iter()
                .filter(|next| !seen.contains(*next))
            {
                // The callee's module is that of its own name, where it
                // runs: its inclusion names other modules' items too.
                let own = own_name(callee);
                let Some(module) = self
                    .included
                    .get(callee)
                    .and_then(|inclusion| {
                        inclusion
                            .names
                            .iter()
                            .find(|(_, name)| name == own)
                            .or_else(|| inclusion.names.first())
                    })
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
        let mut unincluded = std::collections::BTreeMap::new();
        for (seed, inclusion) in &self.included {
            let own = own_name(seed);
            for (module, name) in &inclusion.names {
                let held = names.get(module).is_some_and(|held| held.contains(name));
                if name == own && !held && !seen.contains(seed) {
                    unincluded.insert((module.clone(), name.clone()), seed.clone());
                }
            }
        }
        Inclusions {
            names,
            natives,
            unincluded,
        }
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
    /// The seed of each from-source item the walk reached that no seed
    /// included, by its module's program path and its name: a body's
    /// path to it misses in the module's program module, as iced_winit's
    /// `window::Manager::new()` in `run_instance`, and the next round
    /// includes it (D1137.2).
    pub(crate) unincluded: std::collections::BTreeMap<(Box<[ImmutableString]>, String), String>,
}

/// The from-source items no seed included, by the program module that
/// would hold each and its name, with the program's path to its crate
/// module and its seed (`Package::crate_source_unincluded`).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[derive(Debug, Default)]
pub(crate) struct Unincluded {
    pub(crate) seeds: std::collections::BTreeMap<(ImmutableString, String), Unheld>,
}

/// The program's path to a crate module and the seed of its item that no
/// seed included ([`Unincluded`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) type Unheld = (Box<[ImmutableString]>, String);

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
impl Unincluded {
    /// The module and seed of the item `path`, a program's path into a
    /// program module of a crate module (`crate::__rawr_crate__..::Name`),
    /// names there, when no seed included it.
    pub(crate) fn of(&self, path: &str) -> Option<Unheld> {
        let path = path.strip_prefix("crate::").unwrap_or(path);
        let mut segments = path.split("::");
        let module = ImmutableString::from(segments.next()?);
        let name = segments.next()?;
        let name = name.split('<').next().unwrap_or(name).to_owned();
        self.seeds.get(&(module, name)).cloned()
    }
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
    /// The source indices among `modules` of kept modules that bind no
    /// prepared item: a failure in one refuses its import, but the check
    /// never goes on past it, as the module's own types need its unit.
    pub(crate) unbound: Vec<usize>,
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

    /// Whether the module at `module` binds its type `name`.
    pub(crate) fn binds_type(&self, module: &[ImmutableString], name: &str) -> bool {
        self.modules
            .get(module)
            .is_some_and(|names| names.contains(name))
    }

    /// Whether a module that imports the type `derived` binds its derives
    /// and concrete trait impls (D1158.1): only a type the set binds and
    /// the direct dependencies make nameable, whose defining module isn't
    /// among `defining`, the opened ones, which bind their own, and only
    /// the first importer, which `claimed` keeps.
    pub(crate) fn imports_derived(
        &self,
        derived: &bound::Derived,
        defining: &std::collections::BTreeSet<Box<[ImmutableString]>>,
        claimed: &mut std::collections::BTreeSet<(Box<[ImmutableString]>, String)>,
    ) -> bool {
        derived.defined().is_some_and(|(module, name)| {
            self.binds_type(module, name)
                && self.seeds_type(module, name)
                && !defining.contains(module)
                && claimed.insert((Box::from(module), name.to_owned()))
        })
    }

    /// Whether the type `name` of `module` is one the direct dependencies
    /// make nameable, which brings its whole set of trait impls (D1158.2).
    pub(crate) fn seeds_type(&self, module: &[ImmutableString], name: &str) -> bool {
        self.instances
            .get(module)
            .is_some_and(|instances| instances.contains_key(&format!("{}{name}", bound::DERIVED)))
    }
}

/// The accessor of a struct's private field `field` (`bound::forwarders`):
/// a method of the struct, or of a private struct's wrapper, `fn(&self) ->
/// &Field`, or with `mutable` its `&mut`. A method, whose borrow of its
/// receiver the output takes, as rawr's API admits it (D1130.3). A body
/// run from source reaches it by its name ([`rawr_lower::accessor`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn field(field: &str, mutable: bool) -> String {
    rawr_lower::accessor(field, mutable)
}

/// The offset of the field `field` of the struct `owner` in its crate's
/// canonical copy (`bound::places`, D1193.2): `const fn() -> usize`,
/// generic over the struct's parameters, which gives `offset_of!(owner,
/// field)` and names neither the struct's lifetimes nor the field's type.
/// A tuple struct's field is named by its index.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn offset(owner: &str, field: &str) -> String {
    format!("{OFFSET}{owner}__{field}")
}

/// The projection of the field `field` of the struct `owner` in its
/// crate's canonical copy (`bound::places`, D1193.2): `fn(&Owner) ->
/// &Field`, generic over the struct's parameters, its lifetimes all late.
/// With [`offset`] it is the pair a field token is minted from.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn place(owner: &str, field: &str) -> String {
    format!("{PLACE}{owner}__{field}")
}

/// The token of the field `field` of the struct `owner` in its crate's
/// canonical copy (`bound::minted`, D1194.2): `const fn() ->
/// rawr_field::Member<..>`, generic over the struct's type and const
/// parameters, minted with `field!` or `member!` in the struct's own
/// module.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn token(owner: &str, field: &str) -> String {
    format!("{TOKEN}{owner}__{field}")
}

/// The keyed token of the field `field` of the struct `owner` in its
/// crate's canonical copy (`bound::minted`, D1194.3): `fn() ->
/// rawr_field::Keyed`, [`token`]'s without its types, which names no type
/// a crate may keep private.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn keyed(owner: &str, field: &str) -> String {
    format!("{KEYED}{owner}__{field}")
}

/// The prefixes of a field's token and keyed token ([`token`], [`keyed`]),
/// which no name a crate writes starts with.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const TOKEN: &str = "__rawr_token__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const KEYED: &str = "__rawr_keyed__";

/// The prefixes of a field's offset and projection (`offset`, `place`),
/// which no name a crate writes starts with.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const OFFSET: &str = "__rawr_offset__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const PLACE: &str = "__rawr_place__";

/// The prefixes of the methods of a private enum's wrapper that make its
/// structural surface (`bound::forwarders`, D1130.3), which no name a
/// crate writes starts with.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const TESTED: &str = "__rawr_is__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const TAKEN: &str = "__rawr_take__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const DISCRIMINANT: &str = "__rawr_discriminant__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const FIELDS_MUT: &str = "__rawr_fields_mut__";

/// The method of a private enum's wrapper that reads its discriminant,
/// `fn(&self) -> usize`, the index of its variant among `variants`, in
/// declared order, which its name spells: the variants a match covers.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn discriminant(variants: &[&str]) -> String {
    format!("{DISCRIMINANT}{}", variants.join("__"))
}

/// The method of a private enum's wrapper that reads its discriminant
/// against its variant `variant`, `fn(&self) -> bool`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn tested(variant: &str) -> String {
    format!("{TESTED}{variant}")
}

/// The method of a private enum's wrapper that lends the field `field` of
/// its variant `variant`, a tuple variant's by its index, `fn(&self) ->
/// &Field`, or with `mutable` its `&mut`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn variant_field(variant: &str, field: &str, mutable: bool) -> String {
    self::field(&format!("{variant}__{field}"), mutable)
}

/// The method of a private enum's wrapper that lends each field of its
/// variant `variant` mutably at once, `fn(&mut self) -> Option<(&mut
/// Field, ..)>`, disjoint places of one borrow (D1144.2).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn variant_fields_mut(variant: &str) -> String {
    format!("{FIELDS_MUT}{variant}")
}

/// The method of a private enum's wrapper that consumes it at its variant
/// `variant` into its fields, `fn(self) -> (Field, ..)`, which only an
/// enum with no `Drop` has.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn taken(variant: &str) -> String {
    format!("{TAKEN}{variant}")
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

/// The directory in a project's Rawr directory that keeps what its checks
/// found the program runs from source (D1120.2, D1140): the file
/// [`RECORDS`] in it.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const KEPT: &str = "crate-source-modules";

/// The file in [`KEPT`] that holds each record a check found, one a line:
/// what found it ([`Cause`]), then the instance's [`seed`] and the
/// program's path to its module, tab-separated. Its name carries the
/// format of the rule that makes a record, so a record of another rule is
/// read as none and goes at the next write ([`keep_in`]). Format 1 records
/// a callee's seed at its own name's module, not its inclusion's first.
/// Format 2 keeps a crate module's record by the sources of the rawr whose
/// check found it ([`Cause::field`]). Format 3 keeps a program item's
/// record by them too.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const RECORDS: &str = "records.3";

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

/// What a check found an instance that runs from source by (D1140): the
/// program item whose check needed it, by that item's own inputs, or the
/// crate module run from source whose body needed it, a crate cell the
/// configuration fixes (D1129.2).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    /// A program item, by its [`program_items`] key.
    Item(String),
    /// A crate module run from source, by the program's path to it.
    Module(Box<[ImmutableString]>),
    /// A crate module run from source, by the program's path to it, one
    /// of whose items no seed includes failed to resolve (D1152.4,
    /// #2698): its record keeps the item's name where a seed goes, and
    /// the module's next text leaves the item out ([`failed_in`]).
    Failed(Box<[ImmutableString]>),
}

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
impl Cause {
    /// The record line's first field, written by rawr whose sources'
    /// digest is `build` (`import::BUILD`). A record is that rawr's
    /// check's reading of a program item or a crate module's body, so it
    /// carries the digest: the next write by rawr built from other
    /// sources, which may read the item or body otherwise, drops it, and so
    /// does a check by such rawr as it reads ([`records_read`]). A program
    /// item's record is kept by the item's own text too, which its key
    /// covers (D1140). A runner's prebuilt rawr has a digest of its own, so
    /// it reads the text its check read, from its snapshot, and keeps its
    /// rounds' records under its check's digest ([`RECORDS_BUILD`]).
    fn field(&self, build: &str) -> String {
        match self {
            Self::Item(key) => format!("item {build} {key}"),
            Self::Module(path) => format!("module {build} {}", path.join("::")),
            Self::Failed(path) => format!("failed {build} {}", path.join("::")),
        }
    }
}

/// The program item's key a record line's first field `cause` names,
/// when rawr of the sources' digest `build` wrote it, or any rawr for
/// `None` ([`Cause::Item`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn item_cause<'c>(cause: &'c str, build: Option<&str>) -> Option<&'c str> {
    let (made, key) = cause.strip_prefix("item ")?.split_once(' ')?;
    build.is_none_or(|build| made == build).then_some(key)
}

/// The module a failed item's record line's first field `cause` names,
/// when rawr of the sources' digest `build` wrote it, or any rawr for
/// `None` ([`Cause::Failed`]): its reading of the item is that rawr's.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn failed_cause<'c>(cause: &'c str, build: Option<&str>) -> Option<&'c str> {
    let (made, module) = cause.strip_prefix("failed ")?.split_once(' ')?;
    build.is_none_or(|build| made == build).then_some(module)
}

/// The items of crate modules run from source that failed to resolve
/// where no seed included them, by the program's path to each module, as
/// the records' text `text` keeps them ([`Cause::Failed`]): each module's
/// text leaves out those no seed includes (D1152.4).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn failed_in(
    text: &str,
) -> std::collections::BTreeMap<Box<[ImmutableString]>, std::collections::BTreeSet<String>> {
    let mut failed = std::collections::BTreeMap::<_, std::collections::BTreeSet<String>>::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let (Some(cause), Some(name)) = (fields.next(), fields.next()) else {
            continue;
        };
        if let Some(module) = failed_cause(cause, None) {
            let module = module.split("::").map(ImmutableString::from).collect();
            failed.entry(module).or_default().insert(name.to_owned());
        }
    }
    failed
}

/// The module a crate module's record line's first field `cause` names,
/// when rawr of the sources' digest `build` wrote it, or any rawr for
/// `None` ([`Cause::field`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn module_cause<'c>(cause: &'c str, build: Option<&str>) -> Option<&'c str> {
    let (made, frame) = cause.strip_prefix("module ")?.split_once(' ')?;
    build.is_none_or(|build| made == build).then_some(frame)
}

/// What a check's failure in a source is kept by (D1140), before its
/// place in the source is read ([`Origin::cause`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A program source, by its path and the length of the file's own
    /// text, which the expansions of its macro calls are laid out after:
    /// the item at the failure's place.
    Program(std::path::PathBuf, usize),
    /// A source of a crate module run from source, by the program's path
    /// to the module.
    Module(Box<[ImmutableString]>),
    /// Another package's source, which keeps nothing.
    Other,
}

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
impl Origin {
    /// The cause of a failure at byte `at` of `text`, the source's text
    /// with its expansions, at a place of the file's own text: a place in
    /// an expansion is its call's, as a diagnostic reports it.
    pub(crate) fn cause(&self, text: &str, at: usize) -> Option<Cause> {
        match self {
            Self::Program(path, file) => {
                program_item(path, text.get(..*file)?, at).map(Cause::Item)
            }
            Self::Module(path) => Some(Cause::Module(path.clone())),
            Self::Other => None,
        }
    }
}

/// The key of each item of the program sources `sources`, each by its
/// path and text: a digest of the item's path and its own text, which a
/// save that leaves the item as it was keeps (D1140). Each source's whole
/// text keys what a failure in no item finds.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn program_items<'a>(
    sources: impl Iterator<Item = (&'a std::path::Path, &'a str)>,
) -> std::collections::BTreeSet<String> {
    let mut keys = std::collections::BTreeSet::new();
    for (path, text) in sources {
        keys.insert(item_key(path, text));
        let tokens = rawr_resolve::project::polyglot::placed(text);
        for item in rawr_resolve::project::polyglot::module_items(text, &tokens) {
            if let Some(own) = text.get(item.bytes.clone()) {
                keys.insert(item_key(path, own));
            }
        }
    }
    keys
}

/// The [`program_items`] key of the item of `text`, the program source at
/// `path`, that holds byte `at`, else of the whole source.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn program_item(path: &std::path::Path, text: &str, at: usize) -> Option<String> {
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let own = rawr_resolve::project::polyglot::module_items(text, &tokens)
        .into_iter()
        .find(|item| item.bytes.contains(&at))
        .and_then(|item| text.get(item.bytes))
        .unwrap_or(text);
    Some(item_key(path, own))
}

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn item_key(path: &std::path::Path, own: &str) -> String {
    use sha2::Digest as _;
    let mut digest = sha2::Sha256::new();
    digest.update(path.as_os_str().as_encoded_bytes());
    digest.update([0]);
    digest.update(own.as_bytes());
    digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The seeds of the instances that run from source for the program whose
/// items are `items`, kept in `rawr` (D1140): each one's [`seed`] and the
/// program's path to its module. They are the records of the program's
/// items, closed over the records of the crate modules those reach
/// (D1129.2). A record of an item the program no longer has is no seed.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn seeds_in(
    rawr: &std::path::Path,
    items: &std::collections::BTreeSet<String>,
) -> Vec<(String, Box<[ImmutableString]>)> {
    seeds_of(&records_read(rawr), items)
}

/// The crate instances that the records kept for the Cargo project at
/// `root` say a program item runs from source, whichever item each is kept
/// for: what a background native build grows the runner by (D1152.7 step
/// 9). A save whose runner ran a new instance from source adds to it.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[must_use]
pub fn recorded(root: &std::path::Path) -> std::collections::BTreeSet<Box<str>> {
    recorded_in(&rawr_location::rawr_directory_here(root))
}

/// [`recorded`] in the Rawr directory `rawr`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn recorded_in(rawr: &std::path::Path) -> std::collections::BTreeSet<Box<str>> {
    records_read(rawr)
        .lines()
        .filter(|line| line.starts_with("item "))
        .filter_map(|line| line.split_once('\t'))
        .map(|(_, seed)| seed.into())
        .collect()
}

/// Forget each program item's record, kept for the Cargo project at
/// `root`, of an instance among `seeds`, as [`recorded`] names them, once
/// the runner's growth runs them natively (D1148.3): a later check holds
/// them natively, as the grown build does, and a save that finds one it
/// can't hold records it again. The growth is the only writer of what it
/// forgets. The lines forgotten come back.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub fn forget(
    root: &std::path::Path,
    seeds: &std::collections::BTreeSet<Box<str>>,
) -> std::io::Result<String> {
    forget_in(&rawr_location::rawr_directory_here(root), seeds)
}

/// [`forget`] in the Rawr directory `rawr`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn forget_in(
    rawr: &std::path::Path,
    seeds: &std::collections::BTreeSet<Box<str>>,
) -> std::io::Result<String> {
    let file = records_file(rawr);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let (forgotten, kept): (Vec<&str>, Vec<&str>) =
        text.lines().partition(|line| set_aside(line, seeds));
    if forgotten.is_empty() {
        return Ok(String::new());
    }
    write_records(&file, &kept)?;
    Ok(forgotten.iter().map(|line| format!("{line}\n")).collect())
}

/// Replace the records file `file` with `lines`, through a file of its
/// own, so a reader never sees half of it.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn write_records(file: &std::path::Path, lines: &[&str]) -> std::io::Result<()> {
    let mut written = lines.join("\n");
    if !written.is_empty() {
        written.push('\n');
    }
    let partial = file.with_extension("partial");
    std::fs::write(&partial, written).and_then(|()| std::fs::rename(&partial, file))
}

/// The file in the Rawr directory `rawr` that keeps the records of what
/// runs from source ([`RECORDS`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn records_file(rawr: &std::path::Path) -> std::path::PathBuf {
    rawr.join(KEPT).join(RECORDS)
}

/// The records kept in `rawr` a check reads: a crate module's record rawr
/// of other sources wrote goes from the file as the check reads it, since
/// that rawr's reading of the module's body isn't this one's
/// ([`Cause::field`]). A runner reads the text its check read instead,
/// which its snapshot carries, whatever rawr it is.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn records_read(rawr: &std::path::Path) -> String {
    let text = records_read_by(rawr, &RECORDS_BUILD);
    SET_ASIDE.with_borrow(|aside| {
        if aside.is_empty() {
            return text;
        }
        text.lines()
            .filter(|line| !set_aside(line, aside))
            .map(|line| format!("{line}\n"))
            .collect()
    })
}

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
std::thread_local! {
    /// The instances whose program items' records this thread's checks
    /// read as absent ([`setting_aside`]).
    static SET_ASIDE: std::cell::RefCell<std::collections::BTreeSet<Box<str>>> =
        const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

/// Run `work` with each program item's record of an instance among
/// `seeds`, as [`recorded`] names them, read as absent on this thread,
/// and the records file as it is: a background native build's check then
/// holds them natively where its build can, as a first start would, and
/// the saves its owner takes meanwhile read the file whole (D1148.3).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub fn setting_aside<R>(
    seeds: &std::collections::BTreeSet<Box<str>>,
    work: impl FnOnce() -> R,
) -> R {
    struct Restore(std::collections::BTreeSet<Box<str>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SET_ASIDE.set(std::mem::take(&mut self.0));
        }
    }
    let _restore = Restore(SET_ASIDE.replace(seeds.clone()));
    work()
}

/// Whether the record `line` is a program item's record of an instance
/// among `seeds`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn set_aside(line: &str, seeds: &std::collections::BTreeSet<Box<str>>) -> bool {
    line.starts_with("item ")
        && line
            .split_once('\t')
            .is_some_and(|(_, seed)| seeds.contains(seed))
}

/// The sources' digest the records of what runs from source are kept
/// under: the check's rawr's (`import::BUILD`), which its owner passes to
/// each runner it starts, whose prebuilt rawr has a digest of its own. So
/// a runner's round keeps its crate modules' records as its check's
/// reading of the same bodies, and its write keeps the check's (D1140.2).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
static RECORDS_BUILD: std::sync::LazyLock<Box<str>> = std::sync::LazyLock::new(|| {
    std::env::var("RAWR_RECORDS_BUILD")
        .map_or_else(|_| crate::import::BUILD.into(), String::into_boxed_str)
});

/// [`records_read`] by rawr of the sources' digest `build`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn records_read_by(rawr: &std::path::Path, build: &str) -> String {
    let file = records_file(rawr);
    let Ok(text) = std::fs::read_to_string(&file) else {
        return String::new();
    };
    let kept = readable_by(&text, build);
    if kept != text {
        let partial = file.with_extension("partial");
        let _ = std::fs::write(&partial, &kept).and_then(|()| std::fs::rename(&partial, &file));
    }
    kept
}

/// The records of `text` rawr of the sources' digest `build` reads: each
/// item's, crate module's and failed item's that rawr wrote.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn readable_by(text: &str, build: &str) -> String {
    text.lines()
        .filter(|line| {
            let cause = line.split('\t').next().unwrap_or_default();
            item_cause(cause, Some(build)).is_some()
                || module_cause(cause, Some(build)).is_some()
                || failed_cause(cause, Some(build)).is_some()
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// The records file of the Rawr directory `rawr` at the path a snapshot
/// holds it by: under `rawr` made canonical, where it can be.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn records_path(rawr: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(rawr).map_or_else(|_| records_file(rawr), |rawr| records_file(&rawr))
}

/// The seeds of the instances that run from source for the program whose
/// items are `items`, from the records' text `text` ([`seeds_in`]).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn seeds_of(
    text: &str,
    items: &std::collections::BTreeSet<String>,
) -> Vec<(String, Box<[ImmutableString]>)> {
    seeds_carrying(text, items, &Carried::default())
}

/// What a runner's earlier compiles ran from source (D1165.1): every seed
/// a successful compile in the runner used, each with the program's path
/// to its module. A from-source crate item belongs to the runner, not to
/// a generation, so a save that stops naming a crate type a live value,
/// frame or held callable still needs keeps it, in its unchanged form.
/// The set lives in the runner's memory alone, never in the records file
/// (D1165.2, D1140.3): a cold start begins from the program's own reach,
/// and the set only grows (D1165.5).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Carried(Vec<(String, Box<[ImmutableString]>)>);

#[cfg(feature = "rust-import")]
impl Carried {
    /// The set with each seed of `used`, what a successful compile ran
    /// from source, joined in, sorted and each once.
    #[must_use]
    pub(crate) fn joined(mut self, used: &[(String, Box<[ImmutableString]>)]) -> Self {
        self.0.extend(used.iter().cloned());
        self.0.sort();
        self.0.dedup();
        self
    }

    /// The set with each seed of `other` joined in.
    #[must_use]
    pub(crate) fn union(self, other: &Self) -> Self {
        self.joined(&other.0)
    }
}

/// [`seeds_of`] joined with what the runner carries (D1165.1): the
/// records of the program's items and every seed in `carried`, closed
/// over the records of the crate modules any of them reach (D1129.2).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn seeds_carrying(
    text: &str,
    items: &std::collections::BTreeSet<String>,
    carried: &Carried,
) -> Vec<(String, Box<[ImmutableString]>)> {
    let records = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some((fields.next()?, fields.next()?, fields.next()?))
        })
        .collect::<Vec<_>>();
    let mut seeds = Vec::<(String, Box<[ImmutableString]>)>::new();
    let add = |seed: &str, module: &str, seeds: &mut Vec<_>| {
        let module = module
            .split("::")
            .map(ImmutableString::from)
            .collect::<Box<[_]>>();
        let found = (seed.to_owned(), module);
        if !seeds.contains(&found) {
            seeds.push(found);
            true
        } else {
            false
        }
    };
    for (seed, module) in &carried.0 {
        let found = (seed.clone(), module.clone());
        if !seeds.contains(&found) {
            seeds.push(found);
        }
    }
    for (cause, seed, module) in &records {
        if item_cause(cause, None).is_some_and(|key| items.contains(key)) {
            add(seed, module, &mut seeds);
        }
    }
    // A crate module's records apply once a seed runs in it, and their
    // seeds may reach others.
    loop {
        let mut grew = false;
        for (cause, seed, module) in &records {
            let Some(frame) = module_cause(cause, None) else {
                continue;
            };
            if seeds.iter().any(|(_, path)| path.join("::") == frame) {
                grew |= add(seed, module, &mut seeds);
            }
        }
        if !grew {
            break;
        }
    }
    seeds.sort();
    seeds
}

/// The crate modules rawr reads generic code from for the program whose
/// items are `items`, in the project whose Rawr directory is `rawr`: the
/// modules of its [`seeds_in`], sorted.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn modules_in(
    rawr: &std::path::Path,
    items: &std::collections::BTreeSet<String>,
) -> Vec<Box<[ImmutableString]>> {
    modules_of(&seeds_in(rawr, items))
}

/// The crate modules of the seeds `seeds` ([`modules_in`]), sorted.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn modules_of(
    seeds: &[(String, Box<[ImmutableString]>)],
) -> Vec<Box<[ImmutableString]>> {
    let mut modules = seeds
        .iter()
        .map(|(_, module)| module.clone())
        .filter(|module| module.len() >= 2)
        .collect::<Vec<_>>();
    modules.sort();
    modules.dedup();
    modules
}

/// Keep `found`, each instance's module and its [`seed`], as records of
/// `cause` among those kept in `rawr`, and whether that grew them
/// (D1140). A record of an item not among `items`, the program's, is
/// dropped: the program no longer has that item.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn keep_in(
    rawr: &std::path::Path,
    items: &std::collections::BTreeSet<String>,
    cause: &Cause,
    found: &[(Box<[ImmutableString]>, String)],
) -> bool {
    keep_by(rawr, items, cause, found, &RECORDS_BUILD)
}

/// [`keep_in`] by rawr of the sources' digest `build`: a record rawr of
/// other sources wrote is dropped, as one of an item the program no longer
/// has is.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn keep_by(
    rawr: &std::path::Path,
    items: &std::collections::BTreeSet<String>,
    cause: &Cause,
    found: &[(Box<[ImmutableString]>, String)],
    build: &str,
) -> bool {
    let directory = rawr.join(KEPT);
    let file = directory.join(RECORDS);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut kept = text
        .lines()
        .filter(|line| {
            let cause = line.split('\t').next().unwrap_or_default();
            item_cause(cause, Some(build)).is_some_and(|key| items.contains(key))
                || module_cause(cause, Some(build)).is_some()
                || failed_cause(cause, Some(build)).is_some()
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let pruned = kept.len() != text.lines().count();
    let before = kept.len();
    let field = cause.field(build);
    for (path, seed) in found {
        let line = format!("{field}\t{seed}\t{}", path.join("::"));
        if !kept.contains(&line) {
            kept.push(line);
        }
    }
    let grew = kept.len() != before;
    if !grew && !pruned {
        return false;
    }
    kept.sort_unstable();
    let mut written = kept.join("\n");
    written.push('\n');
    // Another form's files, as a whole program's, go.
    if let Ok(entries) = std::fs::read_dir(&directory) {
        for entry in entries.flatten() {
            if entry.file_name() != RECORDS {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let partial = directory.join(format!("{RECORDS}.partial"));
    let wrote = std::fs::create_dir_all(&directory)
        .and_then(|()| std::fs::write(&partial, written))
        .and_then(|()| std::fs::rename(&partial, &file))
        .is_ok();
    wrote && grew
}

#[cfg(all(test, feature = "rust-import", not(target_arch = "wasm32")))]
mod imported_tests {
    use rawr_runtime::ImmutableString;

    /// A type's derives and concrete trait impls bind once: in the
    /// module that defines them when it is opened, else in the first
    /// module that imports it, and only for a type the direct
    /// dependencies make nameable (D1158.1–2).
    #[test]
    fn a_types_derives_bind_once_and_only_for_a_seed() {
        let module: Box<[ImmutableString]> = Box::new(["kit".into(), "border".into()]);
        let derived = super::bound::derived(
            "#[derive(Clone, Default)]\npub struct Border;\n",
            "Border",
            &|name| Some(name.to_owned()),
        )
        .expect("the type's derives")
        .defined_at(module.clone(), "Border");
        let mut prepared = super::Prepared::default();
        prepared
            .modules
            .entry(module.clone())
            .or_default()
            .insert("Border".to_owned());
        let none = std::collections::BTreeSet::new();
        let mut claimed = std::collections::BTreeSet::new();
        // Not a seed: a record's member brings only itself.
        assert!(!prepared.imports_derived(&derived, &none, &mut claimed));
        prepared
            .instances
            .entry(module.clone())
            .or_default()
            .entry(format!("{}Border", super::bound::DERIVED))
            .or_default()
            .insert(Vec::new());
        // Its defining module is opened: that module binds them.
        let defining = [module].into_iter().collect();
        assert!(!prepared.imports_derived(&derived, &defining, &mut claimed));
        // Else the first importer alone.
        assert!(prepared.imports_derived(&derived, &none, &mut claimed));
        assert!(!prepared.imports_derived(&derived, &none, &mut claimed));
    }
}

#[cfg(test)]
mod name_tests {
    /// A crate module's program module names its crate first, which a
    /// `crate::` path in it starts at.
    #[test]
    fn a_program_modules_crate_is_its_first_segment() {
        let module = rawr_runtime::naming::name(&["events", "widgets"]);
        assert_eq!(rawr_runtime::naming::crate_of(&module), Some("events"));
        assert_eq!(rawr_runtime::naming::crate_of("widgets"), None);
        // A crate the program reaches through its hidden source dependency
        // has a name that starts with `__`: its modules' paths at that
        // crate stay its own, never another crate's (#2698).
        let hidden = rawr_runtime::naming::name(&["__rawr_source_iced_core", "layout"]);
        assert_eq!(
            rawr_runtime::naming::crate_of(&hidden),
            Some("__rawr_source_iced_core")
        );
        assert_eq!(rawr_runtime::naming::crate_of("__rawr_crate______"), None);
    }
}

#[cfg(all(test, feature = "rust-import", not(target_arch = "wasm32")))]
mod records_tests {
    use super::{
        forget_in, keep_by, keep_in, modules_in, program_item, program_items, recorded_in,
        records_file, records_read, records_read_by, seeds_carrying, seeds_in, seeds_of,
        setting_aside, Carried, Cause,
    };
    use rawr_runtime::ImmutableString;
    use std::path::Path;

    fn path(text: &str) -> Box<[ImmutableString]> {
        text.split("::").map(ImmutableString::from).collect()
    }

    /// A save reuses the records of the items it left as they were and
    /// none of the items it changed or removed, and a crate module's
    /// records follow wherever a seed runs in it (D1140, D1129.2).
    #[test]
    fn a_save_keeps_the_records_of_the_items_it_left_as_they_were() {
        let rawr = std::env::temp_dir().join(format!("rawr-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rawr);
        let main = Path::new("/p/src/main.rs");
        let before = "fn view() { canvas(Sketch) }\n\nimpl Program for Sketch {\n    fn draw(&self) { pen.stroke(\"a\") }\n}\n";
        let after = before.replace("\"a\"", "\"a edited\"");
        let items = program_items([(main, before)].into_iter());
        let view = program_item(main, before, before.find("canvas").unwrap()).unwrap();
        let draw = program_item(main, before, before.find("stroke").unwrap()).unwrap();
        assert_ne!(view, draw);
        let canvas = (path("events::canvas"), "events|canvas|canvas".to_owned());
        let update = (
            path("events::canvas"),
            "events|canvas|Program::update".to_owned(),
        );
        let pen = (path("events::pen"), "events|pen|Pen".to_owned());
        assert!(keep_in(
            &rawr,
            &items,
            &Cause::Item(view.clone()),
            std::slice::from_ref(&canvas)
        ));
        assert!(keep_in(
            &rawr,
            &items,
            &Cause::Item(draw),
            std::slice::from_ref(&update)
        ));
        assert!(!keep_in(
            &rawr,
            &items,
            &Cause::Item(view),
            std::slice::from_ref(&canvas)
        ));
        // A body run from source in `canvas` needed `Pen`.
        assert!(keep_in(
            &rawr,
            &items,
            &Cause::Module(path("events::canvas")),
            std::slice::from_ref(&pen)
        ));
        let seeds = |items| {
            seeds_in(&rawr, items)
                .into_iter()
                .map(|(seed, _)| seed)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            seeds(&items),
            [
                "events|canvas|Program::update",
                "events|canvas|canvas",
                "events|pen|Pen"
            ]
        );
        // The save changed `draw` alone: `view`'s records stand, and the
        // crate module's follow them.
        let saved = program_items([(main, after.as_str())].into_iter());
        assert_eq!(seeds(&saved), ["events|canvas|canvas", "events|pen|Pen"]);
        assert_eq!(
            modules_in(&rawr, &saved),
            [path("events::canvas"), path("events::pen")]
        );
        // The save's rounds find what the changed item needs, and drop the
        // records of the item it replaced.
        let draw = program_item(main, &after, after.find("stroke").unwrap()).unwrap();
        assert!(keep_in(&rawr, &saved, &Cause::Item(draw), &[update]));
        assert_eq!(seeds(&items), ["events|canvas|canvas", "events|pen|Pen"]);
        assert_eq!(
            seeds(&saved),
            [
                "events|canvas|Program::update",
                "events|canvas|canvas",
                "events|pen|Pen"
            ]
        );
        let _ = std::fs::remove_dir_all(&rawr);
    }

    /// A native build's check reads the program items' records of the
    /// instances it grows as absent while the file stays whole, and the
    /// growth forgets them once it runs them natively, whichever item each
    /// is kept for, keeping a crate module's (D1148.3).
    #[test]
    fn a_native_build_sets_aside_then_forgets_what_items_ran_from_source() {
        let rawr = std::env::temp_dir().join(format!("rawr-records-grown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rawr);
        let main = Path::new("/p/src/main.rs");
        let text = "fn view() { container(text(\"a\")) }\nfn other() { container(text(\"b\")) }\n";
        let items = program_items([(main, text)].into_iter());
        let container = (
            path("widget::container"),
            "widget|container|Container".to_owned(),
        );
        let tree = (path("core::tree"), "core|tree|Tree::new".to_owned());
        for at in ["view", "other"] {
            let item = program_item(main, text, text.find(at).unwrap()).unwrap();
            keep_in(
                &rawr,
                &items,
                &Cause::Item(item),
                std::slice::from_ref(&container),
            );
        }
        let view = program_item(main, text, text.find("view").unwrap()).unwrap();
        keep_in(
            &rawr,
            &items,
            &Cause::Item(view),
            std::slice::from_ref(&tree),
        );
        keep_in(
            &rawr,
            &items,
            &Cause::Module(path("widget::container")),
            std::slice::from_ref(&tree),
        );
        let recorded = recorded_in(&rawr);
        let grown = "widget|container|Container\twidget::container";
        assert_eq!(
            recorded.iter().map(|seed| &**seed).collect::<Vec<_>>(),
            ["core|tree|Tree::new\tcore::tree", grown]
        );
        let before = std::fs::read_to_string(records_file(&rawr)).unwrap();
        let grown_set = [Box::from(grown)].into();
        let aside = setting_aside(&grown_set, || recorded_in(&rawr));
        assert_eq!(
            aside.iter().map(|seed| &**seed).collect::<Vec<_>>(),
            ["core|tree|Tree::new\tcore::tree"],
            "a native build's thread reads them as absent"
        );
        assert_eq!(
            std::fs::read_to_string(records_file(&rawr)).unwrap(),
            before,
            "the file stays whole while it builds"
        );
        assert_eq!(recorded_in(&rawr).len(), 2, "other threads read them all");
        let forgotten = forget_in(&rawr, &grown_set).unwrap();
        assert_eq!(forgotten.lines().count(), 2, "both items' records");
        assert_eq!(
            recorded_in(&rawr)
                .iter()
                .map(|seed| &**seed)
                .collect::<Vec<_>>(),
            ["core|tree|Tree::new\tcore::tree"]
        );
        assert!(
            records_read(&rawr)
                .lines()
                .any(|line| line.starts_with("module ")),
            "a crate module's record stays"
        );
        let _ = std::fs::remove_dir_all(&rawr);
    }

    /// A save whose program stops naming a crate item an earlier compile
    /// ran from source still runs it from source in a runner that carries
    /// what that compile used, with what the item's crate module's records
    /// reach, while the records file holds only the program's own reach
    /// (D1165.1, D1165.2).
    #[test]
    fn a_runner_carries_what_its_earlier_compiles_ran_from_source() {
        let rawr =
            std::env::temp_dir().join(format!("rawr-records-carried-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rawr);
        let main = Path::new("/p/src/main.rs");
        let before = "fn view() { column![container(text(\"framed\"))] }\n";
        let after = "fn view() { row![text(\"plain\")] }\n";
        let items = program_items([(main, before)].into_iter());
        let view = program_item(main, before, before.find("container").unwrap()).unwrap();
        let container = (
            path("widget::container"),
            "widget|container|Container".to_owned(),
        );
        let tree = (path("core::tree"), "core|tree|Tree::new".to_owned());
        assert!(keep_in(
            &rawr,
            &items,
            &Cause::Item(view),
            std::slice::from_ref(&container)
        ));
        let first = seeds_of(&records_read(&rawr), &items);
        let carried = Carried::default().joined(&first);
        // A body run from source in `container` needed `Tree::new`, which a
        // later round keeps by the crate module.
        let saved = program_items([(main, after)].into_iter());
        assert!(keep_in(
            &rawr,
            &saved,
            &Cause::Module(path("widget::container")),
            std::slice::from_ref(&tree)
        ));
        let names = |seeds: Vec<(String, Box<[ImmutableString]>)>| {
            seeds.into_iter().map(|(seed, _)| seed).collect::<Vec<_>>()
        };
        let records = records_read(&rawr);
        // The program's own reach no longer names the container.
        assert!(names(seeds_of(&records, &saved)).is_empty());
        assert_eq!(
            names(seeds_carrying(&records, &saved, &carried)),
            ["core|tree|Tree::new", "widget|container|Container"]
        );
        // The file keeps no record of the carried item.
        assert!(
            !std::fs::read_to_string(rawr.join(super::KEPT).join(super::RECORDS))
                .unwrap()
                .contains("item ")
        );
        // A cold start carries nothing.
        assert!(names(seeds_carrying(&records, &saved, &Carried::default())).is_empty());
        let _ = std::fs::remove_dir_all(&rawr);
    }

    /// Every record carries the digest of the sources of the rawr whose
    /// check found it: a check by rawr of other sources drops a program
    /// item's record and a crate module's as it reads, so an instance an
    /// older rawr couldn't hold natively doesn't stay run from source, and
    /// a runner reads the text its check read (D1140).
    #[test]
    fn a_record_by_other_sources_goes_at_a_checks_read() {
        let rawr = std::env::temp_dir().join(format!("rawr-records-built-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rawr);
        let main = Path::new("/p/src/main.rs");
        let text = "fn view() { canvas(Sketch) }\n";
        let items = program_items([(main, text)].into_iter());
        let view = program_item(main, text, text.find("canvas").unwrap()).unwrap();
        let canvas = (path("events::canvas"), "events|canvas|canvas".to_owned());
        let channel = (path("parts::channel"), "parts|channel|Noted".to_owned());
        assert!(keep_by(
            &rawr,
            &items,
            &Cause::Item(view),
            &[canvas],
            "0123"
        ));
        // A buggy rawr's check of `canvas`'s body needed `Noted`.
        assert!(keep_by(
            &rawr,
            &items,
            &Cause::Module(path("events::canvas")),
            &[channel],
            "0123"
        ));
        let seeds = |build: &str| {
            seeds_of(&records_read_by(&rawr, build), &items)
                .into_iter()
                .map(|(seed, _)| seed)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            seeds("0123"),
            ["events|canvas|canvas", "parts|channel|Noted"]
        );
        // The rawr that fixed it reads none of the other rawr's records,
        // and they go from the file as it reads, though it found nothing
        // new to write.
        assert!(seeds("4567").is_empty());
        assert!(
            std::fs::read_to_string(rawr.join(super::KEPT).join(super::RECORDS))
                .unwrap()
                .is_empty()
        );
        // It keeps its own records of `view` and `canvas`.
        let canvas = (path("events::canvas"), "events|canvas|canvas".to_owned());
        let pen = (path("events::pen"), "events|pen|Pen".to_owned());
        let view = program_item(main, text, text.find("canvas").unwrap()).unwrap();
        assert!(keep_by(
            &rawr,
            &items,
            &Cause::Item(view),
            &[canvas],
            "4567"
        ));
        assert!(keep_by(
            &rawr,
            &items,
            &Cause::Module(path("events::canvas")),
            &[pen],
            "4567"
        ));
        let checked = records_read_by(&rawr, "4567");
        assert_eq!(seeds("4567"), ["events|canvas|canvas", "events|pen|Pen"]);
        // A runner, a rawr of its own digest, reads the text its check
        // read, which its snapshot carries.
        assert_eq!(
            seeds_of(&checked, &items)
                .into_iter()
                .map(|(seed, _)| seed)
                .collect::<Vec<_>>(),
            ["events|canvas|canvas", "events|pen|Pen"]
        );
        let _ = std::fs::remove_dir_all(&rawr);
    }

    /// A failure in a program source is kept by an item of the file's own
    /// text, never by the expansions laid out after it: the key is one of
    /// the program's items, whose records its seeds read (D1140).
    #[test]
    fn a_program_failure_is_kept_by_an_item_of_the_files_own_text() {
        let main = Path::new("/p/src/main.rs");
        let file = "fn view() -> String { shown!(framed(Label)) }\n";
        let laid = format!("{file}\nShown::shown(&framed(Label))");
        let items = program_items([(main, file)].into_iter());
        let origin = super::Origin::Program(main.to_path_buf(), file.len());
        // In the item, and in the expansion past the file.
        for at in [file.find("framed").unwrap(), laid.rfind("framed").unwrap()] {
            let Some(Cause::Item(key)) = origin.cause(&laid, at) else {
                panic!("no item at {at}");
            };
            assert!(items.contains(&key), "{key} at {at}");
        }
    }
}

#[cfg(test)]
mod included_tests {
    use super::{Inclusion, Prepared};
    use rawr_runtime::ImmutableString;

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
                    alias: false,
                    bound: None,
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
        // A callee's inclusion names another module's item, first in sort
        // order: its seed's module is still its own name's.
        if let Some(positioned) = prepared.included.get_mut("w|layout|positioned") {
            positioned
                .names
                .insert((module("w::align"), "Aligned".to_owned()));
        }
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
            .map(|native| {
                (
                    native.frame.to_string(),
                    native.name(),
                    native.module.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            natives,
            [(
                rawr_runtime::naming::name(&container).to_string(),
                "positioned",
                module("w::layout")
            )]
        );
    }

    /// An item the walk reached that no seed included is kept by its
    /// module's program path and its name, so a from-source body's path
    /// into that module's program module that misses it finds its seed,
    /// as iced_winit's `run_instance` writes `window::Manager::new()`
    /// (D1137.2). An included item is no such miss.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn an_item_no_seed_included_is_found_by_its_program_modules_path() {
        let module = |path: &str| -> Box<[ImmutableString]> {
            path.split("::").map(ImmutableString::from).collect()
        };
        let mut prepared = Prepared::default();
        for (seed, at, name) in [
            ("w||run", "w", "run"),
            ("w|window|Manager", "w::window", "Manager"),
            ("w|window|impl#0::new", "w::window", "Manager"),
        ] {
            prepared.included.insert(
                seed.to_owned(),
                Inclusion {
                    names: [(module(at), name.to_owned())].into(),
                    ..Inclusion::default()
                },
            );
        }
        let root = module("w");
        let inclusions = prepared.included_for([("w||run", &root[..])]);
        let window = module("w::window");
        assert_eq!(
            inclusions.unincluded.into_iter().collect::<Vec<_>>(),
            [(
                (window.clone(), "Manager".to_owned()),
                "w|window|Manager".to_owned()
            )]
        );
        let program_module = rawr_runtime::naming::name(&window);
        let unincluded = super::Unincluded {
            seeds: [(
                (program_module.clone(), "Manager".to_owned()),
                (window.clone(), "w|window|Manager".to_owned()),
            )]
            .into(),
        };
        assert_eq!(
            unincluded.of(&format!("crate::{program_module}::Manager")),
            Some((window, "w|window|Manager".to_owned()))
        );
        assert_eq!(
            unincluded.of(&format!("crate::{program_module}::Window")),
            None
        );
    }
}
