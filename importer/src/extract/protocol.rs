//! Bounded versioned external-metadata probe protocol.

use serde::Deserialize;

use crate::cargo;
use crate::{Error, Result};

pub(crate) mod attempt;

#[cfg(test)]
std::thread_local! {
    static ACCOUNTED_DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The extraction protocol a probe document names ([`rawr_import_model::extract::PROTOCOL`]).
pub(crate) const SCHEMA: u32 = rawr_import_model::extract::PROTOCOL;

#[cfg(all(test, feature = "rustc-driver"))]
#[test]
fn the_derive_macro_kind_is_the_engines() {
    assert_eq!(
        rawr_import_vocabulary::api::ledger::DERIVE_MACRO,
        super::engine::DERIVE_MACRO
    );
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Document {
    pub(crate) schema: u32,
    pub(crate) fragments: Vec<Fragment>,
}

/// Allocation-free logical populations in one fully owned compiler document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Population {
    pub(crate) fragments: usize,
    pub(crate) definitions: usize,
    pub(crate) implementations: usize,
    pub(crate) scalar_predicate_proofs: usize,
    pub(crate) exports: usize,
    pub(crate) anonymous: usize,
    pub(crate) types: usize,
    pub(crate) predicates: usize,
    pub(crate) generics: usize,
    pub(crate) instantiations: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(from = "Written")]
pub(crate) struct Fragment {
    #[cfg(feature = "rustc-driver")]
    pub(crate) inventory: Option<super::engine::model::Inventory>,
    pub(crate) handshake: Handshake,
    pub(crate) reachable: Vec<Export>,
    pub(crate) definitions: Vec<Definition>,
    pub(crate) implementations: Vec<Implementation>,
    pub(crate) scalar_predicate_proofs: Vec<ScalarPredicateProof>,
    /// The selected crate's name index, published for demanded units.
    pub(crate) index: Vec<rawr_import_vocabulary::api::ledger::Name>,
    /// The nominal definitions whose own crate's trait impls naming them
    /// are all among `implementations` (D1190).
    pub(crate) implemented: Vec<Id>,
    /// Each other path a module is reached at, beside the one it is
    /// spelled at (`spelling`).
    pub(crate) modules: Vec<ModuleAlias>,
}

/// A path at which a module is reached that is not the path it is
/// spelled at: what lies below `path` is what lies below `to`.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleAlias {
    pub(crate) root_alias: String,
    pub(crate) path: Vec<String>,
    pub(crate) to: Vec<String>,
}

/// A fragment as written: its body's ids lead its body's fields, which name
/// them by index (`sidecar`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    #[serde(default)]
    ids: super::sidecar::Opened,
    #[cfg(feature = "rustc-driver")]
    #[serde(default)]
    inventory: Option<super::engine::model::Inventory>,
    handshake: Handshake,
    bindings: Vec<ModuleBinding>,
    roots: Vec<RootModule>,
    definitions: Vec<Definition>,
    implementations: Vec<Implementation>,
    scalar_predicate_proofs: Vec<ScalarPredicateProof>,
    #[serde(default)]
    index: Vec<rawr_import_vocabulary::api::ledger::Name>,
    #[serde(default)]
    implemented: Vec<Id>,
}

/// A public binding of a module, held once in the module it binds in
/// (D1207.2), as the engine writes it (`engine::model::ModuleBinding`).
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleBinding {
    pub(crate) module: String,
    pub(crate) name: String,
    pub(crate) namespace: Namespace,
    pub(crate) binding: Binding,
    pub(crate) target: ExportTarget,
    #[serde(default)]
    pub(crate) opens: Option<String>,
    #[serde(default)]
    pub(crate) defining: Vec<String>,
    pub(crate) reexports: Vec<Reexport>,
    pub(crate) span: Span,
    #[serde(default)]
    pub(crate) variant: Option<String>,
    #[serde(default)]
    pub(crate) passage: bool,
}

/// A root a walk started from (`engine::model::RootModule`).
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct RootModule {
    pub(crate) path: Vec<String>,
    pub(crate) module: String,
}

/// The exports and module aliases `bindings` spell from `roots`, under
/// each of `root_aliases` (`spelling`).
pub(crate) fn spelled(
    root_aliases: &[String],
    roots: &[RootModule],
    bindings: &[ModuleBinding],
) -> (Vec<Export>, Vec<ModuleAlias>) {
    let edges = bindings
        .iter()
        .map(|bound| super::spelling::Edge {
            module: &bound.module,
            name: &bound.name,
            opens: bound.opens.as_deref(),
        })
        .collect::<Vec<_>>();
    let roots = roots
        .iter()
        .map(|root| (root.path.clone(), root.module.as_str()))
        .collect::<Vec<_>>();
    let spelled = super::spelling::spell(&roots, &edges);
    let mut exports = Vec::new();
    for (bound, at) in bindings.iter().zip(spelled.bindings) {
        let Some((path, through)) = at else {
            continue;
        };
        if bound.passage {
            continue;
        }
        let mut reexports = through
            .iter()
            .flat_map(|&index| bindings[index].reexports.iter().cloned())
            .collect::<Vec<_>>();
        reexports.extend(bound.reexports.iter().cloned());
        let aliases = if bound.defining.is_empty() || bound.defining == path {
            Vec::new()
        } else {
            vec![Alias {
                from: bound.defining.clone(),
                to: path.clone(),
                span: bound.span.clone(),
            }]
        };
        for root_alias in root_aliases {
            exports.push(Export {
                binding: bound.binding,
                root_alias: root_alias.clone(),
                path: path.clone(),
                namespace: bound.namespace,
                target: bound.target.clone(),
                aliases: aliases.clone(),
                reexports: reexports.clone(),
                span: bound.span.clone(),
                variant: bound.variant.clone(),
            });
        }
    }
    exports.sort_unstable();
    let mut modules = Vec::new();
    for root_alias in root_aliases {
        for (path, to) in &spelled.aliases {
            modules.push(ModuleAlias {
                root_alias: root_alias.clone(),
                path: path.clone(),
                to: to.clone(),
            });
        }
    }
    modules.sort_unstable();
    (exports, modules)
}

impl From<Written> for Fragment {
    fn from(written: Written) -> Self {
        written.ids.close();
        let Root::Selected { aliases } = &written.handshake.root;
        let (reachable, modules) = spelled(aliases, &written.roots, &written.bindings);
        Self {
            #[cfg(feature = "rustc-driver")]
            inventory: written.inventory,
            handshake: written.handshake,
            reachable,
            definitions: written.definitions,
            implementations: written.implementations,
            scalar_predicate_proofs: written.scalar_predicate_proofs,
            index: written.index,
            implemented: written.implemented,
            modules,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScalarPredicateProof {
    pub(crate) owner: Id,
    pub(crate) parameter: u32,
    pub(crate) trait_id: Id,
    pub(crate) scalar: Scalar,
    pub(crate) outcome: ScalarPredicateOutcome,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scalar {
    Unit,
    Bool,
    Char,
    F64,
    I64,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ScalarPredicateOutcome {
    Absent,
    Positive { implementation: Id },
    Unresolved,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Handshake {
    pub(crate) schema: u32,
    pub(crate) package: Package,
    pub(crate) root: Root,
    pub(crate) target: String,
    pub(crate) target_kind: String,
    pub(crate) target_kinds: Vec<String>,
    pub(crate) crate_types: Vec<String>,
    pub(crate) crate_name: String,
    pub(crate) edition: String,
    pub(crate) profile: String,
    pub(crate) compilation: Compilation,
    pub(crate) host: String,
    pub(crate) selected_target: String,
    pub(crate) features: Vec<String>,
    pub(crate) probe_arguments_digest: String,
    pub(crate) compiler_commit: String,
    pub(crate) invocation_nonce: String,
    pub(crate) unit_correlation: String,
    pub(crate) unit_key: String,
    pub(crate) dependencies: Vec<String>,
    pub(crate) artifact: Artifact,
    pub(crate) sysroot: Vec<Sysroot>,
    pub(crate) loaded_crates: Vec<ExternalCrate>,
    pub(crate) external_crates: Vec<ExternalCrate>,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Artifact {
    pub(crate) path: String,
    pub(crate) length: u64,
    pub(crate) digest: String,
    pub(crate) profile: String,
    pub(crate) fresh: bool,
    pub(crate) crate_hash: String,
    pub(crate) stable_crate_id: String,
    pub(crate) probe_alias: String,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Package {
    pub(crate) cargo_id: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) source: String,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sysroot {
    pub(crate) compiler_commit: String,
    pub(crate) selected_target: String,
    pub(crate) crate_name: String,
    pub(crate) stable_crate_id: String,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExternalCrate {
    pub(crate) crate_name: String,
    pub(crate) stable_crate_id: String,
    pub(crate) artifacts: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Root {
    Selected { aliases: Vec<String> },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Compilation {
    Target,
}

/// A definition's id, written in full or by its index in its fragment's ids.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Id {
    pub(crate) authority: Authority,
    pub(crate) def_path_hash: String,
    pub(crate) namespace: Namespace,
}

/// An id's fields, as it is written in full.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdFields {
    authority: Authority,
    def_path_hash: String,
    namespace: Namespace,
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let IdFields {
            authority,
            def_path_hash,
            namespace,
        } = super::sidecar::id(deserializer)?;
        Ok(Self {
            authority,
            def_path_hash,
            namespace,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Authority {
    Compiler {
        crate_name: String,
        stable_crate_id: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Namespace {
    Type,
    Value,
    Macro,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Export {
    pub(crate) binding: Binding,
    pub(crate) root_alias: String,
    pub(crate) path: Vec<String>,
    pub(crate) namespace: Namespace,
    pub(crate) target: ExportTarget,
    pub(crate) aliases: Vec<Alias>,
    pub(crate) reexports: Vec<Reexport>,
    pub(crate) span: Span,
    /// A re-exported enum variant's name, whose enum `target` is.
    #[serde(default)]
    pub(crate) variant: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Binding {
    Nameable,
    AnonymousImport,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ExportTarget {
    Definition { id: Id },
    Unsupported { compiler_kind: String },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reexport {
    pub(crate) kind: ReexportKind,
    pub(crate) evidence: ReexportEvidence,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ReexportEvidence {
    Identified { item: ReexportId, span: Span },
    IdentitylessMacro,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReexportKind {
    Single,
    Glob,
    ExternCrate,
    MacroUse,
    MacroExport,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReexportId {
    pub(crate) crate_name: String,
    pub(crate) stable_crate_id: String,
    pub(crate) def_path_hash: String,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Alias {
    pub(crate) from: Vec<String>,
    pub(crate) to: Vec<String>,
    pub(crate) span: Span,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    pub(crate) id: Id,
    pub(crate) display_path: Vec<String>,
    pub(crate) owner: Owner,
    pub(crate) visibility: Visibility,
    pub(crate) shape: Shape,
    pub(crate) span: Span,
    pub(crate) origin: Origin,
    /// The names of a struct, enum or union's public inherent items.
    #[serde(default)]
    pub(crate) inherent: Vec<String>,
    /// The types a crate trait's own crate implements it for.
    #[serde(default)]
    pub(crate) implementors: Option<Implementors>,
}

/// The nominal types a crate trait's own crate implements it for, and
/// whether one of its impls is for a parameter or a projection (D1190).
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Implementors {
    pub(crate) types: Vec<Id>,
    pub(crate) blanket: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Owner {
    Free,
    Definition { id: Id },
    Implementation { id: Id },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Visibility {
    Public,
    Restricted { scope: Id },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[allow(
    clippy::large_enum_variant,
    reason = "the versioned wire shape keeps each compiler record inline for exact decoding"
)]
pub(crate) enum Shape {
    UnnameablePrivate,
    Module,
    Struct {
        field_form: FieldForm,
        fields: Vec<Field>,
        fields_complete: bool,
        non_exhaustive: bool,
        generics: Generics,
        layout: Default<Layout>,
        /// Whether its tail is unsized at any arguments (schema 112).
        #[serde(default)]
        unsized_tail: bool,
    },
    Union {
        field_form: FieldForm,
        fields: Vec<Field>,
        fields_complete: bool,
        non_exhaustive: bool,
        generics: Generics,
    },
    Enum {
        variants: Vec<Variant>,
        non_exhaustive: bool,
        generics: Generics,
    },
    Const {
        ty: Type,
        value: Default<Const>,
    },
    Static {
        ty: Type,
        mutable: bool,
        thread_local: bool,
    },
    TypeAlias {
        ty: Type,
        generics: Generics,
    },
    Function {
        signature: Signature,
        generics: Generics,
    },
    Trait {
        unsafe_trait: bool,
        auto_trait: bool,
        supertraits: Vec<Predicate>,
        associated: Vec<Id>,
        provided: Vec<Id>,
        generics: Generics,
        /// A sysroot trait's public path (schema 112).
        #[serde(default)]
        visible_path: Vec<String>,
        /// Each trait rustc elaborates as its supertrait, through the
        /// supertraits' own, by its path as rustc prints it: `core::fmt::Debug`
        /// of iced_core's `trait Window: .. + Debug` (schema 118).
        #[serde(default)]
        elaborated: Vec<String>,
    },
    AssociatedType {
        bounds: Vec<Predicate>,
        default: Default<Type>,
        generics: Generics,
    },
    Sysroot {
        compiler_kind: String,
        /// A sysroot trait's public path (schema 114).
        #[serde(default)]
        visible_path: Vec<String>,
    },
    MacroRules {
        source: String,
        krate: String,
    },
    Unknown {
        compiler_kind: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Default<T> {
    Absent,
    Present { value: T },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) index: u32,
    pub(crate) visibility: Visibility,
    pub(crate) ty: Type,
    pub(crate) span: Span,
}

/// rustc's layout of a struct, as far as a cycle of body statics of it
/// needs (D865): the offsets of its pointers' address words that may hold
/// a static's address, outside any enum variant or union, and whether
/// another is inside one.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layout {
    pub(crate) size: u64,
    pub(crate) pointers: Vec<u64>,
    pub(crate) varied: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FieldForm {
    Record,
    Tuple,
    Unit,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Variant {
    pub(crate) name: String,
    pub(crate) field_form: FieldForm,
    pub(crate) fields: Vec<Field>,
    pub(crate) fields_complete: bool,
    pub(crate) non_exhaustive: bool,
    pub(crate) discriminant: Default<Const>,
    pub(crate) span: Span,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Signature {
    pub(crate) safety: Safety,
    pub(crate) const_function: bool,
    pub(crate) async_function: bool,
    pub(crate) abi: String,
    pub(crate) variadic: bool,
    pub(crate) binders: Vec<Binder>,
    pub(crate) receiver: Receiver,
    pub(crate) inputs: Vec<Type>,
    pub(crate) output: Type,
    #[serde(default)]
    pub(crate) guard: Option<Guard>,
}

/// A borrowing method's guard output: its `Deref::Target`, and whether it
/// is `DerefMut`.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Guard {
    pub(crate) target: Type,
    pub(crate) mutable: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Safety {
    Safe,
    Unsafe,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Receiver {
    None,
    Value {
        ty: Type,
    },
    Reference {
        lifetime: Lifetime,
        mutability: Mutability,
        ty: Type,
    },
    Explicit {
        ty: Type,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mutability {
    Shared,
    Mutable,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Generics {
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) predicates: Vec<Predicate>,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameter {
    pub(crate) owner: Id,
    pub(crate) index: u32,
    pub(crate) name: String,
    pub(crate) parameter_kind: ParameterKind,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ParameterKind {
    Lifetime {
        bounds: Vec<Bound>,
        covariant: bool,
    },
    Type {
        bounds: Vec<Bound>,
        default: Default<Type>,
        /// Whether a field's boxed callable of the struct or enum gives it.
        #[serde(default)]
        given: bool,
    },
    Const {
        ty: Type,
        default: Default<Const>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Predicate {
    Bound { ty: Type, bound: Bound },
    ProjectionEquality { projection: Type, ty: Type },
    LifetimeOutlives { longer: Lifetime, shorter: Lifetime },
    TypeOutlives { ty: Type, lifetime: Lifetime },
    ConstEvaluatable { value: Const },
    Unknown { compiler_kind: String },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Bound {
    Trait {
        trait_id: Id,
        arguments: Vec<Argument>,
        polarity: Polarity,
        binders: Vec<Binder>,
    },
    MaybeSized,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Polarity {
    Positive,
    Negative,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binder {
    pub(crate) owner: Id,
    pub(crate) depth: u32,
    pub(crate) index: u32,
    pub(crate) name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Lifetime {
    Static,
    Early { owner: Id, index: u32 },
    Late { binder: Binder, index: u32 },
    Erased,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[allow(
    clippy::enum_variant_names,
    reason = "SelfType is a stable versioned wire spelling distinct from other type variants"
)]
pub(crate) enum Type {
    Primitive {
        name: String,
    },
    Definition {
        id: Id,
        arguments: Vec<Argument>,
    },
    Parameter {
        owner: Id,
        index: u32,
    },
    SelfType {
        owner: Id,
    },
    Tuple {
        elements: Vec<Type>,
    },
    Slice {
        element: Box<Type>,
    },
    Array {
        element: Box<Type>,
        length: Const,
    },
    Reference {
        lifetime: Lifetime,
        mutability: Mutability,
        ty: Box<Type>,
    },
    RawPointer {
        mutability: Mutability,
        ty: Box<Type>,
    },
    FunctionPointer {
        signature: Box<Signature>,
    },
    TraitObject {
        bounds: Vec<ObjectBound>,
        lifetime: Lifetime,
    },
    ImplTrait {
        id: Id,
        bounds: Vec<Predicate>,
        captures: Vec<Argument>,
    },
    Projection {
        trait_id: Id,
        associated: Id,
        arguments: Vec<Argument>,
    },
    Never,
    Unknown {
        compiler_kind: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ObjectBound {
    Trait {
        bound: Bound,
    },
    ProjectionEquality {
        associated: Id,
        arguments: Vec<Argument>,
        ty: Type,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Argument {
    Lifetime { lifetime: Lifetime },
    Type { ty: Type },
    Const { value: Const },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Const {
    Literal {
        ty: String,
        value: String,
    },
    Parameter {
        owner: Id,
        index: u32,
    },
    Unevaluated {
        definition: Id,
        arguments: Vec<Argument>,
    },
    Unknown {
        compiler_kind: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Implementation {
    pub(crate) key: String,
    pub(crate) id: Id,
    pub(crate) relevance: Vec<Id>,
    pub(crate) trait_ref: Trait,
    pub(crate) self_type: Type,
    pub(crate) safety: Safety,
    pub(crate) polarity: Polarity,
    pub(crate) const_impl: bool,
    pub(crate) default_impl: bool,
    pub(crate) generics: Generics,
    pub(crate) associated: Vec<Id>,
    pub(crate) span: Span,
    pub(crate) origin: Origin,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Trait {
    Inherent,
    Trait { id: Id, arguments: Vec<Argument> },
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(crate) struct Span {
    pub(crate) file: String,
    pub(crate) byte_start: u32,
    pub(crate) byte_end: u32,
    pub(crate) line_start: u32,
    pub(crate) column_start: u32,
    pub(crate) line_end: u32,
    pub(crate) column_end: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Origin {
    Source,
    Expansion {
        call_site: Span,
        definition_site: Span,
    },
    Synthesized {
        mechanism: String,
    },
}

impl Document {
    pub(crate) fn population(&self) -> Population {
        let mut population = Population {
            fragments: self.fragments.len(),
            ..Population::default()
        };
        for fragment in &self.fragments {
            population.definitions = population
                .definitions
                .saturating_add(fragment.definitions.len());
            population.implementations = population
                .implementations
                .saturating_add(fragment.implementations.len());
            population.exports = population.exports.saturating_add(fragment.reachable.len());
            population.anonymous = population.anonymous.saturating_add(
                fragment
                    .reachable
                    .iter()
                    .filter(|export| matches!(export.binding, Binding::AnonymousImport))
                    .count(),
            );
            for definition in &fragment.definitions {
                population.shape(&definition.shape);
            }
            for implementation in &fragment.implementations {
                population.type_node(&implementation.self_type);
                population.generics(&implementation.generics);
                if let Trait::Trait { arguments, .. } = &implementation.trait_ref {
                    population.arguments(arguments);
                }
            }
        }
        population
    }
}

impl Population {
    fn shape(&mut self, shape: &Shape) {
        match shape {
            Shape::UnnameablePrivate
            | Shape::Module
            | Shape::Sysroot { .. }
            | Shape::MacroRules { .. }
            | Shape::Unknown { .. } => {}
            Shape::Struct {
                fields, generics, ..
            }
            | Shape::Union {
                fields, generics, ..
            } => {
                self.generics(generics);
                for field in fields {
                    self.type_node(&field.ty);
                }
            }
            Shape::Enum {
                variants, generics, ..
            } => {
                self.generics(generics);
                for variant in variants {
                    for field in &variant.fields {
                        self.type_node(&field.ty);
                    }
                    if let Default::Present { value } = &variant.discriminant {
                        self.constant(value);
                    }
                }
            }
            Shape::Const { ty, value } => {
                self.type_node(ty);
                if let Default::Present { value } = value {
                    self.constant(value);
                }
            }
            Shape::Static { ty, .. } => self.type_node(ty),
            Shape::TypeAlias { ty, generics } => {
                self.type_node(ty);
                self.generics(generics);
            }
            Shape::Function {
                signature,
                generics,
            } => {
                self.signature(signature);
                self.generics(generics);
            }
            Shape::Trait {
                supertraits,
                generics,
                ..
            } => {
                self.predicates(supertraits);
                self.generics(generics);
            }
            Shape::AssociatedType {
                bounds,
                default,
                generics,
            } => {
                self.predicates(bounds);
                if let Default::Present { value } = default {
                    self.type_node(value);
                }
                self.generics(generics);
            }
        }
    }

    fn signature(&mut self, signature: &Signature) {
        match &signature.receiver {
            Receiver::None => {}
            Receiver::Value { ty } | Receiver::Reference { ty, .. } | Receiver::Explicit { ty } => {
                self.type_node(ty)
            }
        }
        for input in &signature.inputs {
            self.type_node(input);
        }
        self.type_node(&signature.output);
    }

    fn generics(&mut self, generics: &Generics) {
        self.generics = self.generics.saturating_add(1);
        for parameter in &generics.parameters {
            match &parameter.parameter_kind {
                ParameterKind::Lifetime { bounds, .. } => {
                    for bound in bounds {
                        self.bound(bound);
                    }
                }
                ParameterKind::Type {
                    bounds, default, ..
                } => {
                    for bound in bounds {
                        self.bound(bound);
                    }
                    if let Default::Present { value } = default {
                        self.type_node(value);
                    }
                }
                ParameterKind::Const { ty, default } => {
                    self.type_node(ty);
                    if let Default::Present { value } = default {
                        self.constant(value);
                    }
                }
            }
        }
        self.predicates(&generics.predicates);
    }

    fn predicates(&mut self, predicates: &[Predicate]) {
        for predicate in predicates {
            self.predicate(predicate);
        }
    }

    fn predicate(&mut self, predicate: &Predicate) {
        self.predicates = self.predicates.saturating_add(1);
        match predicate {
            Predicate::Bound { ty, bound } => {
                self.type_node(ty);
                self.bound(bound);
            }
            Predicate::ProjectionEquality { projection, ty } => {
                self.type_node(projection);
                self.type_node(ty);
            }
            Predicate::LifetimeOutlives { .. } | Predicate::Unknown { .. } => {}
            Predicate::TypeOutlives { ty, .. } => self.type_node(ty),
            Predicate::ConstEvaluatable { value } => self.constant(value),
        }
    }

    fn bound(&mut self, bound: &Bound) {
        if let Bound::Trait { arguments, .. } = bound {
            if !arguments.is_empty() {
                self.instantiations = self.instantiations.saturating_add(1);
            }
            self.arguments(arguments);
        }
    }

    fn arguments(&mut self, arguments: &[Argument]) {
        for argument in arguments {
            match argument {
                Argument::Lifetime { .. } => {}
                Argument::Type { ty } => self.type_node(ty),
                Argument::Const { value } => self.constant(value),
            }
        }
    }

    fn type_node(&mut self, ty: &Type) {
        self.types = self.types.saturating_add(1);
        match ty {
            Type::Primitive { .. }
            | Type::Parameter { .. }
            | Type::SelfType { .. }
            | Type::Never
            | Type::Unknown { .. } => {}
            Type::Definition { arguments, .. } => {
                if !arguments.is_empty() {
                    self.instantiations = self.instantiations.saturating_add(1);
                }
                self.arguments(arguments);
            }
            Type::Tuple { elements } => {
                for element in elements {
                    self.type_node(element);
                }
            }
            Type::Slice { element }
            | Type::RawPointer { ty: element, .. }
            | Type::Reference { ty: element, .. } => self.type_node(element),
            Type::Array { element, length } => {
                self.type_node(element);
                self.constant(length);
            }
            Type::FunctionPointer { signature } => self.signature(signature),
            Type::TraitObject { bounds, .. } => {
                for bound in bounds {
                    match bound {
                        ObjectBound::Trait { bound } => self.bound(bound),
                        ObjectBound::ProjectionEquality { arguments, ty, .. } => {
                            if !arguments.is_empty() {
                                self.instantiations = self.instantiations.saturating_add(1);
                            }
                            self.arguments(arguments);
                            self.type_node(ty);
                        }
                    }
                }
            }
            Type::ImplTrait {
                bounds, captures, ..
            } => {
                if !captures.is_empty() {
                    self.instantiations = self.instantiations.saturating_add(1);
                }
                self.predicates(bounds);
                self.arguments(captures);
            }
            Type::Projection { arguments, .. } => {
                if !arguments.is_empty() {
                    self.instantiations = self.instantiations.saturating_add(1);
                }
                self.arguments(arguments);
            }
        }
    }

    fn constant(&mut self, value: &Const) {
        if let Const::Unevaluated { arguments, .. } = value {
            if !arguments.is_empty() {
                self.instantiations = self.instantiations.saturating_add(1);
            }
            self.arguments(arguments);
        }
    }
}

#[cfg(test)]
pub(crate) fn decode(bytes: &[u8], limits: &cargo::Limits) -> Result<Document> {
    decode_accounted(bytes, limits, &mut super::Allocation::new(limits))
}

pub(crate) fn decode_accounted(
    bytes: &[u8],
    limits: &cargo::Limits,
    allocation: &mut super::Allocation,
) -> Result<Document> {
    let scanned = scan(bytes, limits, false);
    let usage = scanned?;
    allocation.items(usage.items)?;
    allocation.bytes(usage.bytes)?;
    allocation.captured_document(usage.items);
    let document: Document =
        super::sidecar::read_fragments(bytes).map_err(|error| Error::Extraction {
            code: "sidecar-schema",
            reason: error.to_string().into_boxed_str(),
        })?;
    if document.schema != SCHEMA {
        return Err(Error::Extraction {
            code: "unknown-sidecar-schema",
            reason: format!("expected {SCHEMA}, found {}", document.schema).into_boxed_str(),
        });
    }
    #[cfg(test)]
    ACCOUNTED_DECODES.with(|count| count.set(count.get().saturating_add(1)));
    Ok(document)
}

/// Decode only the handshakes of sidecar bytes already authenticated against
/// the sealed bundle that fully decoded them; `Capture::into_parts` decodes the
/// complete document if a consumer needs it.
pub(crate) fn decode_handshakes(bytes: &[u8]) -> Result<Document> {
    use serde::de::IgnoredAny;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Shell {
        schema: u32,
        fragments: Vec<Part>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code, reason = "the payload fields are skipped, not read")]
    struct Part {
        handshake: Handshake,
        #[serde(default)]
        ids: IgnoredAny,
        bindings: IgnoredAny,
        roots: IgnoredAny,
        definitions: IgnoredAny,
        implementations: IgnoredAny,
        scalar_predicate_proofs: IgnoredAny,
        #[serde(default)]
        index: IgnoredAny,
        #[serde(default)]
        implemented: IgnoredAny,
    }
    let shell: Shell = super::sidecar::read(bytes).map_err(|error| Error::Extraction {
        code: "sidecar-schema",
        reason: error.to_string().into_boxed_str(),
    })?;
    if shell.schema != SCHEMA {
        return Err(Error::Extraction {
            code: "unknown-sidecar-schema",
            reason: format!("expected {SCHEMA}, found {}", shell.schema).into_boxed_str(),
        });
    }
    let fragments = shell
        .fragments
        .into_iter()
        .map(|part| Fragment {
            #[cfg(feature = "rustc-driver")]
            inventory: None,
            handshake: part.handshake,
            reachable: Vec::new(),
            definitions: Vec::new(),
            implementations: Vec::new(),
            scalar_predicate_proofs: Vec::new(),
            index: Vec::new(),
            implemented: Vec::new(),
            modules: Vec::new(),
        })
        .collect();
    Ok(Document {
        schema: shell.schema,
        fragments,
    })
}

#[cfg(test)]
pub(crate) fn reset_accounted_decodes() {
    ACCOUNTED_DECODES.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn accounted_decodes() -> usize {
    ACCOUNTED_DECODES.with(std::cell::Cell::get)
}

#[derive(Clone, Copy)]
enum Frame {
    Object { width: usize },
    Array { elements: usize, width: usize },
}

pub(crate) struct Preflight {
    pub(crate) items: usize,
    pub(crate) bytes: usize,
}

/// Reuse the fixed-stack scanner for the closed selected-API allocation sites.
#[cfg(test)]
pub(crate) fn selected_preflight(bytes: &[u8], limits: &cargo::Limits) -> Result<Preflight> {
    preflight(bytes, limits, true)
}

/// The selected-API scan for a canonical transaction.
#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "stored API replay is driver-only")
)]
pub(crate) fn selected_preflight_accounted(
    bytes: &[u8],
    limits: &cargo::Limits,
) -> Result<Preflight> {
    let scanned = scan(bytes, limits, true)?;
    Ok(Preflight {
        items: scanned.items,
        bytes: scanned.bytes,
    })
}

#[cfg(test)]
fn preflight(bytes: &[u8], limits: &cargo::Limits, selected: bool) -> Result<Preflight> {
    let scanned = scan(bytes, limits, selected)?;
    Ok(Preflight {
        items: scanned.items,
        bytes: scanned.bytes,
    })
}

struct Scanned {
    items: usize,
    bytes: usize,
}

/// The fixed-stack scan.
fn scan(bytes: &[u8], limits: &cargo::Limits, selected: bool) -> Result<Scanned> {
    let mut stack = [Frame::Object { width: 0 }; 256];
    let mut shape = rawr_import_model::api::decode::Shape::default();
    let mut depth = 0_usize;
    let mut containers = 0_usize;
    let mut items = 0_usize;
    let mut strings = 0_usize;
    let mut string_bytes = 0_usize;
    let mut index = 0_usize;
    let mut value_pending = true;
    while index < bytes.len() {
        match bytes[index] {
            b'{' => {
                count_element(&mut stack[..depth], &mut items);
                containers = containers.saturating_add(1);
                limited("sidecar depth", limits.depth, depth.saturating_add(1))?;
                if depth == stack.len() {
                    return Err(schema("sidecar fixed-depth preflight exceeded"));
                }
                stack[depth] = Frame::Object {
                    width: rawr_import_model::api::decode::Shape::widest(),
                };
                depth += 1;
                if selected {
                    shape.depth(depth);
                }
                value_pending = false;
                index += 1;
            }
            b'[' => {
                count_element(&mut stack[..depth], &mut items);
                containers = containers.saturating_add(1);
                let width = match stack[..depth].last() {
                    Some(Frame::Object { width }) => *width,
                    Some(Frame::Array { .. }) | None => {
                        rawr_import_model::api::decode::Shape::widest()
                    }
                };
                limited("sidecar depth", limits.depth, depth.saturating_add(1))?;
                if depth == stack.len() {
                    return Err(schema("sidecar fixed-depth preflight exceeded"));
                }
                stack[depth] = Frame::Array { elements: 0, width };
                depth += 1;
                if selected {
                    shape.depth(depth);
                }
                value_pending = true;
                index += 1;
            }
            b'}' | b']' => {
                if depth == 0 {
                    return Err(schema("unbalanced closing delimiter"));
                }
                depth -= 1;
                if selected
                    && let Frame::Array {
                        width, elements, ..
                    } = stack[depth]
                {
                    shape.array(width, elements);
                }
                value_pending = false;
                index += 1;
            }
            b'"' => {
                let end = string_end(bytes, index)?;
                strings = strings.saturating_add(1);
                if selected {
                    shape.string(&bytes[index + 1..end - 1]);
                }
                string_bytes = string_bytes.saturating_add(end.saturating_sub(index + 2));
                if let Some(Frame::Object { width }) = stack[..depth].last_mut() {
                    let mut cursor = end;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if cursor < bytes.len() && bytes[cursor] == b':' {
                        let key = &bytes[index + 1..end - 1];
                        if key.contains(&b'\\') {
                            return Err(schema("escaped JSON object keys are not canonical"));
                        }
                        if selected {
                            *width = rawr_import_model::api::decode::Shape::array_width(key, depth);
                            shape.key(key);
                        }
                    } else if value_pending {
                        count_element(&mut stack[..depth], &mut items);
                    }
                } else if value_pending {
                    count_element(&mut stack[..depth], &mut items);
                }
                value_pending = false;
                index = end;
            }
            b',' => {
                value_pending = matches!(stack[..depth].last(), Some(Frame::Array { .. }));
                index += 1;
            }
            b':' => {
                value_pending = true;
                index += 1;
            }
            byte if byte.is_ascii_whitespace() => index += 1,
            _byte => {
                if selected && value_pending {
                    // Stored model numerics are unsigned integers. Reject
                    // noncanonical numeric forms before serde's optional float
                    // scratch path; booleans and null retain their exact forms.
                    let end = bytes[index..]
                        .iter()
                        .position(|byte| {
                            byte.is_ascii_whitespace() || matches!(*byte, b',' | b'}' | b']')
                        })
                        .map_or(bytes.len(), |length| index + length);
                    let value = &bytes[index..end];
                    let unsigned = !value.is_empty()
                        && value.len() <= 20
                        && value.iter().all(u8::is_ascii_digit)
                        && (value.len() == 1 || value[0] != b'0');
                    if !unsigned && !matches!(value, b"true" | b"false" | b"null") {
                        return Err(schema("noncanonical stored API scalar"));
                    }
                }
                if value_pending {
                    count_element(&mut stack[..depth], &mut items);
                    value_pending = false;
                }
                index += 1;
            }
        }
    }
    if depth != 0 {
        return Err(schema("unclosed JSON container"));
    }
    let bytes = if selected {
        shape.bytes(string_bytes)
    } else {
        string_bytes
    };
    Ok(Scanned {
        items: items.saturating_add(containers).saturating_add(strings),
        bytes,
    })
}

fn count_element(stack: &mut [Frame], items: &mut usize) {
    if let Some(Frame::Array { elements, .. }) = stack.last_mut() {
        *elements = elements.saturating_add(1);
        *items = items.saturating_add(1);
    }
}

/// Locate the end of one JSON string already held in memory.
fn string_end(bytes: &[u8], start: usize) -> Result<usize> {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Ok(index + 1),
            b'\\' => {
                index = index.saturating_add(2);
                if index > bytes.len() {
                    return Err(schema("truncated JSON escape"));
                }
            }
            byte if byte < 0x20 => return Err(schema("control byte in JSON string")),
            _byte => index += 1,
        }
    }
    Err(schema("unterminated JSON string"))
}

/// The fixed-stack depth bound guards the scan stack and keeps its terminal
/// `Error::Limit`.
fn limited(resource: &'static str, limit: usize, actual: usize) -> Result<()> {
    if actual <= limit {
        Ok(())
    } else {
        Err(Error::Limit {
            resource,
            limit,
            actual,
        })
    }
}

fn schema(reason: &str) -> Error {
    Error::Extraction {
        code: "sidecar-schema",
        reason: reason.into(),
    }
}

#[cfg(test)]
mod physical_ceilings {
    use super::decode_accounted;
    use crate::cargo::Limits;
    use crate::extract::Allocation;
    use crate::Error;

    /// A document that fails to scan (truncation, depth) charges nothing.
    #[test]
    fn scan_failure_charges_nothing() {
        let mut limits = Limits::standard();
        for bytes in [
            &br#"[[],["ab","\"#[..],
            &br#"["abc","\"#[..],
            &br#"[[],[]"#[..],
        ] {
            let mut allocation = Allocation::new(&limits);
            let error = decode_accounted(bytes, &limits, &mut allocation)
                .expect_err("malformed input fails");
            assert!(
                matches!(
                    error,
                    Error::Extraction {
                        code: "sidecar-schema",
                        ..
                    }
                ),
                "{error:?}"
            );
            assert_eq!(allocation.usage(), (0, 0));
        }

        limits.depth = 2;
        let mut allocation = Allocation::new(&limits);
        let error = decode_accounted(b"[[[]]]", &limits, &mut allocation)
            .expect_err("the depth bound refuses");
        assert!(
            matches!(
                error,
                Error::Limit {
                    resource: "sidecar depth",
                    ..
                }
            ),
            "{error:?}"
        );
    }
}
