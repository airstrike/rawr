# Where code in the nominal lowering goes

`lower/src/lib.rs`, the root of the `rawr-lower` crate, is the parent of the
nominal lowering's modules under `lower/src/`. It holds their `mod`
declarations, the imports and re-exports that tie them together, the `Parser`
struct and its constructors (`new_with_offset`, `for_method`, `for_function`,
`bind_scope`). Everything else lives in the module its concern names below.
This map says where each concern lives, so new code goes to its module from
the start.

## Rules

- New parser functions and types go into the module their concern names
  below, never into `lib.rs`. A module that only extends the parser may
  `use super::*;`. A module with types of its own imports explicitly.
- A module the conversion table below marks converted holds its parser code
  as free functions, `fn f(parser: &mut Parser<'_>, …)`, and new code there
  follows suit. A module not yet converted holds `impl Parser<'_> { … }`
  blocks, and it converts in its turn.
- Outside its module a type is named by its module path (`coverage::Key`,
  `format::Spec`, `pattern::Syntax`), never by a composite name.
- A feature branch does not move code between modules. It changes code where it
  is, and new or changed code follows `RUST_STYLE.md` and `OPAQUE.md`.
- The root moves code on main between merges, as a pure move (no edits), and
  only when no open branch touches it. Branches then rebase over the move.
- A long function is split only when a fix touches it and the split is shown by
  the tests the fix adds. A signature with many parameters becomes a bundle the
  same way.

## Converting `Parser`'s methods to free functions

The conversion stopped after `postfix` (D1185). Under `[profile.local]`'s thin-local LTO an edit in a converted module still re-optimizes most of the crate's codegen units, and turning LTO off cost the installed rawr 37–49% of its lowering speed. The table stays as the order to follow if that changes.

rustc places a method's code by its self type's module, so every `Parser`
method lands in one codegen unit, whichever module holds it. LLVM
re-optimizes that unit whole after any rawr-lower edit, which keeps the edit
over the 30 s bar (D1184). Each module's `Parser` methods therefore become
free functions in that module, one module per commit, largest first. The
rewrite is mechanical. `&mut self` becomes `parser: &mut Parser<'_>`, `&self`
becomes `parser: &Parser<'_>`, `self` becomes `parser`, and a caller in
another module writes `module::f(parser, …)`. Nothing is renamed or
reordered. A call the borrow checker refuses as `f(parser, parser.g())`
takes its argument from a `let` first.

The residual stays methods. It is `lib.rs`'s constructors (`new_with_offset`,
`for_method`, `for_function`, `bind_scope`; 6,207 IR lines) and `tokens.rs`'s
token primitives (`peek`, `next`, `expect` and their kin; 2,035 IR lines).
`lib.rs`'s five other methods (`native_site`, `native_miss`,
`resident_owner`, `resident_member_miss`, `macro_miss`; 206 IR lines) are
concern code and convert last.

The order is by size. IR lines are `cargo llvm-lines -p rawr-lower --lib
--features rust-import` on the dev profile at `db01e1ae0`, summed over each
module's `Parser` methods with their closures and generic copies. All
`Parser` methods came to 642,278 IR lines in 84 modules. The fifth column
is the share of that total converted once every row down to this one is.
Source lines count each module's `impl Parser` blocks. The conversion stops
when the residual unit is about 0.5 MB of object code or both loops are
under 25 s on worst-case edits (D1184.3).

| Order | Module | IR lines | Share | Converted through this row | Source lines | State |
|---|---|---|---|---|---|---|
| 1 | `postfix` | 44,154 | 6.9% | 6.9% | 5,103 | converted |
| 2 | `host_call` | 27,557 | 4.3% | 11.2% | 3,688 | |
| 3 | `pattern` | 27,172 | 4.2% | 15.4% | 3,621 | |
| 4 | `iterator` | 25,915 | 4.0% | 19.4% | 2,894 | |
| 5 | `expr` | 22,446 | 3.5% | 22.9% | 2,759 | |
| 6 | `call` | 21,692 | 3.4% | 26.3% | 2,422 | |
| 7 | `branch` | 21,615 | 3.4% | 29.7% | 2,600 | |
| 8 | `path` | 21,376 | 3.3% | 33.0% | 2,744 | |
| 9 | `trait_call` | 20,700 | 3.2% | 36.2% | 2,696 | |
| 10 | `builtin_method` | 18,359 | 2.9% | 39.1% | 2,257 | |
| 11 | `construct` | 18,202 | 2.8% | 41.9% | 2,209 | |
| 12 | `host_signature` | 17,086 | 2.7% | 44.6% | 2,875 | |
| 13 | `places` | 16,508 | 2.6% | 47.1% | 2,192 | |
| 14 | `traits` | 15,457 | 2.4% | 49.5% | 2,551 | |
| 15 | `local_type` | 15,309 | 2.4% | 51.9% | 2,073 | |
| 16 | `borrows` | 15,180 | 2.4% | 54.3% | 2,407 | |
| 17 | `format` | 14,698 | 2.3% | 56.6% | 1,919 | |
| 18 | `coerce` | 13,102 | 2.0% | 58.6% | 1,707 | |
| 19 | `generics` | 12,501 | 1.9% | 60.6% | 1,748 | |
| 20 | `operator` | 11,882 | 1.8% | 62.4% | 1,491 | |
| 21 | `binding` | 11,688 | 1.8% | 64.2% | 1,619 | |
| 22 | `conversion` | 11,364 | 1.8% | 66.0% | 1,739 | |
| 23 | `drops` | 10,965 | 1.7% | 67.7% | 1,825 | |
| 24 | `closure` | 10,076 | 1.6% | 69.3% | 1,401 | |
| 25 | `compare` | 9,470 | 1.5% | 70.8% | 1,169 | |
| 26 | `loops` | 9,279 | 1.4% | 72.2% | 1,092 | |
| 27 | `keyed` | 8,892 | 1.4% | 73.6% | 1,066 | |
| 28 | `coverage` | 8,591 | 1.3% | 74.9% | 1,061 | |
| 29 | `exact` | 8,261 | 1.3% | 76.2% | 1,269 | |
| 30 | `body` | 8,156 | 1.3% | 77.5% | 1,206 | |
| 31 | `std_item` | 7,923 | 1.2% | 78.7% | 1,104 | |
| 32 | `collect` | 7,334 | 1.1% | 79.9% | 1,182 | |
| 33 | `proof` | 7,111 | 1.1% | 81.0% | 909 | |
| 34 | `counted` | 6,291 | 1.0% | 81.9% | 790 | |
| 35 | `moves` | 5,963 | 0.9% | 82.9% | 964 | |
| 36 | `cell` | 5,695 | 0.9% | 83.8% | 700 | |
| 37 | `statement` | 5,271 | 0.8% | 84.6% | 709 | |
| 38 | `std_impl` | 5,145 | 0.8% | 85.4% | 713 | |
| 39 | `expand` | 4,325 | 0.7% | 86.1% | 688 | |
| 40 | `constant` | 4,040 | 0.6% | 86.7% | 581 | |
| 41 | `instance` | 3,792 | 0.6% | 87.3% | 662 | |
| 42 | `unify` | 3,716 | 0.6% | 87.9% | 557 | |
| 43 | `mutability` | 3,575 | 0.6% | 88.4% | 580 | |
| 44 | `block_static` | 3,556 | 0.6% | 89.0% | 501 | |
| 45 | `cow` | 3,516 | 0.5% | 89.5% | 497 | |
| 46 | `trait_object` | 3,186 | 0.5% | 90.0% | 457 | |
| 47 | `thread_local` | 3,183 | 0.5% | 90.5% | 371 | |
| 48 | `thread` | 3,109 | 0.5% | 91.0% | 381 | |
| 49 | `obligation` | 3,090 | 0.5% | 91.5% | 435 | |
| 50 | `stored` | 3,027 | 0.5% | 91.9% | 462 | |
| 51 | `reborrow` | 2,864 | 0.4% | 92.4% | 536 | |
| 52 | `time` | 2,817 | 0.4% | 92.8% | 254 | |
| 53 | `names` | 2,602 | 0.4% | 93.2% | 332 | |
| 54 | `poll` | 2,349 | 0.4% | 93.6% | 286 | |
| 55 | `attributes` | 2,308 | 0.4% | 94.0% | 442 | |
| 56 | `walk` | 2,258 | 0.4% | 94.3% | 234 | |
| 57 | `emit` | 2,144 | 0.3% | 94.6% | 151 | |
| 58 | `assignee` | 2,139 | 0.3% | 95.0% | 320 | |
| 59 | `error_object` | 2,008 | 0.3% | 95.3% | 270 | |
| 60 | `object_stand_in` | 1,904 | 0.3% | 95.6% | 291 | |
| 61 | `fmt_write` | 1,881 | 0.3% | 95.9% | 220 | |
| 62 | `lvalue` | 1,839 | 0.3% | 96.2% | 346 | |
| 63 | `provided` | 1,626 | 0.3% | 96.4% | 236 | |
| 64 | `from_str` | 1,598 | 0.2% | 96.7% | 210 | |
| 65 | `type_path` | 1,572 | 0.2% | 96.9% | 185 | |
| 66 | `std_scope` | 1,343 | 0.2% | 97.1% | 199 | |
| 67 | `dispatch` | 1,301 | 0.2% | 97.3% | 102 | |
| 68 | `any_object` | 1,158 | 0.2% | 97.5% | 148 | |
| 69 | `lending` | 1,130 | 0.2% | 97.7% | 211 | |
| 70 | `similar` | 848 | 0.1% | 97.8% | 153 | |
| 71 | `known_panic` | 751 | 0.1% | 97.9% | 127 | |
| 72 | `annotated` | 722 | 0.1% | 98.0% | 76 | |
| 73 | `opaque_bound` | 720 | 0.1% | 98.1% | 116 | |
| 74 | `wide` | 701 | 0.1% | 98.3% | 98 | |
| 75 | `reverse` | 685 | 0.1% | 98.4% | 89 | |
| 76 | `sequence` | 459 | 0.1% | 98.4% | 68 | |
| 77 | `chosen` | 446 | 0.1% | 98.5% | 80 | |
| 78 | `stand_in` | 431 | 0.1% | 98.6% | 55 | |
| 79 | `method_path` | 348 | 0.1% | 98.6% | 56 | |
| 80 | `overflow` | 173 | 0.0% | 98.7% | 30 | |
| 81 | `range` | 151 | 0.0% | 98.7% | 22 | |
| 82 | `kept` | 53 | 0.0% | 98.7% | 13 | |

## Modules

Modules are named by their symbols; line numbers drift.

### Types and data

| Module | Concern | Symbols |
|---|---|---|
| `ty` | the lowering's types | `Ty`, `Int`, `Float`, `Pointer`, `Counter`, `Keyed`, `HostTyProof`, the type predicates (`contains_inference`, `same_inferred`, …) |
| `inference` | type variables and rollback | `Inference`, `Checkpoint`, `Undo`, `Patch` |
| `unify` | unification and projections | `unify_type`, `selected_projection`, `unifies` |
| `op` | lowered operations | `Op`, `PreludeOp`, `ExecutableOp`, `WitnessedOp`, `Keys`, `register`, runtime validation |
| `models` | program and crate models | `Models`, `Tables`, `ScriptTraitImpl`, `Nominal` |
| `scope` | the parser's scopes | `Binding`, `BindingKind`, `Frame`, `LoopFrame`, `Branch`, `BoundIterator` |
| `expr` | expressions | `ParsedExpr`, `parse_expr*`, `parse_operand`, `parse_primary`, `parse_name_primary`, `parse_name_value` |
| `wide` | 128-bit and pending numeric literals | `Wide`, `PendingWide`, `PendingFloat`, `wide_literal`, `wide_binary` |
| `range` | std's range types as values | `range::Open`, `range::Kind`, `range::Bounds`, `range::parts`, `range::read`, `range::new`, `range::next`, `range::steps`, `stepped_item`, `range_provides` |
| `naming` | generated names and placeholders | `SENTINEL`, `DEBUG_DISPATCHER`, `method_name`, `function_display_name`, the `*_dispatcher_name` and `*_placeholder` functions |
| `tokens` | the token stream | `next`, `peek*`, `expect*`, `lex_rust`, `split_arguments`, `span`, `text_end` |

### Bodies, statements and control flow

| Module | Concern | Symbols |
|---|---|---|
| `entry` | the lowering's entry | `lower`, `with_uses`, `lower_with_context`, `Output`, `Lowered` |
| `body` | function and method bodies | `parse`, `method_body`, `function_body`, `fix_opaque*`, `finish_uninitialized` |
| `statement` | statements | `parse_statement`, `parse_expression_statement`, `parse_assignment`, `terminate`, scope frames |
| `binding` | `let` and its bindings | `parse_binding_statement`, `parse_let_else`, `destructure*` |
| `branch` | `match`, `if`, let chains | `parse_match`, `parse_if`, `parse_chain`, `parse_match_action`, `parse_host_match`, `matches!` |
| `loops` | loops and jumps | `parse_loop`, `parse_for`, `parse_jump`, `parse_return` |
| `attributes` | attributes and items in bodies | `cfg_predicate`, `outer_attributes`, `skip_nested_item` |
| `moves` | moves | `move_local`, `move_part`, `move_capture`, `moved_value` |
| `mutability` | mutability checks | `immutable_assignment`, `require_mutable_receiver` |
| `assignee` | destructuring assignment, rewritten to a `let` and plain assignments | `splice_destructuring`, `assignment_span` |
| `lvalue` | assignment places | `Lvalue`, `PlaceStep`, `OpenedPlace`, `nested_parts`, `compound_assignment`, `nested_step` |
| `pattern` | patterns and bindings | `pattern::Syntax`, `pattern::Host`, `parse_pattern*`, `resolve_*_pattern*`, `host_pattern*`, `bind_let_pattern` |
| `coverage` | match exhaustiveness and refutability | `coverage::Key`, `coverage::Pattern`, `coverage::Witness`, `Scalar`, `coverage_witnesses`, `require_irrefutable` |
| `closure` | closures and async blocks | `closure::Scope`, `closure::Lifted`, `parse_closure`, `parse_async*`, `parse_tokio_macro` |

### Calls, operators and values

| Module | Concern | Symbols |
|---|---|---|
| `call` | calls and arguments | `parse_script_call`, `parse_call_arguments`, `call_function_value`, `mutable_arguments` |
| `postfix` | method chains, indexing and `?` | `parse_postfix_steps`, `parse_array_method`, `parse_sort_method`, `parse_try` |
| `path` | qualified paths | `parse_qualified_path`, `parse_owner_function`, `parse_imported_variant`, `parse_builtin_path` |
| `trait_call` | trait method calls | `parse_std_trait_call`, `parse_typed_std_trait_call`, `parse_*trait*_call` |
| `traits` | trait resolution | `select_impl`, `receiver_method`, `type_implements`, `check_associated_bounds` |
| `std_scope` | std traits in scope at a method call | `std_trait_in_scope`, `unscoped_std_method`, `unscoped_facade_method` |
| `generics` | generic instances and witnesses | `fresh_generics`, `finish_witnesses`, `bind_instance`, `instantiate` |
| `operator` | operators and casts | `parse_binary`, `apply_binary`, `cast`, `operator_impl`, `index_impl` |
| `compare` | comparisons | `equality`, `partial_ord_operator`, `parse_ord_method`, `compare_value`, `equal_value` |
| `conversion` | conversions | `parse_conversion_into`, `finish_conversion`, `parse_try_into`, `PendingConversion` |
| `coerce` | coercions at a use site | `coerce_expr`, `coerce_branches`, `coerce_implemented_trait` |
| `construct` | values built by name | `parse_struct_fields`, `parse_array`, `parse_prelude_constructor`, `parse_imported_struct` |
| `constant` | literals, constants, compile-time macros | `literal`, `literal_kind`, `constant_use`, `compile_time_text` |
| `local_type` | types written in bodies | `parse_local_type`, `dyn_type`, `resolve_type`, `parse_alias_type` |
| `stored` | a `&mut` stored in a value, and views of a collection's elements (D1113) | `parse_stored`, `store_borrow`, `store_argument`, `view_of`, `view_call`, `stored_holder`, `through_stored`, `holds_stored`, `stored_temporary`, `bind_stored`, `bind_stored_pattern`, `bind_kept`, `lend_kept` |
| `format` | format strings and specs | `format::Spec`, `format::RawSpec`, `DebugSpec`, `parse_format`, `parse_print`, `parse_panic_macro`, `parse_dbg` |
| `builtin_method` | builtin values' methods | `parse_string_method`, `parse_option_method`, `parse_result_method`, `vec_method`, `str_method`, `int_method` |
| `time` | `Duration` and `Instant` | `parse_time_method`, `time_binary`, `time_method` |
| `thread_local` | `thread_local!` keys and `LocalKey<T>`'s methods | `local_key`, `parse_local_key_member`, `end_main_thread` |
| `from_str` | `FromStr` and std's parse errors | `parse_str_parse`, `ParseError`, `parse_text` |
| `error_object` | std's `dyn Error` | `ErrorObject`, `error_object`, `parse_error_member` |
| `any_object` | std's `dyn Any` and the downcasts of it and of `dyn Error` | `any_object::Key`, `AnyObject`, `any_object`, `parse_downcast`, `downcast_key` |
| `std_item` | std paths in bodies | `check_std_path`, `parse_mem_call`, `parse_size_of`, `std_alias`, `prelude_alias` |
| `names` | names in scope and their errors | `lexical_scope`, `unknown_variable`, `unknown_function` |
| `emit` | emitting operations | `op_call`, `materialize`, `private_call`, `write_over` |
| `proof` | proofs of executable operations | `prove_executable_op`, `type_provides`, `proven_type` |

### Crates

| Module | Concern | Symbols |
|---|---|---|
| `imported` | crate instantiation | `imported`, `Revealed`, `reveal` and their helpers |
| `instances` | the instance tables the reveal fills (D1178) | `Instances`, `Instance`, `Selections`, `InstanceTraitBound`, `ImplInstance`, `Demanded` |
| `surface` | crate surface types | `imported_surface_type`, `instance_surface_type`, `ImportedUse` |
| `host_signature` | crate signatures at a call | `select_host_signature_form`, `instantiate_host_signature`, `instantiate_host_type` |
| `host_call` | crate calls, values and fields | `parse_host_method`, `call_host_function`, `parse_host_macro`, `read_imported_field`, `ImportedContext` |
| `collect` | crate uses a body collects | `collect_imported_call`, `crossing_slots` |
| `dispatch` | function and method writers | the `write_*` dispatchers, `dispatch_host_method`, `copied_parameters`, `function_kept`, `method_kept` |
| `relocate` | syntax tree rewriting | `relocate`, `rewrite_statements` |

Existing modules (`places`, `borrows`, `drops`, `std_method`, `std_impl`,
`iterator`, `sequence`, `literal`, `method_path`, `cow`, `keyed`, `cell`,
`location`, `overflow`, …) keep their concerns. The parent's unit tests are in
`tests.rs`.
