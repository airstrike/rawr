//! # rawr-lower
//!
//! Lower validated nominal operations onto the retained evaluator: the
//! nominal lowering of a program rawr-resolve resolved. Packages, imports
//! and the compile pipeline live in the crate above it.

// The proof that a native function's closure is `Send` goes through the
// models' tables more than 128 levels deep, and since nightly-2026-11-26 a
// proof past the limit warns (rust-lang/rust#159228).
#![recursion_limit = "256"]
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

mod annotated;
mod any_object;
mod assignee;
mod attributes;
mod binding;
mod block_static;
mod body;
mod borrows;
mod branch;
mod builtin_method;
mod by_text;
mod call;
#[cfg(feature = "rust-import")]
mod callable_object;
mod cargo_env;
mod cell;
mod chosen;
mod closure;
mod coerce;
mod collect;
mod constant;
mod construct;
mod conversion;
mod counted;
mod coverage;
mod cow;
mod cursor;

#[cfg(feature = "rust-import")]
mod demand;
#[cfg(feature = "rust-import")]
mod disk;
mod dispatch;
mod drops;
mod emit;
mod entry;
mod error_object;
#[cfg(feature = "rust-import")]
mod exact;
mod expand;
#[cfg(feature = "rust-import")]
mod exported_static;
mod expr;
mod fmt_write;
mod format;
mod from_str;
#[cfg(feature = "rust-import")]
mod gather;
mod generics;
mod host_call;
mod host_signature;
#[cfg(feature = "rust-import")]
mod impl_member;
mod imported;
mod inference;
mod instance;
mod instances;
#[cfg(feature = "rust-import")]
mod interface;
mod iterator;
#[cfg(feature = "rust-import")]
mod kept;
mod keyed;
mod known_panic;
mod lending;
mod literal;
mod local_type;
mod location;
mod loops;
mod lvalue;
#[cfg(feature = "rust-import")]
mod member_lookup;
#[cfg(feature = "rust-import")]
mod memo;
mod method_path;
mod models;
mod moves;
mod mutability;
mod names;
mod naming;
#[cfg(feature = "rust-import")]
mod object_stand_in;
mod obligation;
mod op;
#[cfg(feature = "rust-import")]
mod opaque_bound;
mod operator;
mod origin;
mod overflow;
#[cfg(feature = "rust-import")]
mod parts;
mod path;
mod pattern;
mod places;
mod poll;
mod postfix;
mod proof;
#[cfg(feature = "rust-import")]
mod provided;
mod range;
#[cfg(feature = "rust-import")]
mod rebase;
mod relocate;
mod scope;
mod sequence;
mod similar;
#[cfg(feature = "rust-import")]
mod splice;
use places::PlacePattern;
mod reborrow;
mod reverse;
mod stand_in;
mod statement;
mod std_impl;
mod std_item;
mod std_method;
mod std_scope;
mod stored;
mod surface;
mod thread;
mod thread_local;
mod time;
mod tokens;
mod trait_call;
mod trait_object;
mod traits;
mod trimmed;
mod ty;
mod type_id;
mod type_path;
mod unify;
mod unmovable;
mod walk;
#[cfg(feature = "rust-import")]
mod wave;
mod wide;

#[cfg(all(test, feature = "rust-import"))]
mod collected_tests;
mod compare;
#[cfg(all(test, feature = "rust-import"))]
mod divergence_tests;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixtures;
#[cfg(test)]
mod placeholder_tests;
#[cfg(test)]
mod tests;

use builtin_method::default_value;
#[cfg(feature = "rust-import")]
use builtin_method::is_string_method;
use builtin_method::{
    char_method, int_method, primitive_size, slice_value, str_change, str_method, str_pieces,
    vec_method, vec_method_code, CHAR_METHODS, DEQUE_METHODS, INT_METHODS, SLICE_CHUNKS,
    STR_CHANGES, STR_PIECES,
};
use closure::SELF_CAPTURE;
#[cfg(feature = "rust-import")]
pub use collect::asks_beyond_class;
use compare::Shape;
use compare::{allowed_type, comparison_method, COMPARISON};
use conversion::{HostInto, PendingConversion, TextInto};
use coverage::{
    bool_literals, field_order, reject_empty_range, scalar_text, tuple_members, Scalar,
};
use cursor::Cursor;
#[cfg(feature = "rust-import")]
pub use disk::Disk;
pub use dispatch::this_parameter;
use dispatch::{builtin_conversions_from, builtin_operator, BUILTIN_CONVERSIONS};
use dispatch::{copied_parameters, inherit_block_names, inherit_names, method_copied};
use dispatch::{function_copied, function_kept, method_kept};
use dispatch::{lent_parameters, method_lent};
/// The generated function that runs a value's `Drop` and its parts'.
#[cfg(feature = "rust-import")]
#[cfg(feature = "rust-import")]
use entry::body_source;
pub use entry::lower;
#[cfg(feature = "rust-import")]
pub use entry::with_uses;
pub use entry::Output;
use entry::{
    expand_imported_variants, trait_objects, use_blocks, Filled, Hidden, Lowered, Witnessed,
};
#[cfg(feature = "rust-import")]
pub use exact::instances_bound;
use expr::ParsedExpr;
use format::PANIC_MACROS;
use from_str::{parse_text, ParseError};
#[cfg(feature = "rust-import")]
pub use gather::gather;
use generics::{
    assumed_generics, bound_kinds, bounded_value, const_generics, dyn_arguments,
    generic_conversion_call, host_witnesses, instantiate, is_iterator_trait, item_generics,
    mentions_parameter, opaque_outputs, opaque_substitution, supertraits, witness_generics,
    PendingInstance, UNKNOWN_WITNESS,
};
#[cfg(feature = "rust-import")]
use generics::{ImplBounds, ImplProjection, Selection};
use host_call::{host_number_accepts, macro_or_value, value_or_call, HostCheck};
#[cfg(feature = "rust-import")]
use host_call::{names_variant, unsupported_field, ImportedContext, UNSUPPORTED_MESSAGE_FUNCTION};
#[cfg(feature = "rust-import")]
pub use imported::imported;
#[cfg(all(test, feature = "rust-import"))]
use imported::imported_result;
#[cfg(feature = "rust-import")]
use imported::instance_names;
#[cfg(feature = "rust-import")]
pub use imported::CarriedInstance;
#[cfg(feature = "rust-import")]
use imported::UseArguments;
#[cfg(feature = "rust-import")]
pub use imported::{
    Declared, Dropped, Erased, ImportedOutput, NativeImpl, Need, Purpose, Revealed, Sourcing,
};
use imported::{ImplArguments, ImplUse};
#[cfg(any(test, feature = "test-fixtures"))]
pub use inference::{inference_metrics, reset_inference_metrics};
use inference::{Checkpoint, Inference, Patch};
use iterator::{collect_try, COLLECT_OPTION, COLLECT_RESULT};
#[cfg(feature = "rust-import")]
pub use kept::{Lowerings, Revealing};
use keyed::keyed_query;
use known_panic::{Known, KnownIndex};
use location::retain_locations;
pub use location::Location;
use lvalue::{
    assigned_place, described_place, field_place, fields_below_local, in_place, nested_step,
    variable_name,
};
use lvalue::{opens_compound, Lvalue, PlaceStep, Writeback};
#[cfg(feature = "rust-import")]
use models::ScriptTraitImpl;
#[cfg(any(test, feature = "test-fixtures"))]
pub use models::{model_clones, reset_model_clones};
use models::{Models, Nominal, ScriptFunction};
#[cfg(any(test, feature = "test-fixtures", feature = "debugging"))]
pub use naming::DEBUG_DECLARED;
#[cfg(feature = "debugging")]
pub use naming::DEBUG_DISPATCHER;
#[cfg(any(test, feature = "test-fixtures", feature = "debugging"))]
pub use naming::DEBUG_GENERIC;
pub use naming::ENTRY_MODULE;
use naming::{
    call_placeholder, conversion_placeholder, function_name, instance_dispatcher_name,
    instance_placeholder, instance_text, lent_text_placeholder, method_name, pattern_name,
    static_dispatcher_name, static_instance_dispatcher_name, static_instance_placeholder,
    text_into_placeholder, trait_dispatcher_name, try_operands_placeholder, witness_placeholder,
    witness_variable, CLOSURE_SENTINEL, DEFAULT_DISPATCHER, FALLBACK_INSTANCE, HIDDEN_DISPATCHER,
    METHOD_SENTINEL, PRIVATE_PREFIX, SENTINEL,
};
use obligation::Obligation;
#[cfg(any(test, feature = "test-fixtures"))]
pub use op::builtin_type_key;
#[cfg(test)]
use op::matches_runtime_model;
#[cfg(feature = "rust-import")]
use op::ImportedOperation;
pub use op::FLOAT_UNARY_METHODS;
use op::{
    builtin_code, builtin_path_type, copied_input, copied_places, entry_key, impl_self_ty,
    move_into_call, moved_input, ordering_discriminant, owner_arguments, owner_id, owner_key,
    probe_rank, receiver_rank, script_type, witness_code, ExecutableOp, InstantiatedHostSignature,
    IntrinsicOperation, Keys, Op, PreludeOp, ProjectionOperation, WitnessedOp,
    FLOAT_BINARY_METHODS, SHAPED_HASHED, SHAPED_OPTION, SHAPED_RESULT, SHAPED_TOTAL, SHAPED_TUPLES,
};
use operator::{compound_operator, kind_code, unsigned_negation, unsigned_order};
use pattern::{PatternBinding, Prelude};
use rawr_resolve::borrowck::{
    self,
    record::{self, Matched, ScopeEnd},
};
#[cfg(feature = "rust-import")]
use rawr_resolve::imported_use::{ImportedFunctionUse, ImportedMapperUse, ImportedUse};
use rawr_resolve::method;
use rawr_resolve::runtime_entry;
use rawr_resolve::{
    imports::Wanted, intrinsic, item, type_ref, BindingSite, Callee, Candidate, Cloning, Error,
    Imports, MoveCause, MovedPlace, OwningParameter, PatternOrigin, Unresolved,
};
use rawr_runtime::ast::{NominalPattern, NominalPayloadType, NOMINAL_MATCH_SENTINEL};
use rawr_runtime::func::{FnCallArgs, NativeCallContext};
use rawr_runtime::resolved;
use rawr_runtime::std_value::compare::equal_value;
use rawr_runtime::std_value::int;
use rawr_runtime::std_value::invariant;
use rawr_runtime::std_value::slice::slice_window;
use rawr_runtime::tokenizer::rust::{lex_rust, token_text};
use rawr_runtime::tokenizer::{is_valid_identifier, Token};
use rawr_runtime::types::dynamic::Union;
use rawr_runtime::{
    capability, receiver, type_def, Dynamic, Engine, EvalAltResult, ImmutableString, Position,
    RawrResult, Scope, Shared, Span, INT,
};
pub use relocate::relocate;
use relocate::rewrite_statements;
#[cfg(feature = "rust-import")]
use scope::RecordFields;
use scope::{
    binds_by_value, ArrayElements, Binding, BindingKind, BoundIterator, Branch, Frame, FrameArray,
    LocalType, LoopElement, LoopFrame, MoveSite, UninitializedUse,
};
use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;
#[cfg(feature = "rust-import")]
use surface::{
    array_length, fix_array_length, fixed_instance_surface_type, fixed_parameter,
    fixed_surface_type, holds_value, impl_surface_type, imported_surface_type, instance_parameters,
    instance_surface_type, keyless_type_argument, length_parameter, lifetime_text, structural_use,
    unknown_const_argument, ImportedFunctionProof, ScopePaths,
};
#[cfg(feature = "rust-import")]
pub use surface::{imported_range, keyless_item};
use surface::{
    method_without_call, range_inclusive_element, range_type_id, unnamed_signature_type, unpassable,
};
use time::{time_code, time_method};
use tokens::{
    argument_count, assignment_token, point_span, source_full_span, source_span, span,
    split_arguments, split_first_argument, standard_function, stringify_tokens, template_tokens,
    text_end, without_borrow, without_reference, without_references, Continuation,
};
// A hover reads where each token of a line ends.
use rawr_runtime::std_value::wide::kind_value;
use rawr_runtime::std_value::wide::{wide_i128, wide_order, wide_u128, wide_value, Wide};
#[cfg(feature = "debugging")]
pub use tokens::token_length;
#[cfg(feature = "rust-import")]
use ty::uninstantiated_call;
use ty::{
    contains, contains_inference, contains_open_literal, contains_unsettled, exact_symbolic_type,
    is_unsettled, owned_symbolic_type, symbolic_input_type,
};
#[cfg(feature = "rust-import")]
use ty::{first_inference, mentions_script, names_param, reaches_param};
#[cfg(all(test, feature = "rust-import"))]
use ty::{host_ty_proof_allocations, reset_host_ty_proof_allocations};
use ty::{
    host_type_name, literal_fallback, numeric_type, same_head, same_host_definition, same_inferred,
    CellKind, Counter, Float, FnCandidate, HostTyProof, Int, Keyed, Parameter, PartialEqImpl,
    Pointer, Spelling, Time, Ty, Unassignable, Unplaced,
};
use unmovable::Unmovable;
use wide::{wide_method, PendingFloat, PendingFloatKind, PendingWide};

/// A trait a generic use requires of an inferred type: the type, the
/// trait and its arguments, the use, and the bound's place when the
/// program writes it.
type PendingTrait = (
    Ty,
    ImmutableString,
    Box<[Ty]>,
    Span,
    Option<rawr_resolve::Required>,
);

struct Parser<'a> {
    marker: std::marker::PhantomData<&'a ()>,
    /// The source the tokens were read from, where a diagnostic finds
    /// what a literal's value doesn't show.
    text: &'a str,
    input: Cursor,
    models: Models,
    bindings: BTreeMap<ImmutableString, Binding>,
    output: origin::Fragment,
    ops: Vec<Op>,
    patterns: Vec<NominalPattern>,
    op_offset: usize,
    pattern_offset: usize,
    /// What each op's and pattern's name says before its number: its
    /// source's part, so a source's lowering names them alike whatever the
    /// other sources lower (#1646). Empty where one numbering spans the
    /// program.
    numbering: ImmutableString,
    last_type: Ty,
    last_expression: Option<(usize, Span)>,
    inference: Inference,
    callable: Option<rawr_runtime::item::Key>,
    /// The template of the instance the parser lowers (D629), whose
    /// generic body the reveal read for its calls (`Instances::sourced`).
    #[cfg(feature = "rust-import")]
    template: Option<rawr_runtime::item::Key>,
    /// In a trait's default body copied into an impl: the owner and the
    /// trait, whose own functions `self.f()` names, as with a generic `Self`.
    default_trait: Option<(type_def::Id, ImmutableString)>,
    /// In a hand-written `Debug` or `Display` `fmt`: its formatter, a
    /// `String` the body writes into with `write!` and the call returns.
    formatter: Option<ImmutableString>,
    /// The `&mut` parameters the function copies back out to its caller
    /// (`copied_parameters`): each return gives `[value, ..parameters]`.
    copy_out: Vec<ImmutableString>,
    /// The closure depth (`closures.len()`) whose returns `copy_out` wraps.
    copy_out_depth: usize,
    /// In a method: its owner, which `Self` names in `Self::Output`.
    self_ty: Option<Ty>,
    /// In a method of an impl for a crate's type, as `impl From<&Theme> for
    /// Settings`: the type's path as the impl writes it, which `Self::f(..)`
    /// names (#1466).
    self_path: Option<ImmutableString>,
    /// In a trait impl's method: the trait, whose `Self::Output` it names.
    impl_trait: Option<ImmutableString>,
    root_expression_index: u32,
    expression_stack: Vec<Box<[u32]>>,
    expression_child_indexes: Vec<u32>,
    expression_paths: Vec<(Span, Box<[u32]>)>,
    normalize_private_calls: bool,
    symbolic_only: bool,
    /// In a pass that asks the crates for every miss at once (#662): a
    /// method an imported type lacks is kept in `recovered`, and the body
    /// goes on to its next miss (`recover_miss`).
    #[cfg(feature = "rust-import")]
    recover_misses: bool,
    #[cfg(feature = "rust-import")]
    recovered: Vec<Error>,
    /// Where a recovered call of a type Rawr doesn't know starts, with the
    /// type: the members the body calls on it are that type's misses too.
    #[cfg(feature = "rust-import")]
    recovered_types: Vec<(Position, ImmutableString)>,
    /// While revealing an opaque return type (`reveal`): the declared
    /// output with an inference variable for each `impl Trait`, which the
    /// body's tail and `return`s are checked against in its place.
    #[cfg(feature = "rust-import")]
    revealing: Option<Ty>,
    /// The hidden type the body gives each opaque output of its own
    /// (D1109): the fresh type `return_ty` has in its place, with the
    /// output's type arguments as the body's signature names them.
    hidden_outputs: BTreeMap<resolved::Opaque, (Ty, Box<[Ty]>)>,
    loops: Vec<LoopFrame>,
    closures: Vec<closure::Scope>,
    /// Where each moved local (by its declaration) was moved, for E0382.
    moved_at: BTreeMap<Span, Span>,
    /// Each move of a local or a part of one, by where it starts: what
    /// E0382 says of the move.
    move_sites: BTreeMap<Position, MoveSite>,
    /// Each move of a local by a crate method that takes it as its owned
    /// `self`, by where the receiver starts: the method's path.
    receiver_moves: BTreeMap<Position, ImmutableString>,
    /// The integer expressions whose values are known when compiled, by
    /// span, and the known indices into arrays: what rustc's
    /// `arithmetic_overflow` and `unconditional_panic` lints check.
    known_values: BTreeMap<Span, Known>,
    known_indices: Vec<KnownIndex>,
    /// The capture that keeps a closure from being `Send`, as rustc's
    /// E0277 names it, of each closure that has one, by the closure's
    /// span: what `std::thread::spawn` refuses (`thread.rs`).
    unsent_captures: BTreeMap<Span, counted::Unsendable>,
    /// Each closure's captures whose type holds an opaque output (D1109),
    /// which is `Send` as its hidden type is, known once every body is
    /// checked.
    opaque_captures: BTreeMap<Span, Vec<closure::Unsent>>,
    /// Each thread's closure capturing an opaque output, whose `Send` bound
    /// is checked once every body is.
    opaque_sends: Vec<entry::HiddenSend>,
    /// A local a closure that isn't `move` borrows, of each closure that
    /// borrows one, by the closure's span: what a `'static` bound refuses
    /// (rustc's E0373), as `std::thread::spawn`'s does.
    borrowed_captures: BTreeMap<Span, ImmutableString>,
    /// The locals `let x;` declares without a value, by their declaration,
    /// with their first assignment once one is parsed: a use before an
    /// assignment gives one a value is rustc's E0381, and one not declared
    /// `mut` takes its first assignment.
    deferred: BTreeMap<Span, Option<Span>>,
    /// Where each name a pattern matched against a value binds starts:
    /// rustc suggests a `ref mut` binding there for an assignment that
    /// meant to change the matched value.
    matched_bindings: BTreeSet<Position>,
    /// Each use of a `deferred` local before it has a value, reported once
    /// the body's types are settled (`finish_uninitialized`).
    uninitialized: Vec<UninitializedUse>,
    /// Each `let`'s local, in the order the body declares them: where an
    /// inference variable nothing settles is reported (`unsettled`).
    local_types: Vec<LocalType>,
    /// Reads of a crate struct's field that leave the struct whole, by
    /// their span: a by-value use moves that field out, as Rust's partial
    /// move (`move_local`).
    shared_field_reads: BTreeSet<Span>,
    /// Places Rust can't move out of that the lowering gives no place of
    /// their own (`*r`, `*rc`, `[s][0]`, a static), by the expression each
    /// is: what rustc refuses of each.
    unmovable: Unmovable,
    /// Expressions that are values and never places, by their span: a
    /// literal, an operator's result, a tuple or an array, and any of them
    /// in parentheses. An assignment to one is rustc's E0070
    /// (`invalid_assignee`).
    values: BTreeSet<Span>,
    /// Where each `let` a destructuring assignment is rewritten into
    /// starts: its pattern is the assignee, which rustc's E0005 names so.
    destructuring: BTreeSet<Position>,
    /// Elements reached through `IndexMut` (a `Vec`'s, a `VecDeque`'s), by
    /// their span: an assignment to one borrows its container mutably,
    /// where an array's or a slice's element is a place of its own.
    index_mut_elements: BTreeSet<Span>,
    /// The closures that own a capture which is not `Copy`, so they move
    /// as values that are not `Copy` do.
    owning_closures: BTreeSet<rawr_runtime::item::Key>,
    /// The closures that move out a capture: `FnOnce`, so a call moves
    /// the closure. Each has where it is written, and the capture it first
    /// moves out whole and where.
    once_closures: BTreeMap<rawr_runtime::item::Key, (Span, Option<(ImmutableString, Span)>)>,
    /// The `Copy` closures that change what they captured by value, with
    /// those captures: a copy of one has its own (`KEYWORD_COPY_CLOSURE`).
    copied_state: BTreeMap<rawr_runtime::item::Key, Vec<ImmutableString>>,
    /// Calls whose value is a function a call borrows shared (`impl Fn`,
    /// `fn`), by their span, and the locals declared with one, by their
    /// declaration (T179).
    shared_call_fns: BTreeSet<Span>,
    /// The `&mut` borrows of a temporary (`&mut Frame { count: 0 }`), by
    /// their span: a call's `&mut` argument that is no place, which the
    /// callee changes and nothing stores back, as the temporary drops at
    /// the statement's end.
    mutable_temporaries: BTreeSet<Span>,
    /// Calls and field reads whose value is a boxed `FnMut` or `FnOnce`,
    /// which a call borrows `&mut` through the box, by their span, and the
    /// locals declared with one, by their declaration (T188).
    mutable_call_fns: BTreeSet<Span>,
    /// The `dyn Fn`, `dyn FnMut` and `dyn FnOnce` written in a body's types,
    /// by where their trait is, with how a call borrows each (T188).
    written_fn_traits: BTreeMap<Position, call::Borrow>,
    closure_count: usize,
    lifted: Vec<closure::Lifted>,
    /// Parameter types of the host callable each call argument fills.
    closure_hints: Vec<Option<Box<[Ty]>>>,
    /// The local holding a `{:?}` spec (`DebugSpec`) that `debug_source`
    /// passes down to each leaf, as Rust's `Formatter` does.
    debug_spec: Option<String>,
    /// The next `format!` is a `fmt` body's `value.fmt(f)`, which formats
    /// its one value with the body's own spec (`FORMAT_SPEC`), as std's
    /// call passes its `Formatter` on.
    forward_spec: bool,
    closure_hint: Option<Box<[Ty]>>,
    /// In the value of a `let` that writes no type, what lies between its
    /// pattern and the value, as rustc's E0423 for a trait's name there
    /// offers to make it a `:` (`WrongKind::annotation`).
    unannotated_let: Option<Span>,
    /// The `let` being read that writes its type, which rustc's E0308 at
    /// its value labels "expected due to this" (`let_mismatch`).
    annotated_let: Option<binding::AnnotatedLet>,
    /// The lifetimes the `for<'a>` binders around the body type being
    /// read bind, which are elided ones (`for<'a> fn(&'a T)`).
    bound_lifetimes: Vec<ImmutableString>,
    /// The `macro_rules!` expansions made so far (`expand`).
    expansions: usize,
    /// For each expansion being parsed, how many tokens follow it: those
    /// whose tokens are not all read yet nest the next call.
    expansion_ends: Vec<usize>,
    /// The next name is std's macro, written by its path (`std::concat!`),
    /// which no macro or import of the program shadows.
    std_macro_ahead: bool,
    /// The `macro_rules!` macros the blocks being parsed define so far,
    /// the innermost last.
    local_macros: Vec<(ImmutableString, Shared<rawr_runtime::macro_rules::Rules>)>,
    /// The statics the blocks being parsed declare, the innermost last.
    block_statics: Vec<block_static::Declared>,
    /// Where those statics are read: a borrow of one is `'static`.
    static_reads: HashSet<Span>,
    /// The host type a host callable returns, as iced's `Element`, at each
    /// argument: a closure's body is converted into it, as Rust's `Into`.
    closure_outputs: Vec<Option<closure::Output>>,
    closure_output: Option<closure::Output>,
    /// The return type std's `Fn` bound gives the closure each call
    /// argument fills (`U` of `map_or`'s `F: FnOnce(T) -> U`), which its
    /// body is coerced to, as rustc's expected closure signature is.
    closure_returns: Vec<Option<Ty>>,
    closure_return: Option<Ty>,
    /// The closure about to be parsed is an async body's step function
    /// (`parse_async_block`), with its output type when it is known.
    async_step: Option<Option<Ty>>,
    /// The closure about to be parsed is `async |..| body`: its body is an
    /// `async move` block.
    async_closure: bool,
    /// The element type an array literal about to be parsed is expected to
    /// have, so each element coerces to it (`vec![Box::new(a), Box::new(b)]`
    /// as `Vec<Box<dyn Shape>>`), as Rust's expectation does.
    array_hint: Option<Ty>,
    /// The type the expression being parsed is expected to have, with the
    /// expression depth it holds at: what `collect()` builds.
    collect_hint: Option<(Ty, usize)>,
    /// Iterator chains by the source of their iterator expression, fused by
    /// the consumer that runs them.
    pipelines: BTreeMap<String, iterator::Pipeline>,
    /// The step function a program's iterator crosses into a crate as, by
    /// the source of the iterator it stands for there (`step_iterator`):
    /// the callable the runtime binding takes.
    #[cfg(feature = "rust-import")]
    steps: BTreeMap<String, Ty>,
    /// `a..b` of integers or chars by the source of its iterator, with the
    /// value it is as Rust's `Range<T>`: what an imported generic item such
    /// as rand's `random_range` takes in its place.
    range_values: BTreeMap<String, (origin::Fragment, Ty)>,
    /// The bounds of the range parsed last, with its span: what `v[a..b]`
    /// slices by.
    last_range: Option<(ParsedExpr, Option<ParsedExpr>, bool, Span)>,
    /// A field's map an `entry` in this statement changes, as the code
    /// that copies it into a local before the statement and the code that
    /// stores it back after (`self.counts.entry(k)`).
    field_entries: Vec<(origin::Fragment, origin::Fragment)>,
    /// The engine's global modules: the native functions a call may name.
    native_modules: Vec<rawr_runtime::SharedModule>,
    /// How a `Some(&mut place)` value finds its place, by its span: the
    /// statements that find it, and the test that it is `None`
    /// (`optional_place`, `borrowed_call`), for a pattern matching it
    /// (`pattern_place`).
    optional_subjects: BTreeMap<Span, (origin::Fragment, origin::Fragment)>,
    /// The place a value lends `&mut` to the parts of, by the value's
    /// span: `o.as_mut()` of an `Option` or `Result` place, whose pattern's
    /// `&mut` bindings reach the place's parts (`pattern_place`).
    lent_places: BTreeMap<Span, Lvalue>,
    /// The runtime locals holding the paths of a pattern's `&mut` bindings
    /// of parts below the receiver (`pattern_place`): `[-1, part, ..]`,
    /// whose steps past the receiver's slot a function's `&mut` output
    /// gives (`place_path`).
    receiver_parts: BTreeSet<ImmutableString>,
    /// A tuple expression's field spans, by its span: where it has an
    /// expected type, each field is coerced to its own (`coerce_expr`).
    tuple_fields: BTreeMap<Span, Vec<Span>>,
    /// A block whose tail is a closure, by its span: its statements, which
    /// bind what the closure captures where the host takes it (#1450).
    closure_blocks: BTreeMap<Span, origin::Fragment>,
    /// The expression depth of a let chain's link being read: `&&` there
    /// ends the link (`parse_chain`).
    chain_link: Option<usize>,
    /// A closure being read changes `self`.
    self_changed: std::cell::Cell<bool>,
    /// The expression depth at which `&mut place` is read: a direct
    /// argument for a function's `&mut` parameter (`this_parameter`).
    mutable_borrow: Option<usize>,
    /// The tails of the block-like value being read that may choose a
    /// `&mut` (`chosen.rs`).
    chosen: Option<chosen::Chosen>,
    /// Where the binding of the `for` being read is declared, when its
    /// items are stored `&mut`s, each a `&mut` local reaching its place
    /// through the reference (`stored.rs`).
    stored_items: Option<Span>,
    /// The `v.as_mut_slice()` just read, whose value is the place `v`: a
    /// `let` keeps it as a `&mut` of that place, as `let s = &mut v;`.
    viewed_whole: Option<Span>,
    /// Whether the closure about to be read is given stored `&mut`s, an
    /// iterator's items (`stored.rs`): each `&mut` parameter is a `&mut`
    /// local reaching its place through the reference, not a copy.
    stored_inputs: bool,
    /// Where the operand of the `&` being read starts: a crate struct's
    /// field read there, as all of the operand, is lent, not taken
    /// (`read_imported_field`).
    lent_field: Option<Position>,
    /// Where the operand of the `&mut` being read starts: a crate struct's
    /// field read there, as `&mut pixel.0`, is a place the call writes
    /// through (`read_imported_field`).
    lent_mut_field: Option<Position>,
    /// The bindings of the scope frames that lend crate values' fields
    /// mutably for the rest of the scope (`read_imported_field`), as `&mut
    /// tree.children` lends a `Vec<Tree>`: a call takes the lend where it
    /// is, and copies nothing in or back out.
    mutably_lent_fields: std::collections::HashSet<String>,
    /// The `DerefMut` call of a program type's `*w` under `&mut`, which
    /// the `&mut` makes of its `&mut w`, as rustc's `&mut *w` is
    /// `DerefMut::deref_mut(&mut w)`.
    lent_deref: Option<(Ty, std_impl::DerefCall)>,
    /// The chains bound to immutable locals, by name: each use of the
    /// local runs its chain.
    bound_iterators: BTreeMap<ImmutableString, BoundIterator>,
    /// The locals holding a `v.iter_mut()`, by name, each stepped by
    /// `next()` (`places::HeldIterMut`).
    held_iter_mut: BTreeMap<ImmutableString, places::HeldIterMut>,
    /// The `v.iter_mut()` just read as a whole `let`'s value, which the
    /// `let` keeps in `held_iter_mut`.
    pending_iter_mut: Option<places::HeldIterMut>,
    /// The locals holding a map entry's `&mut`, as `let grains =
    /// map.entry(k).or_default();`, by name: their declaration and the
    /// tokens of the entry, which each use reads again.
    entry_aliases: BTreeMap<ImmutableString, (Span, Vec<(Token, Position)>)>,
    /// The borrow of a `RefCell` the expression just read made, which a
    /// `let` keeps (`cell.rs`).
    last_cell_borrow: Option<cell::CellBorrow>,
    /// The locals bound to a `RefCell` borrow, by name: their declaration,
    /// the hidden local holding the borrow, whether it is mutable, the
    /// value's type, and whether it is an imported method's borrow guard.
    cell_guards: BTreeMap<ImmutableString, (Span, String, bool, Ty, bool)>,
    /// The second field of `t.0.1`, read with the first.
    pending_member: Option<(ImmutableString, Span)>,
    /// The elements of mutable loops by name: their declaration, their
    /// place (`v[i]`) and the local holding it (`places.rs`).
    aliases: BTreeMap<ImmutableString, (Span, Lvalue)>,
    /// The declaration of the local each of `aliases` is a place in, by
    /// the alias's declaration: a later local of its name shadows it.
    alias_roots: BTreeMap<Span, Span>,
    /// The declarations of `&mut` borrows the lowering marks mutable so a
    /// write through them is allowed, though they were not declared `mut`
    /// (`places::alias_by_itself`): a closure captures what they refer to
    /// by a unique borrow, as rustc's capture analysis has it.
    undeclared_mut: BTreeSet<Span>,
    /// The `&mut` locals given new borrows, by name: their declaration and
    /// whether they were declared `let mut` (`reborrow.rs`).
    reborrow_selectors: BTreeMap<ImmutableString, (Span, bool)>,
    /// The body's borrow facts, solved once it is read (D572, `borrows.rs`).
    flow: std::cell::RefCell<rawr_resolve::borrowck::record::Recorder>,
    /// Where the function's parameters are declared: a `&mut` one can be
    /// changed through, though not declared `mut`.
    parameter_declarations: BTreeSet<Span>,
    /// The loop about to be read already entered its head and pushed its
    /// frame (`while`'s condition is in it, and may jump to it).
    loop_entered: bool,
    /// The hidden local holding the borrows of the `for` loop about to be
    /// read's iterator (`for x in &v`), used at its head each iteration.
    loop_iterator: Option<rawr_resolve::borrowck::Local>,
    /// That iterator and the loop's element, which takes what it holds at
    /// the positions `borrows::element_positions` gives, and is given a
    /// value each iteration.
    loop_element: Option<LoopElement>,
    /// What each call keeps of its inputs, by where its `)` is, for its
    /// receiver's method call to read once its value is made.
    call_summaries: BTreeMap<Position, rawr_resolve::borrowck::signature::Summary>,
    /// The local whose place a `let` pattern with `ref mut` destructures.
    place_root: Option<ImmutableString>,
    /// What the pattern being resolved does to its subject's parts, for
    /// the borrow facts (`borrows.rs`).
    pattern_trace: std::cell::RefCell<Option<borrows::PatternTrace>>,
    /// The expected type of each argument of the call being parsed.
    argument_hints: Vec<Option<Ty>>,
    /// A generic function's parameter types for the call being parsed,
    /// with its generic parameters fresh: each argument read fixes what it
    /// can of them, so a closure after it has the parameter types its `Fn`
    /// bound gives it, as rustc checks the arguments in order (T377).
    generic_argument_hints: Vec<Ty>,
    /// The next call's arguments go to a std method Rawr runs, as
    /// `Option::map`, where a crate function named as a value is the
    /// closure that calls it (T327).
    script_callables: bool,
    /// The argument being parsed is one of those.
    script_callable: bool,
    /// Arguments already parsed for the next call, as for a builder chain.
    pending_arguments: Option<(Vec<ParsedExpr>, Position)>,
    /// The next host method a pattern reads, which may be a linked enum's
    /// variant's reader (`host_read`), no method a program calls.
    reading_variant: bool,
    /// The scope frames each statement being parsed opens (D558 tier 1):
    /// `let made = call(..);` for each call in it whose value borrows what
    /// it takes, which the statement then runs inside.
    frames: Vec<Vec<Frame>>,
    /// For each of `frames`, where its statement starts and where each
    /// call or assignment parsed in it so far starts: a frame is opened
    /// ahead of its statement, so one written before the call that opens
    /// it would run after it. Each call is kept with its count among the
    /// calls noted (`calls_noted`).
    frame_effects: Vec<(Position, Vec<(Position, usize)>)>,
    /// How many calls and assignments have been noted for
    /// `frame_effects`, which orders them where their places can't, as
    /// in a macro's expansion.
    calls_noted: usize,
    /// The array literals being parsed, innermost last: a call that opens
    /// a frame in one element is preceded by the calls of the elements
    /// before it, which are bound ahead of the frame in their order.
    frame_arrays: Vec<FrameArray>,
    /// The receivers of the method calls whose arguments are being parsed,
    /// innermost last, that ran a call in their statement: a frame an
    /// argument opens binds one ahead of it (`PendingReceiver`).
    pending_receivers: Vec<scope::PendingReceiver>,
    /// For each `(` open, where the call it starts begins, if it is one.
    call_parens: Vec<Option<Position>>,
    /// Where the last token was, if a `(` after it calls something, and
    /// whether it is a turbofish's `>`, which only `()` after it calls.
    callee: Option<(Position, bool)>,
    temporaries: usize,
    /// `.into()` conversions, chosen once their target types are known.
    pending_conversions: Vec<PendingConversion>,
    pending_formats: Vec<format::Pending>,
    /// Each `s.parse()`'s target and error type, the error settled by the
    /// target (`settle_parse`).
    pending_parses: Vec<(Ty, Ty, Span, String)>,
    /// Each settled `parse`'s placeholder and the text written over it
    /// once its call is in the body.
    settled_parses: Vec<(String, String)>,
    /// The `parse` calls read so far, which number their placeholders.
    parse_count: usize,
    /// Each `collect()` whose target inference gives later: the target,
    /// the items' type and the call, checked once the body is
    /// (`collected_into`).
    pending_collects: Vec<(Ty, Ty, Span)>,
    /// The `text.into()` calls, whose target `Err(..)` may box as `dyn
    /// Error` (`error_object.rs`) and the use site gives.
    text_into: Vec<TextInto>,
    /// The downcasts written without their type, whose keys inference
    /// settles (`any_object.rs`).
    pending_downcasts: Vec<any_object::PendingDowncast>,
    /// Where each `Err(error)` starts, with its error's span: a `Result<_,
    /// Box<dyn Error>>` expected of it is a `Box<dyn Error>` expected of
    /// the error.
    err_payloads: BTreeMap<Position, Span>,
    /// Where each `Some(value)` starts, with its value's span: an
    /// `Option<&dyn Trait>` expected of it is a `&dyn Trait` expected of
    /// the value, as rustc's expectation reaches the payload (#1623).
    some_payloads: BTreeMap<Position, Span>,
    /// The generic parameters in scope and their bounds.
    generics: BTreeMap<ImmutableString, capability::Set>,
    /// Each type a `where` clause in scope bounds other than a parameter
    /// (`Vec<T>` of `where Vec<T>: Debug`), with the parameter among
    /// `generics` it lifts, whose bounds the type has here.
    assumed: Box<[(Ty, ImmutableString)]>,
    /// The impl bounds being proved, each a type and its trait: one the
    /// proof meets again holds, as a cycle of impls proves it.
    proving: std::cell::RefCell<Vec<(Ty, ImmutableString)>>,
    /// The const parameters among `generics`, with their value types: `N`
    /// of `const N: usize` reads as its witness, the value the item's use
    /// gives it.
    constants: BTreeMap<ImmutableString, Ty>,
    /// Each type parameter of a dependency's trait method that native code
    /// fills, with the host path of its opaque type (#593).
    opaque: BTreeMap<ImmutableString, ImmutableString>,
    /// `::<A, B>` read after a generic function's name, for its call.
    pending_turbofish: Option<Vec<Ty>>,
    /// `Buf::<4>` written before an associated function's name, by where
    /// the path starts: the impl's `Self` at that call is the written type,
    /// so `Buf::<4>::capacity()` gives the impl's `N` its `4`.
    written_owners: BTreeMap<Position, Ty>,
    /// `::<T>` read after a trait function's name in `Trait::f::<T>(..)`,
    /// for the call of that function once its arguments are read.
    trait_turbofish: Option<Vec<Ty>>,
    /// The closures that stand for a path to a function (`Vec::len`,
    /// `Look::name`), which rustc's notes call functions.
    path_values: HashSet<rawr_runtime::item::Key>,
    /// The output each closure that stands for a path to a method of the
    /// program's is written with, by the closure's key: an `impl Trait`
    /// there is what rustc knows the closure's value by
    /// (`take_opaque_arguments`).
    #[cfg(feature = "rust-import")]
    path_outputs: BTreeMap<rawr_runtime::item::Key, resolved::Type>,
    /// What each call of a program's function or method whose output is
    /// written `impl Trait` gives, with that written output: rustc knows
    /// the value by its bound alone (`take_opaque_arguments`), as iced_test's
    /// `simulator(counter.view())` takes it.
    #[cfg(feature = "rust-import")]
    opaque_values: Vec<host_signature::OpaqueValue>,
    /// The crate trait a value of an `impl Trait` a program's call gives is
    /// known by, by the value's span, and by each local that holds such a
    /// value or a borrow of one, with the local's declaration: rustc sees
    /// only the bound's methods on it (`opaque_bound`).
    #[cfg(feature = "rust-import")]
    opaque_bounds: std::cell::RefCell<opaque_bound::Bounds>,
    /// The crate trait each `Trait::method(receiver, ..)` call names, by
    /// the position of the method it was rewritten to (`path_method_call`):
    /// a text receiver takes the method the trait's impl for `&str` gives.
    spliced_traits: BTreeMap<Position, ImmutableString>,
    /// The turbofish of each `Trait::method::<T>(receiver, ..)` call, by
    /// the position of the method it was rewritten to (`path_method_call`),
    /// which the method's own parameters take.
    spliced_turbofish: BTreeMap<Position, Vec<Ty>>,
    /// Each method call's native receiver type, by its member's position:
    /// what a method std declares and rawr doesn't run yet is looked up
    /// on (`inherent_not_yet`).
    std_probed: BTreeMap<Position, Ty>,
    /// Each method call's receiver type, references and all, by its
    /// member's position: what rustc's E0599 names (`native_no_item`).
    std_receivers: BTreeMap<Position, Ty>,
    /// Each method call's receiver that auto-derefs through a `Box`, the
    /// box's type by its member's position: what rustc's E0599 names
    /// (`boxed_no_item`).
    boxed_receivers: BTreeMap<Position, Ty>,
    /// Each method call whose receiver is a `Box` itself, not a reference
    /// to one, by its member's position: a call a `self: Box<Self>`
    /// method takes the box of.
    boxed_calls: BTreeSet<Position>,
    /// The turbofish of the host function call whose signature is being
    /// instantiated (`rand::random::<f64>()`).
    host_turbofish: Option<Vec<Ty>>,
    /// The type the path of the host associated function call whose
    /// signature is being instantiated writes before its name, with its
    /// arguments (`StoredOnlyCompressor::<()>::compressed_size(n)`).
    host_owner: Option<Ty>,
    /// The trait arguments a qualified call wrote (`<C as Convert<i64>>::f`,
    /// `Convert::<i64>::f`), for the trait call it makes.
    explicit_trait_arguments: Option<Vec<Ty>>,
    /// While resolving a pattern below a `&T` it matched through: bindings
    /// are references (`Some(mutable)`), Rust's default binding mode.
    binding_mode: std::cell::Cell<Option<bool>>,
    /// A name an or-pattern binds, with its type in the first alternative
    /// and in a later one, and where the later one binds it. The root
    /// pattern makes the two one type, as rustc does.
    or_binding_types: std::cell::RefCell<Vec<(Ty, Ty, Span)>>,
    /// The type each pattern of the root pattern being resolved matches
    /// and the type its path gives with generic arguments, `Enum<u8>` of
    /// `Enum::<u8>::Variant`, with where the pattern is: the two are one.
    written_patterns: std::cell::RefCell<Vec<(Ty, Ty, Span)>>,
    /// The most elements any slice pattern names: a slice's lengths up to
    /// it are told apart for coverage (`coverage_constructors`).
    slice_arity: std::cell::Cell<usize>,
    /// Patterns on facade values met below a script pattern: the hidden
    /// name the value is bound to, the pattern and the value's type. The
    /// pattern's site lowers them to tests and bindings. Each keeps the
    /// binding mode it was met in: `Some(mutable)` below a reference.
    host_checks: std::cell::RefCell<Vec<HostCheck>>,
    /// The binding mode of the facade pattern being lowered: its bindings
    /// are references (`Some(mutable)`) when it matches through one, as
    /// rustc's default binding mode makes them.
    host_binding_mode: std::cell::Cell<Option<bool>>,
    /// The place an `if let`'s subject is, when it is a native `&mut` a
    /// crate method gave (`guarded_output`): what the variant pattern on it
    /// binds `ref mut` reaches there (`Kind::Place`), never in a copy.
    host_subject_place: Option<origin::Fragment>,
    /// A host call's one signature, whose closure arguments take their
    /// parameter types from the arguments before them, as Rust infers
    /// `pick_list(selected, options, |x| x.to_string())`'s `x`.
    deferred_hints: Option<(Box<[rawr_runtime::host::item::Definition]>, Option<Ty>)>,
    /// Bounds a generic call requires of its inferred type arguments,
    /// checked once they are known, each with the function whose bound
    /// it is and where the program writes it, when it does.
    pending_bounds: Vec<(Ty, capability::Kind, Span, Option<rawr_resolve::Required>)>,
    /// The user trait bounds of each generic parameter in scope.
    generic_traits: BTreeMap<ImmutableString, Box<[ImmutableString]>>,
    /// `(U, Convert)` to `[i64]` for this body's `U: Convert<i64>`.
    generic_trait_arguments: BTreeMap<(ImmutableString, ImmutableString), Vec<Box<[Ty]>>>,
    /// Trait calls whose generic trait's dispatcher waits for inference:
    /// `(placeholder, trait, method, arguments, span)`.
    /// Each also says whether its dispatcher is a static one (a function
    /// without `self`, by witness).
    pending_instances: Vec<PendingInstance>,
    /// The `{integer}` (`true`) and `{float}` literal kinds of this body,
    /// which become `i64` and `f64` where nothing else binds them.
    literal_kinds: Vec<(usize, bool)>,
    /// Each unsuffixed integer literal's kind, number and place, checked
    /// against the kind inference settles on (`overflow`).
    literal_values: Vec<(usize, INT, Span)>,
    /// In an impl of a generic trait, its parameters' arguments: `T` is
    /// `i64` in `impl Convert<i64> for C`'s methods and default bodies.
    trait_parameters: BTreeMap<ImmutableString, Ty>,
    /// In an instance, each bound its template writes on a parameter, at
    /// the instance's types: `fn(&i64) -> Text: ViewFn<i64, ()>` of `V:
    /// ViewFn<i64, ()>` at `V = fn(&i64) -> Text`. An impl's parameter only
    /// its trait's arguments name takes the bound's (`instance_bound`), as
    /// rustc's param-env gives them to the monomorphised body.
    instance_trait_bounds: Vec<(Ty, ImmutableString, Box<[Ty]>)>,
    /// The traits the template of the instance being read bounds its
    /// parameters by, whose methods its body calls with no `use`
    /// (`std_trait_in_scope`).
    instance_traits: Vec<ImmutableString>,
    /// Each call of a generic function compiled per instantiation (D629):
    /// its key and the type each generic parameter takes.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    instance_calls: Vec<(rawr_runtime::item::Key, Vec<Ty>, Span)>,
    /// In a reveal's reading, the calls of crate items the verdict runs
    /// from source, by where each starts, with the declaration each lowers
    /// to (`Instances::sourced`, D1186.2). A lowering reads its body's in
    /// the instance tables.
    #[cfg(feature = "rust-import")]
    sourced: BTreeMap<rawr_runtime::Position, Vec<rawr_runtime::item::Key>>,
    /// Each call of a crate function no facade holds that a reveal's
    /// reading met with nothing declared for it, by where it starts, with
    /// the function's path (`Import::CrateSource`).
    #[cfg(feature = "rust-import")]
    crate_sources: Vec<(rawr_runtime::Position, ImmutableString)>,
    /// Each native call of a crate function the body lowered, by its
    /// span, with where it starts and the function's path: a value of one
    /// that a crate type this compile runs from source is expected of runs
    /// from source too (`Parser::coerce_expr`, D1143.1).
    #[cfg(feature = "rust-import")]
    host_calls: BTreeMap<Span, (rawr_runtime::Position, ImmutableString)>,
    /// In an instance, each parameter its template bounds by `Into<U>`
    /// into a native type, by its declaration, with its `U`
    /// (`Instances::conversions`).
    instance_conversions: BTreeMap<Span, Ty>,
    /// Each call of a template whose instance waits for the body's types
    /// (D1115).
    pending_template_calls: Vec<instance::Pending>,
    /// The instances this body's calls bind, and the templates it calls by
    /// their erased bodies.
    instance_uses: instance::Uses,
    /// Each coercion to a trait object whose key waits for the body's
    /// types (D1115.3).
    pending_objects: Vec<trait_object::Pending>,
    /// Each crate call's argument that may fill its parameter as the
    /// trait's stand-in, decided once the body's types are known (#2698).
    #[cfg(feature = "rust-import")]
    pending_stand_ins: Vec<object_stand_in::Pending>,
    /// Each value coerced to a native trait's object whose arguments were
    /// still to be inferred (`object_stand_in::PendingObject`).
    #[cfg(feature = "rust-import")]
    pending_object_coercions: Vec<object_stand_in::PendingObject>,
    /// The trait object the output of the closure parsed next crosses as
    /// the stand-in of, with the callable's key (`object_stand_in::PendingOutput`,
    /// D1200.3).
    #[cfg(feature = "rust-import")]
    stand_in_output: Option<(Ty, ImmutableString)>,
    /// Each program callable's output that crosses as its bound's
    /// stand-in (`object_stand_in::PendingOutput`).
    #[cfg(feature = "rust-import")]
    pending_outputs: Vec<object_stand_in::PendingOutput>,
    /// Whether this body is a template's generic read, which its instances
    /// lower again at their types (D1115).
    template_read: bool,
    /// Whether this body is a crate-bounded template's generic read (D629),
    /// which keeps the bound trait each call on a parameter selects for
    /// the template's instances (`selections`).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    selecting: bool,
    /// Whether such a read dropped a statement it couldn't lower
    /// (`tolerant`): its body is read no further than its statements.
    dropped: bool,
    /// A demand read's param-env (decision 3, #2698): a body of an opened
    /// module read at the runner's fixed arguments for its native uses
    /// alone, whose instance no program item holds. `Some` makes the read
    /// bind exact native instances as the program's check does.
    #[cfg(feature = "rust-import")]
    demand: Option<Box<[(resolved::Type, resolved::Type)]>>,
    /// Each script impl of a crate trait a settled use of the trait's
    /// member over `Self` fits, with its parameters the use fixes
    /// (`exact.rs::seed_demand`): a demand read's seed.
    #[cfg(feature = "rust-import")]
    demand_seeds: Vec<demand::Seed>,
    /// Whether its code writes where the text it lowers is, a line or a
    /// column, other than as a place: `line!()`, `dbg!`, a static's key,
    /// a caller's site. A kept lowering of it can't move with its body
    /// (`kept::Read::Place`).
    #[cfg(feature = "rust-import")]
    places: std::cell::Cell<bool>,
    /// The bindings a demand read asked for so far: each is bound once in
    /// the read (`demand::Asked`).
    #[cfg(feature = "rust-import")]
    demand_bound: demand::Bound,
    /// The trait instances' cells a demand read binds, each where it first
    /// asks for it, which its pass replays once (D1166.1).
    #[cfg(feature = "rust-import")]
    demand_cells: Vec<exact::Given>,
    /// Each instance this body's calls looked up, by its template and its
    /// types' names, found or not (`bind_instance`): what a demand read
    /// read of the program's instances (D1166.3).
    #[cfg(feature = "rust-import")]
    bound_instances: demand::BoundInstances,
    /// The crate traits whose exact native instances this body's calls
    /// bound so far, each by its identity and its arguments: a trait is
    /// bound once at one set of arguments (`exact.rs`).
    #[cfg(feature = "rust-import")]
    exact_bound: exact::Bound,
    /// The types each crate trait instance's own members over `Self`
    /// give that implement it there, by the trait and its arguments'
    /// names (`exact.rs::filling`): computed once per instance.
    #[cfg(feature = "rust-import")]
    fillings: exact::Fillings,
    /// The uses `bind_member` makes while a trait instance's cell is made,
    /// which the cell keeps (`exact::Cell`).
    #[cfg(feature = "rust-import")]
    binding: Option<Vec<exact::Binding>>,
    /// The identities of the uses in `imported`'s list, which
    /// `exact::use_member` asks before it adds one.
    #[cfg(feature = "rust-import")]
    members: exact::Members,
    /// The crate trait each call of the generic read on a parameter
    /// selects through the parameter's bound, by the method's position:
    /// `self.content.size()` of `W: Widget<..>` is `Widget`'s.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    selections: Vec<(Position, ImmutableString)>,
    /// The crate-trait bounds of each of the body's generic parameters
    /// (`Generic::crate_bounds`).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    generic_crate_bounds: BTreeMap<ImmutableString, Box<[resolved::Type]>>,
    /// Whether this body is read only for those calls (`monomorphize`).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    collecting_instances: bool,
    /// Whether a generic parameter of this body reached a crate's item as a
    /// type of its own, or a generic compiled per instantiation: the body
    /// touches a crate's types only there, and is compiled per
    /// instantiation too (D629).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    reaches_host: bool,
    /// Each use of a script impl of a crate's trait that a crate's bound
    /// selects (D629): the impl item's index, its parameters' types, and
    /// the trait's arguments with its defaults filled in.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    impl_uses: Vec<ImplUse>,
    /// The trait arguments of the impl this method belongs to, as text.
    impl_instance: String,
    /// User trait bounds a generic use requires of its inferred types,
    /// each with the function whose bound it is and where the program
    /// writes it, when it does.
    pending_traits: Vec<PendingTrait>,
    /// Associated type equalities a generic use requires of its inferred
    /// types: `T::Output` and the bound's type.
    pending_projections: Vec<(Ty, Ty, Span)>,
    /// Trait bounds of generic parameters, whose values reach the trait's
    /// impls by their runtime type (`untold_impls`), with the trait's
    /// arguments and where the use is.
    pending_dispatches: Vec<(Ty, ImmutableString, Box<[Ty]>, Span)>,
    /// Type witnesses passed for `Default`-bounded generic parameters,
    /// written over their placeholders once the types are inferred.
    /// Each also says what its witness must name (`generics::Need`).
    /// Each witness placeholder with the type its parameter, named as
    /// declared, takes at the call.
    pending_witnesses: Vec<(String, ImmutableString, Ty, Span, generics::Need)>,
    /// Each opaque output a generic call here takes as a type argument,
    /// whose witness is its hidden type's (D1109), and where.
    witnessed_opaques: Vec<Witnessed>,
    /// This body's generic parameters a signature names inside a host
    /// type, in declaration order: each host operation here takes their
    /// witnesses after its operands.
    host_witnesses: Vec<ImmutableString>,
    /// The witnessed generics a proof being proven names as parameters.
    template_params: std::cell::RefCell<Box<[ImmutableString]>>,
    /// The witness names each such host operation took, by op index.
    witnessed_ops: BTreeMap<usize, Box<[ImmutableString]>>,
    /// Arithmetic on a literal's `{integer}` whose kind inference had not
    /// settled: each placeholder, written over with the kind's code once
    /// it has (`i32` when nothing binds it, as in Rust).
    pending_int_kinds: Vec<(String, Ty)>,
    /// Arithmetic whose operands' type inference had not settled (`|a, b|
    /// a + b`, before the call gives `a` and `b`), as rustc's obligation
    /// waits for it.
    pending_operands: Vec<operator::PendingOperands>,
    /// Integer literals past `i64` whose kind inference had not settled:
    /// each must fit the kind it settles on.
    pending_wide_literals: Vec<PendingWide>,
    /// Float literals and arithmetic of a `{float}` whose kind inference
    /// had not settled: each placeholder, written over once it has. A
    /// literal becomes its text, rounded to `f32` when that is its kind;
    /// arithmetic becomes the call that rounds to `f32`, or blanks before
    /// the parenthesized value when it is an `f64`.
    pending_float_kinds: Vec<PendingFloat>,
    /// `Default::default()` calls whose type inference fixes later:
    /// `(placeholder, type, span)`, written over with the type's default.
    pending_defaults: Vec<(String, Ty, Span)>,
    /// Each crate call's type argument a bound of the item holds of: one
    /// inference leaves open is rustc's E0283, as the bound's obligation
    /// stays ambiguous, where an unbounded one is its E0282.
    host_bounds: Vec<scope::HostBound>,
    /// Each operator whose left operand's type was unknown where it was
    /// read, in the body's order.
    operand_uses: Vec<scope::OperandUse>,
    /// Each crate call's type argument whose one bound but `Sized` is an
    /// outlives bound: one inference leaves open is rustc's E0284.
    outlived_arguments: Vec<scope::OutlivedArgument>,
    /// Whether the value being coerced is a crate call's argument, where
    /// a slice of a crate's widgets stands for an `impl IntoIterator`
    /// parameter that an array or an iterator of them fills
    /// (`coerce_children`).
    crate_argument: bool,
    no_struct: bool,
    /// The second `>` of a `>>` closing nested generic arguments.
    split_angle: Option<Position>,
    /// Where the block-like expression statement being parsed starts: an
    /// `if` there with no `else` is a statement, whose consequent must be
    /// `()` (E0308), where elsewhere its value is wanted (E0317).
    block_statement: Option<Position>,
    /// Where each `if` with no `else` starts: its value, `()`, where another
    /// type is expected is rustc's E0317.
    else_less: BTreeSet<Position>,
    /// The declared output of the body being parsed, for `?` and `return`.
    return_ty: Option<Ty>,
    /// Where the function being parsed writes its output type, which
    /// rustc's E0069 labels; a closure's is none.
    return_written: Option<Span>,
    /// A function whose `&mut` output borrows its receiver: each value it
    /// returns is the path to the place below the receiver
    /// (`places::returned_place`).
    place_output: bool,
    /// Explicit `return`s parsed so far; a closure that returns early has
    /// its declared or inferred output, not its body's type.
    returns: usize,
    /// Why an explicit `return` cannot leave this body, when it cannot.
    return_blocked: Option<&'static str>,
    /// In a crate with `impl Drop`: the scopes whose locals drop where they
    /// end (`drops.rs`), innermost last.
    drop_scopes: Vec<drops::Scope>,
    /// The first of `drop_scopes` the current body or closure opened: what
    /// a `return` leaves.
    drop_base: usize,
    /// The depth of `drop_scopes` the next loop's `break` and `continue`
    /// leave to, when its iteration opened a scope for its pattern.
    loop_drop_depth: Option<usize>,
    /// The subject of the pattern being read starts with `*`: a place
    /// read through a reference, which a match does not own.
    subject_deref: bool,
    /// The temporary scopes being read (`drops.rs`), innermost last.
    temporary_scopes: Vec<drops::Temporaries>,
    /// The first of `temporary_scopes` the current body or closure opened:
    /// what a `return`, `break`, `continue` or `?` may leave.
    temporary_base: usize,
    /// The `drops::Shape` of each temporary there whose type needs more
    /// than the walk of every part.
    temporary_shapes: BTreeMap<String, String>,
    /// What the tail of the block or body being read does with its
    /// temporaries before edition 2024 (`drops::Tails`).
    tails: drops::Tails,
    /// The guard type of each `RefCell` borrow and `Mutex` lock, by the
    /// call's span: std's guard (`Ref`, `RefMut` or `MutexGuard`) and the
    /// type of the value it lends (`cell::cell_guard_type`).
    cell_guard_types: BTreeMap<Span, (&'static str, Ty)>,
    /// The locals, by declaration, an assignment gave a `RefCell`'s guard
    /// (`r = c.borrow();`): each drops it where it ends.
    assigned_guards: BTreeSet<Span>,
    /// Expressions that read a place through a reference, which no
    /// temporary holds (`materialize`).
    borrowed: BTreeSet<Span>,
    /// Each `&` borrow of a chain of fields below a local, by the borrow's
    /// span: the local and the chain's place (`lend_argument`).
    borrowed_fields: BTreeMap<Span, (ImmutableString, origin::Fragment)>,
    /// Moves an arm made out of a local its bindings shadow, deferred to
    /// after the match (`drops::Clears::InArm`): each flag's declaration
    /// and what runs once the match ends.
    deferred_clears: Vec<(String, String)>,
    #[cfg(feature = "rust-import")]
    imported: Option<ImportedContext<'a>>,
    /// Structural uses keep their inference variables until the body's
    /// return and later uses have constrained them.
    #[cfg(feature = "rust-import")]
    pending_structural: Vec<(usize, Box<[Ty]>, Span)>,
    #[cfg(feature = "rust-import")]
    structural_defaults: Vec<(Ty, Ty, Span)>,
}

impl<'a> Parser<'a> {
    #[cfg(feature = "rust-import")]
    fn native_site(&self) -> Option<rawr_resolve::native::Site<'_>> {
        let imported = self.imported.as_ref()?;
        Some(imported.native?.at(imported.source))
    }

    /// `error`, a proven miss of what the running build holds natively.
    /// A member of a crate type the build holds, as a method of `Text`'s
    /// `Widget` impl it was built without, is a resident miss, which a save
    /// refuses at the use and never prepares for (D1157.3); any other is
    /// the miss a preparation answers.
    #[cfg(feature = "rust-import")]
    fn native_miss(&mut self, proven: bool, error: Error) -> Error {
        if proven && self.resident_owner(&error) {
            return self.resident_member_miss(error, "using the member");
        }
        if proven && let Some(site) = self.native_site() {
            site.record(&error);
        }
        error
    }

    /// Whether `error` misses a member of a crate type the running build
    /// holds natively.
    #[cfg(feature = "rust-import")]
    fn resident_owner(&self, error: &Error) -> bool {
        let Error::UnknownMember { owner, .. } = error else {
            return false;
        };
        self.models
            .host
            .type_(&rawr_runtime::host::path::public(owner))
            .is_some_and(|definition| definition.identity().imported().is_some())
    }

    /// `error`, a call of a member of a crate type the running build holds
    /// natively that it holds no native code for, `used` naming the call: a
    /// method the type declares inherently, or a trait's function of its
    /// impl, as `Default::default` that `Option::unwrap_or_default` calls.
    /// A save refuses it at the call and never prepares for it (D1157.3).
    #[cfg(feature = "rust-import")]
    fn resident_member_miss(&mut self, error: Error, used: &'static str) -> Error {
        if let Some(site) = self.native_site() {
            site.record_resident(&error, used);
        }
        error
    }

    /// `error`, at a `!` call of the dependency path `qualified` where
    /// the retained facades hold no macro, as a miss preparation answers:
    /// they hold a path's macro only when the program named the path when
    /// it was prepared, so a module they reach through other paths, as
    /// iced's `color` module through `Color`, is there without its
    /// `color!`.
    #[cfg(feature = "rust-import")]
    fn macro_miss(&mut self, qualified: &str, error: Error) -> Error {
        let declared = self
            .native_site()
            .is_some_and(|site| site.declared_binding(qualified));
        self.native_miss(declared, error)
    }

    fn new_with_offset(
        engine: &Engine,
        source: &'a str,
        models: Models,
        op_offset: usize,
        pattern_offset: usize,
        #[cfg(feature = "rust-import")] imported: Option<ImportedContext<'a>>,
    ) -> Self {
        let mut tokens = lex_rust(engine, source);
        if models.imports_variants() {
            tokens = expand_imported_variants(&models, tokens);
        }
        let associated = Shared::clone(&models.associated);
        let opaque_outputs = Shared::clone(&models.opaque_outputs);
        let edition = models.edition();

        let mut parser = Self {
            marker: std::marker::PhantomData,
            text: source,
            input: tokens.into(),
            models,
            bindings: BTreeMap::new(),
            output: origin::Fragment::default(),
            ops: Vec::new(),
            patterns: Vec::new(),
            op_offset,
            pattern_offset,
            numbering: ImmutableString::new(),
            last_type: Ty::Unit,
            last_expression: None,
            inference: Inference {
                associated,
                opaque_outputs,
                ..Inference::default()
            },
            callable: None,
            #[cfg(feature = "rust-import")]
            template: None,
            default_trait: None,
            formatter: None,
            copy_out: Vec::new(),
            copy_out_depth: 0,
            self_ty: None,
            self_path: None,
            impl_trait: None,
            root_expression_index: 0,
            expression_stack: Vec::new(),
            expression_child_indexes: Vec::new(),
            expression_paths: Vec::new(),
            normalize_private_calls: true,
            symbolic_only: false,
            #[cfg(feature = "rust-import")]
            recover_misses: false,
            #[cfg(feature = "rust-import")]
            recovered: Vec::new(),
            #[cfg(feature = "rust-import")]
            recovered_types: Vec::new(),
            #[cfg(feature = "rust-import")]
            revealing: None,
            hidden_outputs: BTreeMap::new(),
            loops: Vec::new(),
            closures: Vec::new(),
            moved_at: BTreeMap::new(),
            move_sites: BTreeMap::new(),
            receiver_moves: BTreeMap::new(),
            known_values: BTreeMap::new(),
            known_indices: Vec::new(),
            unsent_captures: BTreeMap::new(),
            opaque_captures: BTreeMap::new(),
            opaque_sends: Vec::new(),
            borrowed_captures: BTreeMap::new(),
            deferred: BTreeMap::new(),
            uninitialized: Vec::new(),
            matched_bindings: BTreeSet::new(),
            local_types: Vec::new(),
            shared_field_reads: BTreeSet::new(),
            unmovable: Unmovable::default(),
            values: BTreeSet::new(),
            destructuring: BTreeSet::new(),
            index_mut_elements: BTreeSet::new(),
            owning_closures: BTreeSet::new(),
            once_closures: BTreeMap::new(),
            copied_state: BTreeMap::new(),
            shared_call_fns: BTreeSet::new(),
            mutable_temporaries: BTreeSet::new(),
            mutable_call_fns: BTreeSet::new(),
            written_fn_traits: BTreeMap::new(),
            closure_count: 0,
            lifted: Vec::new(),
            closure_hints: Vec::new(),
            debug_spec: None,
            forward_spec: false,
            closure_hint: None,
            unannotated_let: None,
            annotated_let: None,
            bound_lifetimes: Vec::new(),
            expansions: 0,
            expansion_ends: Vec::new(),
            std_macro_ahead: false,
            local_macros: Vec::new(),
            block_statics: Vec::new(),
            static_reads: HashSet::new(),
            closure_outputs: Vec::new(),
            closure_output: None,
            closure_returns: Vec::new(),
            closure_return: None,
            async_step: None,
            async_closure: false,
            array_hint: None,
            collect_hint: None,
            pipelines: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            steps: BTreeMap::new(),
            range_values: BTreeMap::new(),
            last_range: None,
            field_entries: Vec::new(),
            native_modules: engine.global_modules().to_vec(),
            optional_subjects: BTreeMap::new(),
            lent_places: BTreeMap::new(),
            receiver_parts: BTreeSet::new(),
            tuple_fields: BTreeMap::new(),
            closure_blocks: BTreeMap::new(),
            chain_link: None,
            self_changed: std::cell::Cell::new(false),
            mutable_borrow: None,
            chosen: None,
            stored_items: None,
            viewed_whole: None,
            stored_inputs: false,
            lent_field: None,
            lent_mut_field: None,
            mutably_lent_fields: std::collections::HashSet::new(),
            lent_deref: None,
            bound_iterators: BTreeMap::new(),
            held_iter_mut: BTreeMap::new(),
            pending_iter_mut: None,
            entry_aliases: BTreeMap::new(),
            last_cell_borrow: None,
            cell_guards: BTreeMap::new(),
            pending_member: None,
            aliases: BTreeMap::new(),
            alias_roots: BTreeMap::new(),
            undeclared_mut: BTreeSet::new(),
            reborrow_selectors: BTreeMap::new(),
            flow: std::cell::RefCell::new(rawr_resolve::borrowck::record::Recorder::new(edition)),
            parameter_declarations: BTreeSet::new(),
            loop_entered: false,
            loop_iterator: None,
            loop_element: None,
            call_summaries: BTreeMap::new(),
            place_root: None,
            pattern_trace: std::cell::RefCell::new(None),
            argument_hints: Vec::new(),
            generic_argument_hints: Vec::new(),
            script_callables: false,
            script_callable: false,
            pending_arguments: None,
            reading_variant: false,
            frames: Vec::new(),
            frame_effects: Vec::new(),
            calls_noted: 0,
            frame_arrays: Vec::new(),
            pending_receivers: Vec::new(),
            call_parens: Vec::new(),
            callee: None,
            temporaries: 0,
            pending_conversions: Vec::new(),
            pending_formats: Vec::new(),
            pending_parses: Vec::new(),
            pending_collects: Vec::new(),
            settled_parses: Vec::new(),
            parse_count: 0,
            text_into: Vec::new(),
            pending_downcasts: Vec::new(),
            err_payloads: BTreeMap::new(),
            some_payloads: BTreeMap::new(),
            generics: BTreeMap::new(),
            assumed: Box::default(),
            proving: std::cell::RefCell::default(),
            constants: BTreeMap::new(),
            opaque: BTreeMap::new(),
            pending_turbofish: None,
            written_owners: BTreeMap::new(),
            trait_turbofish: None,
            path_values: HashSet::new(),
            #[cfg(feature = "rust-import")]
            path_outputs: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            opaque_values: Vec::new(),
            #[cfg(feature = "rust-import")]
            opaque_bounds: std::cell::RefCell::default(),
            spliced_traits: BTreeMap::new(),
            spliced_turbofish: BTreeMap::new(),
            std_probed: BTreeMap::new(),
            std_receivers: BTreeMap::new(),
            boxed_receivers: BTreeMap::new(),
            boxed_calls: BTreeSet::new(),
            host_turbofish: None,
            host_owner: None,
            explicit_trait_arguments: None,
            binding_mode: std::cell::Cell::new(None),
            or_binding_types: std::cell::RefCell::new(Vec::new()),
            written_patterns: std::cell::RefCell::new(Vec::new()),
            slice_arity: std::cell::Cell::new(0),
            host_checks: std::cell::RefCell::new(Vec::new()),
            host_binding_mode: std::cell::Cell::new(None),
            host_subject_place: None,
            deferred_hints: None,
            pending_bounds: Vec::new(),
            generic_traits: BTreeMap::new(),
            generic_trait_arguments: BTreeMap::new(),
            pending_instances: Vec::new(),
            literal_kinds: Vec::new(),
            literal_values: Vec::new(),
            trait_parameters: BTreeMap::new(),
            instance_trait_bounds: Vec::new(),
            instance_traits: Vec::new(),
            instance_calls: Vec::new(),
            #[cfg(feature = "rust-import")]
            sourced: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            crate_sources: Vec::new(),
            #[cfg(feature = "rust-import")]
            host_calls: BTreeMap::new(),
            instance_conversions: BTreeMap::new(),
            collecting_instances: false,
            pending_template_calls: Vec::new(),
            instance_uses: instance::Uses::default(),
            pending_objects: Vec::new(),
            #[cfg(feature = "rust-import")]
            pending_stand_ins: Vec::new(),
            #[cfg(feature = "rust-import")]
            pending_object_coercions: Vec::new(),
            #[cfg(feature = "rust-import")]
            stand_in_output: None,
            #[cfg(feature = "rust-import")]
            pending_outputs: Vec::new(),
            template_read: false,
            selecting: false,
            dropped: false,
            #[cfg(feature = "rust-import")]
            demand: None,
            #[cfg(feature = "rust-import")]
            demand_seeds: Vec::new(),
            #[cfg(feature = "rust-import")]
            places: std::cell::Cell::new(false),
            #[cfg(feature = "rust-import")]
            demand_bound: demand::Bound::new(),
            #[cfg(feature = "rust-import")]
            demand_cells: Vec::new(),
            #[cfg(feature = "rust-import")]
            bound_instances: demand::BoundInstances::new(),
            #[cfg(feature = "rust-import")]
            exact_bound: Vec::new(),
            #[cfg(feature = "rust-import")]
            fillings: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            binding: None,
            #[cfg(feature = "rust-import")]
            members: exact::Members::default(),
            selections: Vec::new(),
            generic_crate_bounds: BTreeMap::new(),
            reaches_host: false,
            impl_uses: Vec::new(),
            impl_instance: String::new(),
            pending_traits: Vec::new(),
            pending_projections: Vec::new(),
            pending_dispatches: Vec::new(),
            pending_witnesses: Vec::new(),
            witnessed_opaques: Vec::new(),
            host_witnesses: Vec::new(),
            template_params: std::cell::RefCell::new(Box::default()),
            witnessed_ops: BTreeMap::new(),
            pending_int_kinds: Vec::new(),
            pending_operands: Vec::new(),
            pending_wide_literals: Vec::new(),
            pending_float_kinds: Vec::new(),
            pending_defaults: Vec::new(),
            host_bounds: Vec::new(),
            operand_uses: Vec::new(),
            outlived_arguments: Vec::new(),
            crate_argument: false,
            no_struct: false,
            split_angle: None,
            block_statement: None,
            else_less: BTreeSet::new(),
            return_ty: None,
            return_written: None,
            place_output: false,
            returns: 0,
            return_blocked: None,
            drop_scopes: Vec::new(),
            drop_base: 0,
            loop_drop_depth: None,
            subject_deref: false,
            temporary_scopes: Vec::new(),
            temporary_base: 0,
            temporary_shapes: BTreeMap::new(),
            tails: drops::Tails::default(),
            cell_guard_types: BTreeMap::new(),
            assigned_guards: BTreeSet::new(),
            borrowed: BTreeSet::new(),
            borrowed_fields: BTreeMap::new(),
            deferred_clears: Vec::new(),
            #[cfg(feature = "rust-import")]
            imported,
            #[cfg(feature = "rust-import")]
            pending_structural: Vec::new(),
            #[cfg(feature = "rust-import")]
            structural_defaults: Vec::new(),
        };
        #[cfg(feature = "rust-import")]
        if !parser.models.native_projected.is_empty() {
            parser.read_native_associated();
        }
        parser.read_generics(&[]);
        parser
    }

    fn for_method(
        engine: &Engine,
        source: &'a str,
        models: Models,
        definition: &method::Definition,
        op_offset: usize,
        pattern_offset: usize,
        #[cfg(feature = "rust-import")] imported: Option<ImportedContext<'a>>,
    ) -> Result<Self, Error> {
        let mut parser = Self::new_with_offset(
            engine,
            source,
            models,
            op_offset,
            pattern_offset,
            #[cfg(feature = "rust-import")]
            imported,
        );
        parser.callable = Some(definition.key().clone());
        parser.default_trait = definition
            .trait_default()
            .map(|trait_name| (definition.owner(), trait_name.clone()));
        parser.impl_trait = definition.trait_name().cloned();
        let formatter = definition
            .trait_name()
            .filter(|trait_name| {
                matches!(trait_name.as_str(), "Debug" | "Display") && parser.models.runs(trait_name)
            })
            .and_then(|_| definition.parameters().first())
            .map(|parameter| parameter.name.text.clone())
            .or_else(|| definition.formatter().cloned());
        parser.return_ty = Some(Ty::from_resolved(definition.output()));
        parser.return_written = Some(definition.output().span());
        parser.place_output = definition.name() != "index_mut"
            && matches!(definition.receiver(), Some(receiver::Mode::Mutable))
            && parser
                .place_output(&Ty::from_resolved(definition.output()))
                .is_some();
        parser.read_generics(definition.generics());
        parser.define_opaque_outputs(definition.output());
        if let Some(trait_name) = definition.trait_name() {
            parser.prove_refinements(trait_name, definition.name(), definition.output());
        }
        parser.constants = const_generics(definition.generics());
        parser.assumed = assumed_generics(definition.generics());
        parser.opaque = definition.opaque().clone();
        parser.host_witnesses = host_witnesses(definition.generics());
        parser.impl_instance = instance_text(definition.trait_arguments());
        // `T` of `trait Convert<T>` is the impl's argument.
        if let Some(trait_name) = definition.trait_name()
            && let Some((_, declared)) = parser.models.traits.get(trait_name)
        {
            parser.trait_parameters = declared
                .generics
                .iter()
                .map(|generic| generic.name.text.clone())
                .zip(definition.trait_arguments().iter().map(Ty::from_resolved))
                .collect();
        }
        // An instance's body reads each of its template's generic
        // parameters as the type this instance gives it (D629).
        #[cfg(feature = "rust-import")]
        if let Some(types) = parser.models.instances.types.get(definition.key()).cloned() {
            for (name, ty) in types.iter() {
                parser
                    .trait_parameters
                    .insert(name.clone(), Ty::from_resolved(ty));
            }
        }
        #[cfg(feature = "rust-import")]
        parser.seed_selections(definition.key());
        #[cfg(feature = "rust-import")]
        parser.read_instance_conversions(definition.key(), definition.parameters());
        parser.copy_out = method_copied(definition, &parser.models)
            .into_iter()
            .map(|index| definition.parameters()[index].name.text.clone())
            .collect();

        for parameter in definition.parameters() {
            let ty = Ty::from_resolved(&parameter.ty);
            let invocation = ty.invocation().is_some();
            parser.parameter_declarations.insert(parameter.name.span);
            parser.bindings.insert(
                parameter.name.text.clone(),
                Binding {
                    mutable: matches!(ty, Ty::Reference { mutable: true, .. }),
                    available: true,
                    ty,
                    declaration: parameter.name.span,
                    kind: if invocation {
                        BindingKind::Invocation
                    } else {
                        BindingKind::Local
                    },
                },
            );
        }
        parser.bind_kept(definition.parameters(), &method_kept(definition));

        if let Some(name) = formatter {
            parser.bind_formatter(name);
        }

        parser.self_ty = Some(impl_self_ty(definition, &BTreeMap::new()));
        if let Some(resolved::Type::Path(owner)) = definition.builtin_owner()
            && matches!(owner.target, resolved::Target::Host { .. })
        {
            parser.self_path = Some(owner.name.clone());
        }
        if let Some(mode) = definition.receiver() {
            let owner = impl_self_ty(definition, &BTreeMap::new());
            let (ty, mutable) = match mode {
                receiver::Mode::Shared => (
                    Ty::Reference {
                        mutable: false,
                        target: Box::new(owner),
                    },
                    false,
                ),
                receiver::Mode::Mutable => (
                    Ty::Reference {
                        mutable: true,
                        target: Box::new(owner),
                    },
                    true,
                ),
                // `self: Box<Self>` is the box itself.
                receiver::Mode::Owned if definition.receiver_boxed() => {
                    (Ty::Boxed(Box::new(owner)), definition.receiver_mutable())
                }
                receiver::Mode::Owned => (owner, definition.receiver_mutable()),
            };
            parser.bindings.insert(
                "self".into(),
                Binding {
                    ty,
                    mutable,
                    available: true,
                    declaration: definition
                        .receiver_span()
                        .expect("resolved receiver modes retain their declaration span"),
                    kind: BindingKind::Receiver {
                        owner: definition.owner_name().into(),
                    },
                },
            );
        }

        Ok(parser)
    }

    fn for_function(
        engine: &Engine,
        source: &'a str,
        models: Models,
        definition: &item::Function,
        key: rawr_runtime::item::Key,
        op_offset: usize,
        pattern_offset: usize,
        #[cfg(feature = "rust-import")] imported: Option<ImportedContext<'a>>,
    ) -> Self {
        let mut parser = Self::new_with_offset(
            engine,
            source,
            models,
            op_offset,
            pattern_offset,
            #[cfg(feature = "rust-import")]
            imported,
        );
        parser.callable = Some(key);
        parser.return_ty = Some(
            definition
                .output
                .as_ref()
                .map_or(Ty::Unit, Ty::from_resolved),
        );
        parser.return_written = definition.output.as_ref().map(resolved::Type::span);
        parser.place_output = !definition.body.constant
            && this_parameter(definition).is_some()
            && definition
                .output
                .as_ref()
                .is_some_and(|output| parser.place_output(&Ty::from_resolved(output)).is_some());
        parser.read_generics(&definition.generics);
        if let Some(output) = &definition.output {
            parser.define_opaque_outputs(output);
        }
        parser.constants = const_generics(&definition.generics);
        parser.assumed = assumed_generics(&definition.generics);
        parser.host_witnesses = host_witnesses(&definition.generics);
        // An instance's body reads each of its template's generic
        // parameters as the type this instance gives it (D629).
        let types = parser
            .callable
            .as_ref()
            .and_then(|key| parser.models.instances.types.get(key).cloned());
        if let Some(types) = types {
            for (name, ty) in types.iter() {
                parser
                    .trait_parameters
                    .insert(name.clone(), Ty::from_resolved(ty));
            }
        }
        #[cfg(feature = "rust-import")]
        if let Some(key) = parser.callable.clone() {
            parser.read_instance_conversions(&key, &definition.parameters);
            parser.seed_selections(&key);
        }

        let receiver = this_parameter(definition);
        parser.copy_out = function_copied(definition)
            .into_iter()
            .map(|index| definition.parameters[index].name.text.clone())
            .collect();
        for (index, parameter) in definition.parameters.iter().enumerate() {
            let ty = Ty::from_resolved(&parameter.ty);
            // The `&mut` parameter is `this`, the caller's place.
            if Some(index) == receiver {
                parser.bindings.insert(
                    "self".into(),
                    Binding {
                        ty: ty.clone(),
                        mutable: true,
                        available: true,
                        declaration: parameter.name.span,
                        kind: BindingKind::Local,
                    },
                );
                parser.alias_element(
                    parameter.name.text.clone(),
                    parameter.name.span,
                    ty,
                    origin::Fragment::plain("self"),
                    "self".into(),
                );
                continue;
            }
            let invocation = ty.invocation().is_some();
            parser.parameter_declarations.insert(parameter.name.span);
            parser.bindings.insert(
                parameter.name.text.clone(),
                Binding {
                    mutable: matches!(ty, Ty::Reference { mutable: true, .. }),
                    available: true,
                    ty,
                    declaration: parameter.name.span,
                    kind: if invocation {
                        BindingKind::Invocation
                    } else {
                        BindingKind::Local
                    },
                },
            );
        }
        parser.bind_kept(&definition.parameters, &function_kept(definition));
        if let Some(name) = definition.formatter.clone() {
            parser.bind_formatter(name);
        }

        parser
    }

    /// The variables of an embedder's `Scope`, which the script reads as
    /// locals the host declared: each has its value's type, as a value a
    /// registered function returns does, and a constant is immutable.
    fn bind_scope(&mut self, scope: &Scope) {
        use std::any::TypeId;
        for (name, constant, value) in scope.iter_raw() {
            let id = value.type_id();
            let ty = if id == TypeId::of::<rawr_runtime::INT>() {
                Ty::Int(Int::I64)
            } else if id == TypeId::of::<rawr_runtime::FLOAT>() {
                Ty::Float(Float::F64)
            } else if id == TypeId::of::<bool>() {
                Ty::Bool
            } else if id == TypeId::of::<char>() {
                Ty::Char
            } else if id == TypeId::of::<ImmutableString>() {
                Ty::String
            } else if id == TypeId::of::<()>() {
                Ty::Unit
            } else {
                Ty::Unknown
            };
            self.bindings.insert(
                name.into(),
                Binding {
                    ty,
                    mutable: !constant,
                    available: true,
                    declaration: Span::NONE,
                    kind: BindingKind::Local,
                },
            );
        }
    }
}
