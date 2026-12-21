//! A package's program, assembled from what its resolution gathered of
//! its units by the last passes over its items: their definitions, their
//! methods and their functions.

use std::collections::BTreeMap;

use super::{item, LocatedError, Past, Program, Script};
use rawr_runtime::resolved;
use rawr_runtime::{host, macros, program, type_def, ImmutableString, Span};

/// What a package's resolution gathered of its units, which the last
/// passes finish into its [`Program`] ([`Program::assemble`]).
#[derive(Clone)]
pub struct Parts {
    #[cfg(feature = "rust-import")]
    pub native: Option<std::sync::Arc<super::native::Capture>>,
    pub package: ImmutableString,
    /// The entry's source.
    pub entry: program::source::Id,
    /// Each source's map, in source order.
    pub source_maps: Box<[rawr_runtime::source::Map]>,
    /// Each source's text, in source order, which a program's source
    /// holds once every unit resolved.
    pub evidence: Box<[rawr_runtime::diagnostic::Source]>,
    /// The shells of the items its units resolved.
    pub items: Vec<item::Shell>,
    /// The types its units declared, which the definitions pass defines.
    pub declarations: Vec<type_def::Declaration>,
    pub qualified_functions: BTreeMap<(program::source::Id, Span), rawr_runtime::item::Key>,
    pub qualified_owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    pub qualified_aliases: BTreeMap<(program::source::Id, Span), resolved::Alias>,
    pub qualified_pattern_owners: BTreeMap<(program::source::Id, Span), type_def::Identity>,
    pub qualified_rust: BTreeMap<(program::source::Id, Span), Box<[ImmutableString]>>,
    pub qualified_traits: BTreeMap<(program::source::Id, Span), ImmutableString>,
    pub trait_names: BTreeMap<(program::source::Id, ImmutableString), super::Known>,
    pub entry_crate: Option<ImmutableString>,
    #[cfg(feature = "rust-import")]
    pub mirrors: BTreeMap<Box<[ImmutableString]>, Box<[ImmutableString]>>,
    #[cfg(feature = "rust-import")]
    pub native_root: bool,
    #[cfg(feature = "rust-import")]
    pub own: Box<[ImmutableString]>,
    pub crates: Option<super::extern_prelude::Prelude>,
    pub features: rawr_runtime::features::Enabled,
    pub editions: Box<[rawr_runtime::edition::Edition]>,
    pub workspace: Option<std::sync::Arc<crate::project::cargo::Workspace>>,
    pub aliases: BTreeMap<(program::source::Id, ImmutableString), resolved::Alias>,
    pub scripts: Box<[Script]>,
    /// The instances native code calls templates at (D869).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub natives: Vec<super::record::Native>,
    pub lexical: BTreeMap<program::source::Id, Box<[rawr_runtime::item::Use]>>,
    pub placements: BTreeMap<program::source::Id, rawr_runtime::Position>,
    pub macros: macros::Table,
    /// Each unit's resolution stamp, by its source (`Program::
    /// resolution`).
    pub resolutions: BTreeMap<program::source::Id, super::stamp::Stamp>,
}

/// How the last passes read a package's items: the host's registry, the
/// derives crate macros expanded, whether its resolution went past a
/// unit's failure, and the failures of items the passes go past.
pub struct Passes<'p> {
    pub host: &'p host::Registry,
    pub expanded: &'p super::derive::Expanded,
    /// The resolution went past a unit's failure, which left its types
    /// declared and no shell of them.
    pub went_past: bool,
    /// Takes each item's failure the passes go past, else gives it back to
    /// fail with.
    pub keep: &'p mut dyn FnMut(LocatedError) -> Result<(), LocatedError>,
}

/// Why the last passes made no program.
pub enum Unfinished {
    /// A type's definition failed.
    Definitions(LocatedError),
    /// An item's methods or functions failed.
    Items(LocatedError),
    /// The resolution or the methods pass went past a failure, which the
    /// program fails with.
    WentPast,
    /// The assembled program stores what no program may.
    Invalid(LocatedError),
}

impl Program {
    /// The program `parts` make once the last passes run over its items.
    pub fn assemble(parts: Parts, passes: Passes<'_>) -> Result<Self, Unfinished> {
        let Parts {
            #[cfg(feature = "rust-import")]
            native,
            package,
            entry,
            source_maps,
            evidence,
            mut items,
            declarations,
            qualified_functions,
            qualified_owners,
            qualified_aliases,
            qualified_pattern_owners,
            qualified_rust,
            qualified_traits,
            trait_names,
            entry_crate,
            #[cfg(feature = "rust-import")]
            mirrors,
            #[cfg(feature = "rust-import")]
            native_root,
            #[cfg(feature = "rust-import")]
            own,
            crates,
            features,
            editions,
            workspace,
            aliases,
            scripts,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            natives,
            lexical,
            placements,
            macros,
            resolutions,
        } = parts;
        crate::steps::next("resolve › definitions");
        let definitions = finish_definitions(
            declarations,
            &items,
            passes.host,
            passes.expanded,
            passes.went_past,
            &BTreeMap::new(),
        )
        .map_err(Unfinished::Definitions)?;
        crate::steps::next("resolve › methods");
        let methods = super::resolve_methods(
            &mut items,
            &definitions,
            passes.host,
            &mut Past::new(passes.keep),
        )
        .map_err(Unfinished::Items)?;
        // A unit or an item the passes went past fails the program with
        // its kept failure.
        let Some((methods, builtin_methods, checked_defaults, std_traits)) =
            methods.filter(|_| !passes.went_past)
        else {
            return Err(Unfinished::WentPast);
        };
        crate::steps::next("resolve › functions");
        super::elided_lifetimes(&items).map_err(Unfinished::Items)?;
        super::resolve_functions(&mut items).map_err(Unfinished::Items)?;
        crate::steps::next("resolve › assembling the program");
        let program = Self {
            #[cfg(feature = "rust-import")]
            native,
            package,
            source: program::Source::from_graph(entry, source_maps, evidence),
            items: items.into_boxed_slice(),
            types: definitions.into_boxed_slice(),
            methods: methods.into_boxed_slice(),
            builtin_methods: builtin_methods.into_boxed_slice(),
            checked_defaults: checked_defaults.into_boxed_slice(),
            std_traits,
            qualified_functions,
            qualified_owners,
            qualified_aliases,
            qualified_pattern_owners,
            qualified_rust,
            qualified_traits,
            trait_names,
            entry_crate,
            #[cfg(feature = "rust-import")]
            mirrors,
            #[cfg(feature = "rust-import")]
            native_root,
            #[cfg(feature = "rust-import")]
            own,
            crates,
            features,
            editions,
            workspace,
            aliases,
            scripts,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            natives,
            lexical,
            placements,
            macros,
            resolutions,
            #[cfg(feature = "rust-import")]
            keyed: super::append::Keyed::default(),
            #[cfg(feature = "rust-import")]
            source_macros: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            piece_traits: std::collections::BTreeSet::new(),
            #[cfg(feature = "rust-import")]
            piece_sources: std::collections::BTreeSet::new(),
        };
        super::validate_invocation_storage(&program).map_err(Unfinished::Invalid)?;
        super::infinite::Layouts::of(&program)
            .reject()
            .map_err(Unfinished::Invalid)?;
        Ok(program)
    }
}

/// The definitions of `declarations`, each with the schema and the
/// capabilities its item in `items` gives. When the pass `went_past` a
/// unit, a type of that unit has no item, and has no definition either:
/// the pass fails with the unit's failure.
pub(super) fn finish_definitions(
    declarations: Vec<type_def::Declaration>,
    items: &[item::Shell],
    host: &rawr_runtime::host::Registry,
    expanded: &super::derive::Expanded,
    went_past: bool,
    earlier: &BTreeMap<type_def::Id, rawr_runtime::capability::Set>,
) -> Result<Vec<type_def::Definition>, LocatedError> {
    let mut schemas = BTreeMap::new();
    let capabilities = super::derive::resolve(items, host, expanded, earlier)?;
    for shell in items {
        match &shell.kind {
            item::Kind::Struct(item) => {
                schemas.insert(item.definition, super::model::struct_schema(item));
            }
            item::Kind::Enum(item) => {
                schemas.insert(item.definition, super::model::enum_schema(item));
            }
            item::Kind::Use(_)
            | item::Kind::Impl(_)
            | item::Kind::Trait(_)
            | item::Kind::Function(_) => {}
        }
    }
    Ok(declarations
        .into_iter()
        .filter_map(|declaration| {
            let Some(schema) = schemas.remove(&declaration.id()) else {
                assert!(
                    went_past,
                    "each predeclared package type resolves exactly one schema: {declaration:?}"
                );
                return None;
            };
            let capability_set = capabilities[&declaration.id()];
            Some(declaration.resolve(schema, capability_set))
        })
        .collect())
}
