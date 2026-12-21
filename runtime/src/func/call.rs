//! Implement function-calling mechanism for [`Engine`].

use super::{get_builtin_binary_op_fn, get_builtin_op_assignment_fn, RawrFunc};
use crate::api::default_limits::MAX_DYNAMIC_PARAMETERS;
use crate::ast::{Expr, FnCallExpr, FnCallHashes};
use crate::engine::{KEYWORD_FN_PTR_CALL, KEYWORD_FN_PTR_CURRY};
#[cfg(feature = "internals")]
use crate::eval::EvalContext;
use crate::eval::{site, Caches, FnResolutionCacheEntry, GlobalRuntimeState, Site};
use crate::tokenizer::{is_valid_function_name, Token};
use crate::types::{dynamic::Union, fn_ptr::FnPtrType};
use crate::{
    calc_fn_hash, calc_fn_hash_full, Dynamic, Engine, FnArgsVec, FnPtr, ImmutableString, Position,
    RawrResult, RawrResultOf, Scope, Shared, ERR,
};
use std::collections::hash_map::Entry;
use std::{any::TypeId, convert::TryFrom, mem};

/// Arguments to a function call, which is a list of [`&mut Dynamic`][Dynamic].
pub type FnCallArgs<'a> = [&'a mut Dynamic];

/// A type that temporarily stores a mutable reference to a `Dynamic`,
/// replacing it with a cloned copy.
///
/// The copy lives outside the backup, in the caller's own local: the
/// closure that restores the first argument holds the backup, and the
/// copy it lends must not be part of what that closure borrows (#540).
#[derive(Debug)]
struct ArgBackup<'a> {
    orig_mut: Option<&'a mut Dynamic>,
}

impl<'a> ArgBackup<'a> {
    /// Create a new `ArgBackup`.
    #[inline(always)]
    pub fn new() -> Self {
        Self { orig_mut: None }
    }
    /// This function replaces the first argument of a method call with a clone copy.
    /// This is to prevent a pure function unintentionally consuming the first argument.
    ///
    /// `restore_first_arg` must be called before the end of the scope to prevent the shorter
    /// lifetime from leaking.
    ///
    /// # Safety
    ///
    /// This method blindly casts a reference to another lifetime, which saves allocation and
    /// string cloning.
    ///
    /// As long as `restore_first_arg` is called before the end of the scope, the shorter lifetime
    /// will not leak.
    ///
    /// # Panics
    ///
    /// Panics when `args` is empty.
    #[inline(always)]
    pub fn change_first_arg_to_copy(&mut self, args: &mut FnCallArgs<'a>, copy: &mut Dynamic) {
        // Clone the original value.
        *copy = args[0].clone();

        // Replace the first reference with a reference to the clone, force-casting the lifetime.
        // Must remember to restore it later with `restore_first_arg`.
        //
        // SAFETY:
        //
        // Blindly casting a reference to another lifetime saves allocation and string cloning,
        // but must be used with the utmost care.
        //
        // We can do this here because, before the end of this scope, we'd restore the original
        // reference via `restore_first_arg`. Therefore this shorter lifetime does not leak.
        self.orig_mut = Some(mem::replace(&mut args[0], unsafe {
            mem::transmute::<&mut Dynamic, &'a mut Dynamic>(copy)
        }));
    }
    /// This function restores the first argument that was replaced by `change_first_arg_to_copy`.
    ///
    /// # Safety
    ///
    /// If `change_first_arg_to_copy` has been called, this function **MUST** be called _BEFORE_
    /// exiting the current scope.  Otherwise it is undefined behavior as the shorter lifetime will leak.
    #[inline(always)]
    pub fn restore_first_arg(&mut self, args: &mut FnCallArgs<'a>) {
        args[0] = self.orig_mut.take().unwrap();
    }
}

impl Drop for ArgBackup<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        // Panic if the shorter lifetime leaks.
        assert!(
            self.orig_mut.is_none(),
            "ArgBackup::restore_first_arg has not been called prior to existing this scope"
        );
    }
}

// Ensure no data races in function call arguments.
#[inline]
pub fn ensure_no_data_race(fn_name: &str, args: &FnCallArgs, is_ref_mut: bool) -> RawrResultOf<()> {
    args.iter()
        .skip(usize::from(is_ref_mut))
        .position(|a| a.is_locked())
        .map_or(Ok(()), |n| {
            Err(ERR::ErrorDataRace(
                format!("argument #{} of function '{fn_name}'", n + 1),
                Position::NONE,
            )
            .into())
        })
}

/// Is a function name an anonymous function?
#[inline]
#[must_use]
pub fn is_anonymous_fn(name: &str) -> bool {
    name.starts_with(crate::engine::FN_ANONYMOUS)
}

impl Engine {
    /// Generate the signature for a function call.
    #[inline]
    #[must_use]
    fn gen_fn_call_signature(&self, fn_name: &str, args: &[&mut Dynamic]) -> String {
        format!(
            "{fn_name} ({})",
            args.iter()
                .map(|a| if a.is_string() {
                    "&str | ImmutableString | String"
                } else {
                    self.map_type_name(a.type_name())
                })
                .collect::<FnArgsVec<_>>()
                .join(", ")
        )
    }

    /// Resolve a normal (non-qualified) function call.
    ///
    /// Search order:
    /// 1) AST - script functions in the AST
    /// 2) Global namespace - functions registered via `Engine::register_XXX`
    /// 3) Global registered modules - packages
    /// 4) Imported modules - functions marked with global namespace
    /// 5) Static registered modules
    #[must_use]
    fn resolve_fn<'s>(
        &self,
        _global: &GlobalRuntimeState,
        caches: &'s mut Caches,
        local_entry: &'s mut Option<FnResolutionCacheEntry>,
        op_token: Option<&Token>,
        hash_base: u64,
        args: Option<&mut FnCallArgs>,
        allow_dynamic: bool,
    ) -> Option<&'s FnResolutionCacheEntry> {
        let mut hash = args.as_deref().map_or(hash_base, |args| {
            calc_fn_hash_full(hash_base, args.iter().map(|a| a.type_id()))
        });

        let cache = caches.fn_resolution_cache_mut();

        match cache.dict.entry(hash) {
            Entry::Occupied(entry) => entry.into_mut().as_ref(),
            Entry::Vacant(entry) => {
                let num_args = args.as_deref().map_or(0, FnCallArgs::len);
                // Whether to try every parameter as `Dynamic` first: the
                // bitmask reaches no parameter past its width, so a
                // function of more is found where it takes each so.
                let mut wide = num_args > MAX_DYNAMIC_PARAMETERS;
                let mut max_bitmask = 0; // One above maximum bitmask based on number of parameters.
                                         // Set later when a specific matching function is not found.
                let mut bitmask = 1usize; // Bitmask of which parameter to replace with `Dynamic`

                loop {
                    // First check scripted functions in the AST or embedded environments
                    let func = _global
                        .lib
                        .iter()
                        .rev()
                        .find_map(|m| m.get_fn(hash).map(|f| (f, m.id_raw())));

                    // Then check the global namespace
                    let func = func.or_else(|| {
                        self.global_modules
                            .iter()
                            .find_map(|m| m.get_fn(hash).map(|f| (f, m.id_raw())))
                    });

                    // Then check imported modules for global functions, then global sub-modules for global functions
                    let func = func
                        .or_else(|| _global.get_qualified_fn(hash, true))
                        .or_else(|| {
                            self.global_sub_modules
                                .values()
                                .filter(|m| m.contains_indexed_global_functions())
                                .find_map(|m| m.get_qualified_fn(hash).map(|f| (f, m.id_raw())))
                        });

                    if let Some((f, s)) = func {
                        // Specific version found
                        let new_entry = FnResolutionCacheEntry {
                            func: f.clone(),
                            source: s.cloned(),
                        };
                        return if cache.bloom_filter.is_absent_and_set(hash) {
                            // Do not cache "one-hit wonders"
                            *local_entry = Some(new_entry);
                            local_entry.as_ref()
                        } else {
                            // Cache entry
                            entry.insert(Some(new_entry)).as_ref()
                        };
                    }

                    // Check `Dynamic` parameters for functions with parameters
                    let max_dynamic_count = usize::min(num_args, MAX_DYNAMIC_PARAMETERS);

                    if allow_dynamic && max_bitmask == 0 && num_args > 0 {
                        let has_dynamic = self
                            .global_modules
                            .iter()
                            .any(|m| m.may_contain_dynamic_fn(hash_base));

                        let has_dynamic = has_dynamic
                            || _global
                                .lib
                                .iter()
                                .any(|m| m.may_contain_dynamic_fn(hash_base));

                        let has_dynamic = has_dynamic
                            || _global.may_contain_dynamic_fn(hash_base)
                            || self
                                .global_sub_modules
                                .values()
                                .any(|m| m.may_contain_dynamic_fn(hash_base));

                        // Set maximum bitmask when there are dynamic versions of the function
                        if has_dynamic {
                            max_bitmask = 1usize << max_dynamic_count;
                        }
                    }

                    if wide && max_bitmask > 0 {
                        wide = false;
                        hash = calc_fn_hash_full(
                            hash_base,
                            std::iter::repeat_n(TypeId::of::<Dynamic>(), num_args),
                        );
                        continue;
                    }

                    // Stop when all permutations are exhausted
                    if bitmask >= max_bitmask {
                        if num_args != 2 {
                            return None;
                        }

                        // Try to find a built-in version
                        let builtin =
                            args.and_then(|args| match op_token {
                                None => None,
                                Some(token) if token.is_op_assignment() => {
                                    let (first_arg, rest_args) = args.split_first().unwrap();

                                    get_builtin_op_assignment_fn(token, first_arg, rest_args[0])
                                        .map(|(f, has_context)| FnResolutionCacheEntry {
                                            func: RawrFunc::Method {
                                                func: Shared::new(f),
                                                has_context,
                                                is_pure: false,
                                                is_volatile: false,
                                            },
                                            source: None,
                                        })
                                }
                                Some(token) => get_builtin_binary_op_fn(token, args[0], args[1])
                                    .map(|(f, has_context)| FnResolutionCacheEntry {
                                        func: RawrFunc::Method {
                                            func: Shared::new(f),
                                            has_context,
                                            is_pure: true,
                                            is_volatile: false,
                                        },
                                        source: None,
                                    }),
                            });

                        return if cache.bloom_filter.is_absent_and_set(hash) {
                            // Do not cache "one-hit wonders"
                            *local_entry = builtin;
                            local_entry.as_ref()
                        } else {
                            // Cache entry
                            entry.insert(builtin).as_ref()
                        };
                    }

                    // Try all permutations with `Dynamic` wildcards
                    hash = calc_fn_hash_full(
                        hash_base,
                        args.as_ref().unwrap().iter().enumerate().map(|(i, a)| {
                            if i < max_dynamic_count
                                && bitmask & (1usize << (max_dynamic_count - i - 1)) != 0
                            {
                                // Replace with `Dynamic`
                                TypeId::of::<Dynamic>()
                            } else {
                                a.type_id()
                            }
                        }),
                    );

                    bitmask += 1;
                }
            }
        }
    }

    /// # Main Entry-Point (Native by Name)
    ///
    /// Call a native Rust function registered with the [`Engine`] by name.
    ///
    /// # WARNING
    ///
    /// Function call arguments may be _consumed_ when the function requires them to be passed by value.
    /// All function arguments not in the first position are always passed by value and thus consumed.
    ///
    /// **DO NOT** reuse the argument values except for the first `&mut` argument - all others are silently replaced by `()`!
    pub(crate) fn exec_native_fn_call(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        name: &str,
        op_token: Option<&Token>,
        hash: u64,
        site: Option<&Site>,
        args: &mut FnCallArgs,
        is_ref_mut: bool,
        by_value: bool,
        non_volatile_only: bool,
        pos: Position,
    ) -> RawrResultOf<(Dynamic, bool)> {
        self.track_operation(global, pos)?;

        // What the call's site resolved to for arguments of these types in
        // this generation, or the evaluation's cache.
        let local_entry = &mut None;
        let kept;
        let func = match site {
            Some(site) => {
                let types = args
                    .iter()
                    .map(|arg| arg.type_id())
                    .collect::<FnArgsVec<_>>();
                let seen = site::Seen {
                    engine: self,
                    lib: &global.lib,
                    imports: global.num_imports(),
                };
                kept = match site.native(seen, &types) {
                    Some(entry) => entry,
                    None => {
                        let a = Some(&mut *args);
                        let resolved = self
                            .resolve_fn(global, caches, local_entry, op_token, hash, a, true)
                            .cloned();
                        site.keep_native(seen, types, resolved.clone());
                        resolved.map(std::borrow::Cow::Owned)
                    }
                };
                kept.as_deref()
            }
            None => {
                let a = Some(&mut *args);
                kept = self
                    .resolve_fn(global, caches, local_entry, op_token, hash, a, true)
                    .cloned()
                    .map(std::borrow::Cow::Owned);
                kept.as_deref()
            }
        };

        if let Some(entry) = func {
            return self.call_native(
                global,
                caches,
                name,
                entry,
                args,
                is_ref_mut,
                by_value,
                non_volatile_only,
                pos,
            );
        }

        // Error handling

        match name {
            // index getter function not found?
            crate::engine::FN_IDX_GET => {
                assert_eq!(
                    args.len(),
                    2,
                    "an index getter takes the target and the index"
                );

                let t0 = self.map_type_name(args[0].type_name());
                let t1 = self.map_type_name(args[1].type_name());

                Err(ERR::ErrorIndexingType(format!("{t0} [{t1}]"), pos).into())
            }

            // index setter function not found?
            crate::engine::FN_IDX_SET => {
                assert_eq!(
                    args.len(),
                    3,
                    "an index setter takes the target, the index and the value"
                );

                let t0 = self.map_type_name(args[0].type_name());
                let t1 = self.map_type_name(args[1].type_name());
                let t2 = self.map_type_name(args[2].type_name());

                Err(ERR::ErrorIndexingType(format!("{t0} [{t1}] = {t2}"), pos).into())
            }

            // Getter function not found?
            _ if name.starts_with(crate::engine::FN_GET) => {
                assert_eq!(args.len(), 1, "a property getter takes the target");

                let prop = &name[crate::engine::FN_GET.len()..];
                let t0 = self.map_type_name(args[0].type_name());

                Err(ERR::ErrorDotExpr(
                    format!(
                        "Unknown property '{prop}' - a getter is not registered for type '{t0}'"
                    ),
                    pos,
                )
                .into())
            }

            // Setter function not found?
            _ if name.starts_with(crate::engine::FN_SET) => {
                assert_eq!(
                    args.len(),
                    2,
                    "a property setter takes the target and the value"
                );

                let prop = &name[crate::engine::FN_SET.len()..];
                let t0 = self.map_type_name(args[0].type_name());
                let t1 = self.map_type_name(args[1].type_name());

                Err(ERR::ErrorDotExpr(
                    format!(
                        "No writable property '{prop}' - a setter is not registered for type '{t0}' to handle '{t1}'"
                    ),
                    pos,
                )
                .into())
            }

            // Raise error
            _ => {
                Err(ERR::ErrorFunctionNotFound(self.gen_fn_call_signature(name, args), pos).into())
            }
        }
    }

    /// Call `entry`, a native function a call resolved to, with `args`,
    /// its first argument passed by reference when `is_ref_mut`. Gives
    /// the value and whether the function is a method. `caches` are a
    /// debugger's, which is told the call's end.
    pub(crate) fn call_native(
        &self,
        global: &mut GlobalRuntimeState,
        #[cfg_attr(not(feature = "debugging"), allow(unused_variables))] caches: &mut Caches,
        name: &str,
        entry: &FnResolutionCacheEntry,
        args: &mut FnCallArgs,
        is_ref_mut: bool,
        by_value: bool,
        non_volatile_only: bool,
        pos: Position,
    ) -> RawrResultOf<(Dynamic, bool)> {
        let FnResolutionCacheEntry { func, source } = entry;
        assert!(func.is_native(), "the caller resolved a native function");

        if non_volatile_only && func.is_volatile() {
            let gen_fn_call_signature = self.gen_fn_call_signature(name, args);
            return Err(ERR::ErrorFunctionNotFound(gen_fn_call_signature, pos).into());
        }

        let is_method = func.is_method();

        // Push a new call stack frame
        #[cfg(feature = "debugging")]
        let orig_call_stack_len = global.debugger.call_stack().len();

        let mut copy = Dynamic::UNIT;
        let backup = &mut ArgBackup::new();

        // Calling non-method function but the first argument is a reference?
        // In a function-call syntax call, `by_value`, a constant first
        // argument is lent to a pure method and copied for any other.
        let swap = is_ref_mut
            && !args.is_empty()
            && (!is_method || (by_value && !func.is_pure() && args[0].is_read_only()));

        if swap {
            // Clone the first argument
            backup.change_first_arg_to_copy(args, &mut copy);
        }

        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            let source = source.clone().or_else(|| global.source.clone());

            // Its name and position only: the arguments are the
            // call's while it runs (#513).
            let holds_first = is_ref_mut && !swap && !args.is_empty();
            global.debugger_mut().push_call_stack_frame(
                self.get_interned_string(name),
                source,
                pos,
                holds_first,
            );
        }

        // Run external function
        let context = func
            .has_context()
            .then(|| (self, name, source.as_deref(), &*global, pos).into());

        // The first argument comes back when the call ends, and also
        // when native code panics, so the panic unwinds and is reported
        // instead of aborting the process in `ArgBackup`'s drop.
        let mut _result = {
            defer! { args = (args) if swap => move |a| backup.restore_first_arg(a) }
            match func {
                f if !f.is_pure() && args.first().is_some_and(|v| v.is_read_only()) => {
                    Err(ERR::ErrorNonPureMethodCallOnConstant(name.to_string(), pos).into())
                }
                RawrFunc::Plugin { func } => func.call(context, args),
                RawrFunc::Pure { func, .. } | RawrFunc::Method { func, .. } => func(context, args),
                _ => unreachable!("non-native function"),
            }
        }
        .and_then(|r| self.check_data_size(r, pos))
        .map_err(|err| err.fill_position(pos));

        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            use crate::eval::{DebuggerEvent, DebuggerStatus};

            let trigger = match global.debugger().status {
                DebuggerStatus::FunctionExit(n) => n >= global.level,
                DebuggerStatus::Next(.., true) => true,
                _ => false,
            };
            if trigger {
                let scope = &mut Scope::new();
                let node = crate::ast::Stmt::Noop(pos);
                let node = (&node).into();
                let event = match _result {
                    Ok(ref r) => DebuggerEvent::FunctionExitWithValue(r),
                    Err(ref err) => DebuggerEvent::FunctionExitWithError(err),
                };

                match self.dbg_raw(global, caches, scope, None, node, event) {
                    Ok(..) => (),
                    Err(err) => _result = Err(err),
                }
            }

            // Pop the call stack
            global.debugger_mut().rewind_call_stack(orig_call_stack_len);
        }

        let result = _result?;

        // Check the data size of any `&mut` object, which may be changed.
        if is_ref_mut && !args.is_empty() {
            self.check_data_size(&*args[0], pos)?;
        }

        Ok((result, is_method))
    }

    /// The names that exist only as syntax, which no dispatch reaches.
    ///
    /// `None` means the name is not one of these and should be dispatched
    /// normally. `Some` is the error for reaching one by dispatch.
    ///
    /// Shared with [`NativeCallContext::call_fn_raw`], which reaches names it
    /// decided were native-only without going through [`Self::exec_fn_call`] at
    /// all, as the bytecode VM's calls do.
    pub(crate) fn exec_syntactic_fn_call(
        &self,
        fn_name: &str,
        args: &FnCallArgs,
        pos: Position,
    ) -> Option<RawrResult> {
        matches!(fn_name, KEYWORD_FN_PTR_CALL | KEYWORD_FN_PTR_CURRY).then(|| {
            Err(ERR::ErrorFunctionNotFound(self.gen_fn_call_signature(fn_name, args), pos).into())
        })
    }

    /// # Main Entry-Point (By Name)
    ///
    /// Perform an actual function call, native Rust or scripted, by name, taking care of special functions.
    ///
    /// # WARNING
    ///
    /// Function call arguments may be _consumed_ when the function requires them to be passed by value.
    /// All function arguments not in the first position are always passed by value and thus consumed.
    ///
    /// **DO NOT** reuse the argument values except for the first `&mut` argument - all others are silently replaced by `()`!
    pub(crate) fn exec_fn_call(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        mut _scope: Option<&mut Scope>,
        fn_name: &str,
        op_token: Option<&Token>,
        hashes: FnCallHashes,
        site: Option<&Site>,
        args: &mut FnCallArgs,
        is_ref_mut: bool,
        _is_method_call: bool,
        pos: Position,
    ) -> RawrResultOf<(Dynamic, bool)> {
        // These may be redirected from method style calls.
        if hashes.is_native_only()
            && let Some(result) = self.exec_syntactic_fn_call(fn_name, args, pos)
        {
            return result.map(|value| (value, false));
        }

        // Check for data race.
        ensure_no_data_race(fn_name, args, is_ref_mut)?;

        defer! { let orig_level = global.level; global.level += 1 }

        // Script-defined function call?
        if !hashes.is_native_only() {
            let hash = hashes.script();
            // A method call resolves by its receiver's type.
            let receiver = (_is_method_call && !args.is_empty()).then(|| args[0].type_id());
            let seen = site::Seen {
                engine: self,
                lib: &global.lib,
                imports: global.num_imports(),
            };
            let resolved = match site.and_then(|site| site.script(seen, receiver)) {
                Some(entry) => entry,
                None => {
                    let local_entry = &mut None;
                    let mut resolved = None;

                    if _is_method_call && !args.is_empty() {
                        let typed_hash = crate::calc_typed_method_hash(
                            hash,
                            self.map_type_name(args[0].type_name()),
                        );
                        resolved = self.resolve_fn(
                            global,
                            caches,
                            local_entry,
                            None,
                            typed_hash,
                            None,
                            false,
                        );
                    }

                    if resolved.is_none() {
                        resolved =
                            self.resolve_fn(global, caches, local_entry, None, hash, None, false);
                    }
                    let resolved = resolved.cloned();
                    let kept = resolved.clone().map(std::borrow::Cow::Owned);
                    if let Some(site) = site {
                        let seen = site::Seen {
                            engine: self,
                            lib: &global.lib,
                            imports: global.num_imports(),
                        };
                        site.keep_script(seen, receiver, resolved);
                    }
                    kept
                }
            };

            if let Some(entry) = resolved {
                return if _is_method_call {
                    // Method call of script function - map first argument to `this`
                    let (first_arg, args) = args.split_first_mut().unwrap();
                    let this_ptr = Some(&mut **first_arg);
                    self.enter_script(global, caches, _scope, &entry, this_ptr, args, pos)
                } else {
                    // Normal call of script function
                    let mut copy = Dynamic::UNIT;
                    let backup = &mut ArgBackup::new();

                    // The first argument is a reference?
                    let swap = is_ref_mut && !args.is_empty();

                    if swap {
                        backup.change_first_arg_to_copy(args, &mut copy);
                    }

                    defer! { args = (args) if swap => move |a| backup.restore_first_arg(a) }

                    self.enter_script(global, caches, _scope, &entry, None, args, pos)
                }
                .map(|r| (r, false));
            }
        }

        // Native function call
        let hash = hashes.native();

        let result = self.exec_native_fn_call(
            global,
            caches,
            fn_name,
            op_token,
            hash,
            site,
            args,
            is_ref_mut,
            !_is_method_call,
            false,
            pos,
        );

        #[cfg(feature = "internals")]
        if result.is_err()
            && let Some(ref callback) = self.missing_function
        {
            let mut empty_scope;
            let scope = match _scope {
                Some(ref mut s) => &mut **s,
                None => {
                    empty_scope = Scope::new();
                    &mut empty_scope
                }
            };
            let context = EvalContext::new(self, global, caches, scope, None);
            match callback(fn_name, args, _is_method_call, context) {
                Ok(Some(value)) => return Ok((value, false)),
                Ok(None) => {}
                Err(err) => return Err(err),
            }
        }

        result
    }

    /// The script function `site` resolved to where `global` runs, for a
    /// method call's receiver of type `receiver`: `None` when the site has
    /// not resolved one there, or names none.
    pub(crate) fn resolved_script<'s>(
        &self,
        global: &GlobalRuntimeState,
        site: &'s Site,
        receiver: Option<std::any::TypeId>,
    ) -> Option<std::borrow::Cow<'s, FnResolutionCacheEntry>> {
        let seen = site::Seen {
            engine: self,
            lib: &global.lib,
            imports: global.num_imports(),
        };
        site.script(seen, receiver).flatten()
    }

    /// The native function `site` settled on where `global` runs, for
    /// `args` of these types, when a call with `hashes` reaches it: no
    /// script function of its name for a receiver of type `receiver`.
    pub(crate) fn settled_native<'s>(
        &self,
        global: &GlobalRuntimeState,
        site: &'s Site,
        hashes: FnCallHashes,
        receiver: Option<std::any::TypeId>,
        args: &FnCallArgs,
    ) -> Option<&'s FnResolutionCacheEntry> {
        let seen = site::Seen {
            engine: self,
            lib: &global.lib,
            imports: global.num_imports(),
        };
        let types = args.iter().map(|arg| arg.type_id());
        site.settled_native(seen, !hashes.is_native_only(), receiver, types)
    }

    /// Call the script function `entry` with `args`, `this_ptr` bound for
    /// a method: one level deeper, with `entry`'s source, in `scope` or a
    /// scope an ended call left. Each argument is taken.
    pub(crate) fn enter_script(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: Option<&mut Scope>,
        entry: &FnResolutionCacheEntry,
        this_ptr: Option<&mut Dynamic>,
        args: &mut FnCallArgs,
        pos: Position,
    ) -> RawrResult {
        let FnResolutionCacheEntry { func, source } = entry;
        let RawrFunc::Script { fn_def, env } = func else {
            unreachable!("Script function expected");
        };
        if fn_def.body.is_empty() {
            return Ok(Dynamic::UNIT);
        }
        #[cfg(feature = "debugging")]
        let debugging = self.is_debugger_registered();
        #[cfg(not(feature = "debugging"))]
        let debugging = false;
        if scope.is_none() && env.is_none() && fn_def.machine.is_none() && !debugging {
            return self.call_plain(global, caches, fn_def, source.as_ref(), this_ptr, args, pos);
        }

        let orig_source = mem::replace(&mut global.source, source.clone());
        defer! { global => move |g| g.source = orig_source }

        let Some(scope) = scope else {
            let mut kept = caches.take_scope();
            let result = self.call_script_fn(
                global,
                caches,
                &mut kept,
                this_ptr,
                env.as_deref(),
                fn_def,
                args,
                true,
                pos,
            );
            caches.keep_scope(kept);
            return result;
        };
        self.call_script_fn(
            global,
            caches,
            scope,
            this_ptr,
            env.as_deref(),
            fn_def,
            args,
            true,
            pos,
        )
    }

    /// Evaluate an argument.
    #[inline]
    pub(crate) fn get_arg_value(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        arg_expr: &Expr,
    ) -> RawrResultOf<(Dynamic, Position)> {
        // Literal values
        if let Some(value) = arg_expr.get_literal_value(Some(global)) {
            self.track_operation(global, arg_expr.start_position())?;

            #[cfg(feature = "debugging")]
            self.dbg(global, caches, scope, this_ptr, arg_expr)?;

            return Ok((value, arg_expr.start_position()));
        }

        // Do not match function exit for arguments
        #[cfg(feature = "debugging")]
        let reset = global.debugger.clear_status_if(|status| {
            matches!(status, crate::eval::DebuggerStatus::FunctionExit(..))
        });
        #[cfg(feature = "debugging")]
        defer! { global if Some(reset) => move |g| g.debugger_mut().reset_status(reset) }

        self.eval_expr(global, caches, scope, this_ptr, arg_expr)
            .map(|r| (r, arg_expr.start_position()))
    }

    /// Call a dot method.
    pub(crate) fn make_method_call(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        fn_name: &str,
        mut hash: FnCallHashes,
        site: Option<&Site>,
        target: &mut crate::eval::Target,
        call_args: &mut [Dynamic],
        first_arg_pos: Position,
        pos: Position,
    ) -> RawrResultOf<(Dynamic, bool)> {
        let named = hash;
        let (result, updated) = match fn_name {
            // Handle fn_ptr.call(...)
            KEYWORD_FN_PTR_CALL if target.as_ref().is_fnptr() => {
                let fn_ptr = target.as_ref().read_lock::<FnPtr>().unwrap();
                let mut curry = fn_ptr.curry().iter().cloned().collect::<FnArgsVec<_>>();

                // Arguments are passed as-is, adding the curried arguments
                let mut args = curry
                    .iter_mut()
                    .chain(call_args.iter_mut())
                    .collect::<FnArgsVec<_>>();

                match fn_ptr.typ {
                    // Linked to scripted function - short-circuit
                    FnPtrType::Script(ref fn_def) if fn_def.params.len() == args.len() => {
                        let fn_ptr = target.as_ref().read_lock::<FnPtr>().unwrap();

                        let scope = &mut Scope::new();
                        let env = fn_ptr.env.as_ref().map(<_>::as_ref);

                        defer! { let orig_level = global.level; global.level += 1 }

                        self.call_script_fn(
                            global, caches, scope, None, env, fn_def, &mut args, true, pos,
                        )
                        .map(|v| (v, false))
                    }
                    // Native function - short-circuit
                    FnPtrType::Native(ref func) => {
                        defer! { let orig_level = global.level; global.level += 1 }

                        let context = (self, fn_name, None, &*global, pos).into();

                        func(context, &mut args)
                            .and_then(|r| self.check_data_size(r, pos))
                            .map(|v| (v, false))
                            .map_err(|err| err.fill_position(pos))
                    }
                    // Normal call
                    _ => {
                        let fn_name = fn_ptr.fn_name();

                        let _is_anon = false;
                        let _is_anon = fn_ptr.is_anonymous();

                        // Recalculate hashes
                        let new_hash = if !_is_anon && !is_valid_function_name(fn_name) {
                            FnCallHashes::from_native_only(calc_fn_hash(None, fn_name, args.len()))
                        } else {
                            FnCallHashes::from_hash(calc_fn_hash(None, fn_name, args.len()))
                        };

                        // Map it to name(args) in function-call style
                        self.exec_fn_call(
                            global, caches, None, fn_name, None, new_hash, None, &mut args, false,
                            false, pos,
                        )
                    }
                }
            }

            // Handle obj.call(fn_ptr, ...)
            KEYWORD_FN_PTR_CALL => {
                if call_args.is_empty() {
                    return Err(self.make_type_mismatch_err::<FnPtr>(
                        self.map_type_name(target.as_ref().type_name()),
                        pos,
                    ));
                }

                // FnPtr call on object
                let fn_ptr = call_args[0]
                    .take()
                    .try_cast_result::<FnPtr>()
                    .map_err(|v| {
                        self.make_type_mismatch_err::<FnPtr>(
                            self.map_type_name(v.type_name()),
                            first_arg_pos,
                        )
                    })?;

                let _is_anon = false;
                let _is_anon = fn_ptr.is_anonymous();

                let FnPtr {
                    name,
                    curry,
                    env,
                    typ,
                } = fn_ptr;

                // Adding the curried arguments and the remaining arguments
                let mut curry = curry.into_iter().collect::<FnArgsVec<_>>();
                let args = &mut FnArgsVec::with_capacity(curry.len() + call_args.len());
                args.extend(curry.iter_mut());
                args.extend(call_args.iter_mut().skip(1));

                match typ {
                    // Linked to scripted function - short-circuit
                    FnPtrType::Script(fn_def) if fn_def.params.len() == args.len() => {
                        // Check for data race.
                        ensure_no_data_race(&fn_def.name, args, false)?;

                        let scope = &mut Scope::new();
                        let this_ptr = Some(target.as_mut());
                        let env = env.as_deref();

                        defer! { let orig_level = global.level; global.level += 1 }

                        self.call_script_fn(
                            global, caches, scope, this_ptr, env, &fn_def, args, true, pos,
                        )
                        .map(|v| (v, false))
                    }
                    // Native function - short-circuit
                    FnPtrType::Native(ref func) => {
                        defer! { let orig_level = global.level; global.level += 1 }

                        let context = (self, fn_name, None, &*global, pos).into();

                        // Add the first argument with the object pointer
                        args.insert(0, target.as_mut());

                        func(context, args)
                            .and_then(|r| self.check_data_size(r, pos))
                            .map(|v| (v, false))
                            .map_err(|err| err.fill_position(pos))
                    }
                    // Normal call
                    _ => {
                        let is_ref_mut = target.is_ref();

                        // Add the first argument with the object pointer
                        args.insert(0, target.as_mut());

                        // Recalculate hash
                        let num_args = args.len();

                        let new_hash = if !_is_anon && !is_valid_function_name(&name) {
                            FnCallHashes::from_native_only(calc_fn_hash(None, &name, num_args))
                        } else {
                            {
                                FnCallHashes::from_script_and_native(
                                    calc_fn_hash(None, &name, num_args - 1),
                                    calc_fn_hash(None, &name, num_args),
                                )
                            }
                        };

                        // Map it to name(args) in function-call style
                        self.exec_fn_call(
                            global, caches, None, &name, None, new_hash, None, args, is_ref_mut,
                            true, pos,
                        )
                    }
                }
            }

            _ => {
                let mut fn_name = fn_name;
                let _redirected;
                let mut _linked = None;
                let mut _arg_values;
                let mut call_args = call_args;

                // Check if it is a map method call in OOP style
                if let Ok(map) = target.as_ref().as_map_ref()
                    && let Some(val) = map.get(fn_name)
                    && let Some(fn_ptr) = val.read_lock::<FnPtr>()
                {
                    // Remap the function name
                    _redirected = fn_ptr.fn_name_raw().clone();
                    fn_name = &_redirected;
                    // Add curried arguments
                    if fn_ptr.is_curried() {
                        _arg_values = fn_ptr
                            .curry()
                            .iter()
                            .cloned()
                            .chain(call_args.iter_mut().map(mem::take))
                            .collect::<FnArgsVec<_>>();
                        call_args = &mut _arg_values;
                    }

                    match fn_ptr.typ {
                        // Linked to scripted function
                        FnPtrType::Script(ref fn_def) if fn_def.params.len() == call_args.len() => {
                            _linked = Some((Some(fn_def.clone()), None, fn_ptr.env.clone()))
                        }
                        FnPtrType::Native(ref func) => {
                            _linked = Some((None, Some(func.clone()), fn_ptr.env.clone()))
                        }
                        _ => {
                            let _is_anon = false;
                            let _is_anon = fn_ptr.is_anonymous();

                            // Recalculate the hash based on the new function name and new arguments
                            let num_args = call_args.len() + 1;

                            hash = if !_is_anon && !is_valid_function_name(fn_name) {
                                FnCallHashes::from_native_only(calc_fn_hash(
                                    None, fn_name, num_args,
                                ))
                            } else {
                                {
                                    FnCallHashes::from_script_and_native(
                                        calc_fn_hash(None, fn_name, num_args - 1),
                                        calc_fn_hash(None, fn_name, num_args),
                                    )
                                }
                            };
                        }
                    }
                }

                match _linked {
                    // Linked to scripted function - short-circuit
                    Some((Some(fn_def), None, env)) => {
                        let scope = &mut Scope::new();
                        let env = env.as_deref();
                        let this_ptr = Some(target.as_mut());
                        let args = &mut call_args.iter_mut().collect::<FnArgsVec<_>>();

                        defer! { let orig_level = global.level; global.level += 1 }

                        self.call_script_fn(
                            global, caches, scope, this_ptr, env, &fn_def, args, true, pos,
                        )
                        .map(|v| (v, false))
                    }
                    // Native function - short-circuit
                    Some((None, Some(func), ..)) => {
                        // Attached object pointer in front of the arguments
                        let args = &mut std::iter::once(target.as_mut())
                            .chain(call_args.iter_mut())
                            .collect::<FnArgsVec<_>>();

                        defer! { let orig_level = global.level; global.level += 1 }

                        let context = (self, fn_name, None, &*global, pos).into();

                        func(context, args)
                            .and_then(|r| self.check_data_size(r, pos))
                            .map(|v| (v, false))
                            .map_err(|err| err.fill_position(pos))
                    }
                    // Normal call
                    None => {
                        let is_ref_mut = target.is_ref();

                        // Attached object pointer in front of the arguments
                        let args = &mut std::iter::once(target.as_mut())
                            .chain(call_args.iter_mut())
                            .collect::<FnArgsVec<_>>();

                        // A function a map's `Fn` names is another than the call's.
                        let site = site.filter(|_| hash == named);
                        self.exec_fn_call(
                            global, caches, None, fn_name, None, hash, site, args, is_ref_mut,
                            true, pos,
                        )
                    }
                    _ => unreachable!(),
                }
            }
        }?;

        // Propagate the changed value back to the source if necessary
        if updated {
            target.propagate_changed_value(pos)?;
        }

        Ok((result, updated))
    }

    /// Call a function in normal function-call style.
    pub(crate) fn make_function_call(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        fn_name: &str,
        op_token: Option<&Token>,
        first_arg: Option<&Expr>,
        args_expr: &[Expr],
        hashes: FnCallHashes,
        site: Option<&Site>,
        capture_scope: bool,
        pos: Position,
    ) -> RawrResult {
        let named = hashes;
        let mut first_arg = first_arg;
        let mut args_expr = args_expr;
        let mut num_args = usize::from(first_arg.is_some()) + args_expr.len();
        let mut curry = FnArgsVec::new();
        let mut fn_name = fn_name;
        let mut hashes = hashes;
        let redirected; // Handle call() - Redirect function call

        match fn_name {
            _ if op_token.is_some() => (),

            // Handle call(fn_ptr, ...)
            KEYWORD_FN_PTR_CALL if num_args >= 1 => {
                let arg = first_arg.unwrap();
                let (first_arg_value, first_arg_pos) =
                    self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), arg)?;

                let fn_ptr = first_arg_value.try_cast_result::<FnPtr>().map_err(|v| {
                    self.make_type_mismatch_err::<FnPtr>(
                        self.map_type_name(v.type_name()),
                        first_arg_pos,
                    )
                })?;

                let _is_anon = false;
                let _is_anon = fn_ptr.is_anonymous();

                let FnPtr {
                    name,
                    curry: extra_curry,
                    env,
                    typ,
                } = fn_ptr;

                curry.extend(extra_curry);

                match typ {
                    // Linked to scripted function - short-circuit
                    FnPtrType::Script(fn_def)
                        if fn_def.params.len() == curry.len() + args_expr.len() =>
                    {
                        // Evaluate arguments
                        let mut arg_values =
                            FnArgsVec::with_capacity(curry.len() + args_expr.len());
                        arg_values.extend(curry);
                        for expr in args_expr {
                            let this_ptr = this_ptr.as_deref_mut();
                            let (value, _) =
                                self.get_arg_value(global, caches, scope, this_ptr, expr)?;
                            arg_values.push(value);
                        }
                        let args = &mut arg_values.iter_mut().collect::<FnArgsVec<_>>();
                        #[cfg(feature = "debugging")]
                        self.lend_bindings(
                            global,
                            Some(std::ptr::NonNull::from(&mut *scope)),
                            this_ptr.as_deref_mut().map(std::ptr::NonNull::from),
                            None,
                        );
                        let scope = &mut Scope::new();
                        let env = env.as_deref();

                        defer! { let orig_level = global.level; global.level += 1 }

                        let result = self.call_script_fn(
                            global, caches, scope, None, env, &fn_def, args, true, pos,
                        );
                        #[cfg(feature = "debugging")]
                        self.unlend_bindings(global);
                        return result;
                    }
                    // Native function - short-circuit
                    FnPtrType::Native(ref func) => {
                        // Evaluate arguments
                        let mut arg_values =
                            FnArgsVec::with_capacity(curry.len() + args_expr.len());
                        arg_values.extend(curry);
                        for expr in args_expr {
                            let this_ptr = this_ptr.as_deref_mut();
                            let (value, _) =
                                self.get_arg_value(global, caches, scope, this_ptr, expr)?;
                            arg_values.push(value);
                        }
                        let args = &mut arg_values.iter_mut().collect::<FnArgsVec<_>>();

                        defer! { let orig_level = global.level; global.level += 1 }

                        let context = (self, fn_name, None, &*global, pos).into();

                        return func(context, args)
                            .and_then(|r| self.check_data_size(r, pos))
                            .map_err(|err| err.fill_position(pos));
                    }
                    // Normal function call
                    _ => (),
                }

                // Redirect function name
                redirected = name;
                fn_name = &redirected;

                // Shift the arguments
                first_arg = args_expr.first();
                if !args_expr.is_empty() {
                    args_expr = &args_expr[1..];
                }
                num_args -= 1;

                // Recalculate hash
                let args_len = num_args + curry.len();

                hashes = if !_is_anon && !is_valid_function_name(fn_name) {
                    FnCallHashes::from_native_only(calc_fn_hash(None, fn_name, args_len))
                } else {
                    FnCallHashes::from_hash(calc_fn_hash(None, fn_name, args_len))
                };
            }

            // Handle curry(x, ...)
            KEYWORD_FN_PTR_CURRY if num_args > 1 => {
                let first = first_arg.unwrap();
                let (first_arg_value, first_arg_pos) =
                    self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), first)?;

                let mut fn_ptr = first_arg_value.try_cast_result::<FnPtr>().map_err(|v| {
                    self.make_type_mismatch_err::<FnPtr>(
                        self.map_type_name(v.type_name()),
                        first_arg_pos,
                    )
                })?;

                // Append the new curried arguments to the existing list.
                for expr in args_expr {
                    let (value, ..) =
                        self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                    fn_ptr.add_curry(value);
                }

                return Ok(fn_ptr.into());
            }

            // Handle __rawr_lend(x): the local's shared handle.
            crate::engine::KEYWORD_LEND if num_args == 1 => {
                return self.lend(global, caches, scope, this_ptr, first_arg.unwrap());
            }

            // Handle __rawr_pass(p) read as a value: a copy, as any read.
            crate::engine::KEYWORD_PASS if num_args == 1 => {
                let arg = first_arg.unwrap();
                let (value, ..) = self.get_arg_value(global, caches, scope, this_ptr, arg)?;
                return Ok(value.flatten());
            }

            // Handle __rawr_drop(value): the value drops at once.
            crate::engine::KEYWORD_DROP if num_args == 1 => {
                let arg = first_arg.unwrap();
                drop(self.get_arg_value(global, caches, scope, this_ptr, arg)?);
                return Ok(Dynamic::UNIT);
            }

            // Handle __rawr_copy_closure(c, "n", ..): a copy of the closure
            // whose named captures are cells of their own.
            crate::engine::KEYWORD_COPY_CLOSURE if num_args >= 1 => {
                let arg = first_arg.unwrap();
                let (value, pos) =
                    self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), arg)?;
                let mut names = Vec::with_capacity(args_expr.len());
                for expr in args_expr {
                    let (name, pos) =
                        self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                    names.push(
                        name.into_immutable_string().map_err(|typ| {
                            self.make_type_mismatch_err::<ImmutableString>(typ, pos)
                        })?,
                    );
                }
                let mut pointer = value.try_cast_result::<crate::FnPtr>().map_err(|value| {
                    self.make_type_mismatch_err::<crate::FnPtr>(value.type_name(), pos)
                })?;
                if let crate::types::fn_ptr::FnPtrType::Script(definition) = &pointer.typ {
                    let definition = definition.clone();
                    for (capture, parameter) in
                        pointer.curry.iter_mut().zip(definition.params.iter())
                    {
                        if names.iter().any(|name| name == parameter) {
                            *capture = capture.flatten_clone().into_shared();
                        }
                    }
                }
                return Ok(pointer.into());
            }

            // Handle __rawr_move(x): the local's value, leaving `()` in it.
            // A shared local (one a closure captured) gives its value up for
            // every holder, so the value drops with its new owner.
            crate::engine::KEYWORD_MOVE if num_args == 1 => {
                let arg = first_arg.unwrap();
                // An owned `self` moves out of the method's receiver.
                if let (Expr::ThisPtr(..), Some(this)) = (arg, this_ptr.as_deref_mut()) {
                    let mut value = std::mem::take(this);
                    value.set_access_mode(crate::types::dynamic::AccessMode::ReadWrite);
                    return Ok(value.flatten());
                }
                // A part of a local below literal slots (`r[1]`, `s[0][2]`)
                // moves out of it, leaving `()` there.
                if matches!(arg, Expr::Index(..))
                    && let Some(value) = Self::move_part(scope, this_ptr.as_deref_mut(), arg)
                {
                    return Ok(value.flatten());
                }
                if !matches!(arg, Expr::Variable(..)) {
                    let (value, ..) = self.get_arg_value(global, caches, scope, this_ptr, arg)?;
                    return Ok(value.flatten());
                }
                let mut value = match self.search_namespace(global, caches, scope, this_ptr, arg)? {
                    crate::eval::Target::RefMut(slot) => std::mem::take(slot),
                    crate::eval::Target::SharedValue { mut guard, .. } => {
                        std::mem::take(&mut *guard)
                    }
                    target => target.take_or_clone(),
                };
                value.set_access_mode(crate::types::dynamic::AccessMode::ReadWrite);
                return Ok(value.flatten());
            }

            // Handle __rawr_clear(x, i, ..): `()` at the part of the local
            // the indices reach, through fields, payloads and elements.
            crate::engine::KEYWORD_CLEAR if num_args >= 1 => {
                let arg = first_arg.unwrap();
                let mut path = Vec::with_capacity(args_expr.len());
                for expr in args_expr {
                    let (value, pos) =
                        self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                    let index = value
                        .as_int()
                        .map_err(|typ| self.make_type_mismatch_err::<crate::INT>(typ, pos))?;
                    path.push(usize::try_from(index).unwrap_or(usize::MAX));
                }
                match arg {
                    // An owned `self`.
                    Expr::ThisPtr(..) => {
                        if let Some(this) = this_ptr {
                            clear_part(this, &path);
                        }
                    }
                    Expr::Variable(..) => {
                        match self.search_namespace(global, caches, scope, this_ptr, arg)? {
                            crate::eval::Target::RefMut(slot) => clear_part(slot, &path),
                            crate::eval::Target::SharedValue { mut guard, .. } => {
                                clear_part(&mut guard, &path);
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                return Ok(Dynamic::UNIT);
            }

            // Handle __rawr_locate(place, root): the place's path, `root`
            // then each index of the chain below the local, which is not
            // read.
            crate::engine::KEYWORD_LOCATE if num_args == 2 => {
                let place = first_arg.unwrap();
                let (root, _) = self.get_arg_value(
                    global,
                    caches,
                    scope,
                    this_ptr.as_deref_mut(),
                    &args_expr[0],
                )?;
                let mut steps = crate::FnArgsVec::new();
                if let Expr::Index(chain, ..) = place {
                    self.eval_dot_index_chain_arguments(
                        global, caches, scope, this_ptr, place, &chain.rhs, &mut steps,
                    )?;
                }
                return Self::locate(root, steps, pos);
            }

            // Handle __rawr_share(path): the local the path starts at made
            // shared where it is, as a closure's capture makes it, and its
            // shared handle, which reaches the same value.
            crate::engine::KEYWORD_SHARE if num_args == 1 => {
                let arg = first_arg.unwrap();
                let (path, pos) =
                    self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), arg)?;
                return Self::share_path(scope, this_ptr, &path, pos);
            }

            // Handle __rawr_ref(path): a `&mut` stored in a value (D1113),
            // the shared handle of the local the path starts at, then the
            // steps below it. A path through a stored `&mut` starts at its
            // handle already.
            crate::engine::KEYWORD_REF if num_args == 1 => {
                let arg = first_arg.unwrap();
                let (path, pos) =
                    self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), arg)?;
                return Self::reference_path(scope, this_ptr, path, pos);
            }

            _ => (),
        }

        // Normal function call - except for curry and call (handled above)
        // A place a closure reaches (`KEYWORD_HELD`), lent to the call.
        let mut loaned: Option<crate::eval::Target> = None;
        let mut arg_values = FnArgsVec::with_capacity(num_args);
        let mut args = FnArgsVec::with_capacity(num_args + curry.len());
        let mut is_ref_mut = false;

        // Capture parent scope?
        //
        // If so, do it separately because we cannot convert the first argument (if it is a simple
        // variable access) to &mut because `scope` is needed.
        if capture_scope && !scope.is_empty() {
            for expr in first_arg.iter().copied().chain(args_expr.iter()) {
                let (value, ..) =
                    self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                arg_values.push(value.flatten());
            }
            args.extend(curry.iter_mut());
            args.extend(arg_values.iter_mut());

            // Use parent scope, which the call extends.
            #[cfg(feature = "debugging")]
            self.lend_bindings(
                global,
                None,
                this_ptr.as_deref_mut().map(std::ptr::NonNull::from),
                None,
            );
            let scope = Some(scope);
            // A call `call` or `curry` redirected names another function.
            let site = site.filter(|_| hashes == named);

            let result = self
                .exec_fn_call(
                    global, caches, scope, fn_name, op_token, hashes, site, &mut args, is_ref_mut,
                    false, pos,
                )
                .map(|(v, ..)| v);
            #[cfg(feature = "debugging")]
            self.unlend_bindings(global);
            return result;
        }

        // Call with blank scope
        let has_non_shared_this_ptr = this_ptr.as_ref().is_some_and(|v| !v.is_shared());

        // What the call is lent of this caller, for a debugger (#540): its
        // scope and receiver, each taken after this caller's last use of
        // them before the call, and the place the call is given by
        // reference.
        #[cfg(feature = "debugging")]
        let mut lent: (
            Option<std::ptr::NonNull<Scope>>,
            Option<std::ptr::NonNull<Dynamic>>,
            Option<crate::eval::Held>,
        );

        // If the first argument is a variable, and there are no curried arguments,
        // convert to method-call style in order to leverage potential &mut first argument
        // and avoid cloning the value.
        match first_arg {
            Some(_first @ Expr::ThisPtr(pos)) if curry.is_empty() && has_non_shared_this_ptr => {
                // Turn it into a method call only if the object is not shared
                self.track_operation(global, *pos)?;

                #[cfg(feature = "debugging")]
                self.dbg(global, caches, scope, this_ptr.as_deref_mut(), _first)?;

                // func(x, ...) -> x.func(...)
                for expr in args_expr {
                    arg_values.push(self.call_arg(
                        global,
                        caches,
                        scope,
                        this_ptr.as_deref_mut(),
                        expr,
                    )?);
                }

                #[cfg(feature = "debugging")]
                {
                    lent = (
                        Some(std::ptr::NonNull::from(&mut *scope)),
                        None,
                        Some(crate::eval::Held::This),
                    );
                }

                is_ref_mut = true;
                args.push(this_ptr.as_deref_mut().unwrap());
            }
            Some(first @ Expr::Variable(.., pos)) if curry.is_empty() => {
                self.track_operation(global, *pos)?;

                #[cfg(feature = "debugging")]
                self.dbg(global, caches, scope, this_ptr.as_deref_mut(), first)?;

                // func(x, ...) -> x.func(...)
                for expr in args_expr {
                    arg_values.push(self.call_arg(
                        global,
                        caches,
                        scope,
                        this_ptr.as_deref_mut(),
                        expr,
                    )?);
                }

                // A constant is lent too: a call that would change it changes
                // a copy (`exec_native_fn_call`'s `by_value`).
                //
                // The search borrows the scope and receiver through the
                // pointers lent to the call, so they stay the most recent
                // borrows while it runs (#540).
                let scope_ptr = std::ptr::NonNull::from(&mut *scope);
                let this_lent = this_ptr.as_deref_mut().map(std::ptr::NonNull::from);
                // SAFETY: the pointers are this function's own borrows of
                // `scope` and `this_ptr`, which nothing else uses while the
                // target lives: it is dropped, with `args`, before
                // `end_loans` uses them again.
                let target = self.search_namespace(
                    global,
                    caches,
                    unsafe { &mut *scope_ptr.as_ptr() },
                    this_lent.map(|this| unsafe { &mut *this.as_ptr() }),
                    first,
                )?;
                #[cfg(feature = "debugging")]
                {
                    lent = (Some(scope_ptr), this_lent, None);
                }

                // A place a closure reaches through a shared handle is the
                // place itself, held locked for the call, not a copy.
                // A local a closure captured (shared) is lent locked for the
                // call too, not copied, when no closure is passed beside it
                // that could reach it while the call holds it (T178).
                if held_place(first, &target)
                    || matches!(target, crate::eval::Target::SharedValue { .. })
                        && !arg_values.iter().any(Dynamic::is_fnptr)
                {
                    is_ref_mut = true;
                    args.push(loaned.insert(target).as_mut());
                } else if target.is_shared() || target.is_temp_value() {
                    arg_values.insert(0, target.take_or_clone().flatten());
                } else {
                    // Turn it into a method call only if the object is not shared and not a simple value
                    is_ref_mut = true;
                    #[cfg(feature = "debugging")]
                    {
                        lent.2 = target.held_address().map(crate::eval::Held::Local);
                    }
                    let obj_ref = target.take_ref().unwrap();
                    args.push(obj_ref);
                }
            }
            _ => {
                // func(..., ...)
                for expr in first_arg.into_iter().chain(args_expr.iter()) {
                    arg_values.push(self.call_arg(
                        global,
                        caches,
                        scope,
                        this_ptr.as_deref_mut(),
                        expr,
                    )?);
                }
                args.extend(curry.iter_mut());
                #[cfg(feature = "debugging")]
                {
                    lent = (
                        Some(std::ptr::NonNull::from(&mut *scope)),
                        this_ptr.as_deref_mut().map(std::ptr::NonNull::from),
                        None,
                    );
                }
            }
        }

        args.extend(arg_values.iter_mut());

        #[cfg(feature = "debugging")]
        self.lend_bindings(global, lent.0, lent.1, lent.2);
        let site = site.filter(|_| hashes == named);
        let result = self
            .exec_fn_call(
                global, caches, None, fn_name, op_token, hashes, site, &mut args, is_ref_mut,
                false, pos,
            )
            .map(|(v, ..)| v);
        #[cfg(feature = "debugging")]
        self.unlend_bindings(global);
        drop(args);
        drop(loaned);
        Self::end_loans(scope, this_ptr, first_arg.into_iter().chain(args_expr));
        result
    }

    /// `__rawr_lend(x)` (`KEYWORD_LEND`): the local `x`, `this`, or a field
    /// below one (`x[0][1]`), made shared where it is, and its shared
    /// handle. A local is lent without a lock, so one a call already holds
    /// is lent too; a field below a held shared local is copied instead. A
    /// place a closure reaches (`KEYWORD_HELD`) is lent below the handle it
    /// captured.
    fn lend(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        arg: &Expr,
    ) -> RawrResult {
        if let Some(handle) = Self::lend_place(scope, this_ptr.as_deref_mut(), arg) {
            return Ok(handle);
        }
        let (value, ..) = self.get_arg_value(global, caches, scope, this_ptr, arg)?;
        Ok(value.flatten())
    }

    /// `__rawr_locate(place, root)`'s path: `root` (a slot, an async body's
    /// local's name, or a path), then each step of the place's chain below
    /// it, `steps` as `eval_dot_index_chain_arguments` leaves them.
    pub(crate) fn locate(root: Dynamic, steps: FnArgsVec<Dynamic>, pos: Position) -> RawrResult {
        // A slot or, in an async body, a local's name; or a path.
        let mut path = if root.is_array() {
            root.into_array().unwrap_or_default()
        } else {
            vec![root]
        };
        // A step that is a path itself (a function's `&mut` output below
        // its receiver) is its steps. One that starts at a handle (a stored
        // `&mut` the function gave, D1113) is the whole path from there.
        for step in steps.into_iter().rev() {
            if step.is_array() {
                let steps = step.into_array().unwrap_or_default();
                if steps.first().is_some_and(Dynamic::is_shared) {
                    path.clear();
                }
                path.extend(steps);
            } else {
                path.push(step);
            }
        }
        // A path below a stored `&mut [T]`'s handle reaches its window's own
        // elements (`eval::view`).
        if path.first().is_some_and(Dynamic::is_shared)
            && path.iter().any(|step| step.is::<crate::ExclusiveRange>())
        {
            let (handle, steps) = path.split_first().expect("a path's handle");
            return Self::reference(handle.clone(), steps)
                .map_err(|message| ERR::ErrorRuntime(message.into(), pos).into());
        }
        Ok(Dynamic::from_array(path))
    }

    /// `__rawr_share(path)`: the local `path` starts at made shared where it
    /// is, and its shared handle.
    pub(crate) fn share_path(
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        path: &Dynamic,
        pos: Position,
    ) -> RawrResult {
        let missing = || -> crate::RawrError {
            ERR::ErrorVariableNotFound(crate::engine::KEYWORD_SHARE.into(), pos).into()
        };
        let (root, ..) = Self::windowed_path(path).ok_or_else(missing)?;
        shared_root(scope, this_ptr, root).ok_or_else(missing)
    }

    /// `__rawr_ref(path)`: a `&mut` stored in a value (D1113).
    pub(crate) fn reference_path(
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        path: Dynamic,
        pos: Position,
    ) -> RawrResult {
        let missing = || -> crate::RawrError {
            ERR::ErrorVariableNotFound(crate::engine::KEYWORD_REF.into(), pos).into()
        };
        // A path a closure captured is shared: its steps are read out.
        let path = if path.is_shared() {
            path.flatten_clone()
        } else {
            path
        };
        // A whole local's path is its slot alone.
        let path = if path.is_array() {
            path.into_array().map_err(|_| missing())?
        } else {
            vec![path]
        };
        let (root, steps) = path.split_first().ok_or_else(missing)?;
        let handle = shared_root(scope, this_ptr, root.clone()).ok_or_else(missing)?;
        // A range of elements last (`&mut v[1..3]`) is checked here,
        // where Rust's borrow of it is.
        Self::reference(handle, steps)
            .map_err(|message| ERR::ErrorRuntime(message.into(), pos).into())
    }

    /// The shared handle `__rawr_lend(arg)` lends where `arg` is a place it
    /// lends without reading it: a place a closure reaches, or a local,
    /// `this` or a field below one, made shared where it is. `None` when
    /// it isn't, and the place is read instead.
    pub(crate) fn lend_place(
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        arg: &Expr,
    ) -> Option<Dynamic> {
        if let Expr::Variable(v, ..) = arg
            && let Some(holder) = v.1.strip_prefix(crate::engine::KEYWORD_HELD)
            && let Some(handle) = lend_held(scope, holder)
        {
            return Some(handle);
        }
        let (root, slots) = lent_place(arg)?;
        let place = root_place(scope, this_ptr, root)?;
        share_part(place, &slots)
    }

    /// The part of a local or `this` below literal slots that
    /// `__rawr_move(arg)` takes out where it is, leaving `()` there. `None`
    /// when it can't be, and the part is read instead.
    pub(crate) fn move_part(
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        arg: &Expr,
    ) -> Option<Dynamic> {
        let (root, slots) = lent_place(arg)?;
        let place = root_place(scope, this_ptr, root)?;
        take_part(place, &slots)
    }

    /// A call's argument: a lent local's shared handle as it is
    /// (`KEYWORD_LEND`), a passed one's as it came (`KEYWORD_PASS`), any
    /// other value flattened.
    pub(crate) fn call_arg(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        expr: &Expr,
    ) -> RawrResult {
        if let Some(lent) = lent_local(expr) {
            return self.lend(global, caches, scope, this_ptr, lent);
        }
        if let Some(passed) = passed_local(expr) {
            let (value, ..) = self.get_arg_value(global, caches, scope, this_ptr, passed)?;
            return Ok(value);
        }
        let (value, ..) = self.get_arg_value(global, caches, scope, this_ptr, expr)?;
        Ok(value.flatten())
    }

    /// Once a call ends, each place its arguments lent (`KEYWORD_LEND`) is
    /// plain again where nothing else holds it.
    pub(crate) fn end_loans<'e>(
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        args: impl IntoIterator<Item = &'e Expr>,
    ) {
        for expr in args {
            if let Some((root, slots)) = lent_local(expr).and_then(lent_place)
                && let Some(place) = root_place(scope, this_ptr.as_deref_mut(), root)
            {
                unshare_part(place, &slots);
            }
        }
    }

    /// Call a namespace-qualified function in normal function-call style.
    pub(crate) fn make_qualified_function_call(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        namespace: &crate::ast::Namespace,
        fn_name: &str,
        args_expr: &[Expr],
        hash: u64,
        pos: Position,
    ) -> RawrResult {
        // A place a closure reaches (`KEYWORD_HELD`), lent to the call.
        let mut loaned: Option<crate::eval::Target> = None;
        let mut arg_values = FnArgsVec::with_capacity(args_expr.len());
        let args = &mut FnArgsVec::with_capacity(args_expr.len());
        let mut first_arg_value = None;

        let has_non_shared_this_ptr = this_ptr.as_ref().is_some_and(|v| !v.is_shared());
        // Whether the first argument is the caller's place, by reference.
        let mut first_by_ref = false;

        // What the call is lent of this caller, for a debugger (#540), as
        // in `make_function_call`.
        #[cfg(feature = "debugging")]
        let mut lent: (
            Option<std::ptr::NonNull<Scope>>,
            Option<std::ptr::NonNull<Dynamic>>,
            Option<crate::eval::Held>,
        );

        // See if the first argument is a variable.
        // If so, convert to method-call style in order to leverage potential
        // &mut first argument and avoid cloning the value.
        match args_expr.first() {
            Some(_first @ Expr::ThisPtr(pos)) if has_non_shared_this_ptr => {
                self.track_operation(global, *pos)?;

                #[cfg(feature = "debugging")]
                self.dbg(global, caches, scope, this_ptr.as_deref_mut(), _first)?;

                // The first value is a placeholder (for later if it needs to be cloned)
                arg_values.push(Dynamic::UNIT);

                for expr in args_expr.iter().skip(1) {
                    let (value, ..) =
                        self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                    arg_values.push(value.flatten());
                }

                #[cfg(feature = "debugging")]
                {
                    lent = (
                        Some(std::ptr::NonNull::from(&mut *scope)),
                        None,
                        Some(crate::eval::Held::This),
                    );
                }

                // func(x, ...) -> x.func(...)
                let (first, rest) = arg_values.split_first_mut().unwrap();
                first_arg_value = Some(first);
                first_by_ref = true;
                args.push(this_ptr.unwrap());
                args.extend(rest.iter_mut());
            }
            Some(first @ Expr::Variable(.., pos)) => {
                self.track_operation(global, *pos)?;

                #[cfg(feature = "debugging")]
                self.dbg(global, caches, scope, this_ptr.as_deref_mut(), first)?;

                // The first value is a placeholder (for later if it needs to be cloned)
                arg_values.push(Dynamic::UNIT);

                for expr in args_expr.iter().skip(1) {
                    let (value, ..) =
                        self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                    arg_values.push(value.flatten());
                }

                // The search borrows the scope and receiver through the
                // pointers lent to the call (#540).
                let scope_ptr = std::ptr::NonNull::from(&mut *scope);
                let this_lent = this_ptr.map(std::ptr::NonNull::from);
                // SAFETY: the pointers are this function's own borrows of
                // `scope` and `this_ptr`, which it doesn't use again.
                let target = self.search_namespace(
                    global,
                    caches,
                    unsafe { &mut *scope_ptr.as_ptr() },
                    this_lent.map(|this| unsafe { &mut *this.as_ptr() }),
                    first,
                )?;
                #[cfg(feature = "debugging")]
                {
                    lent = (Some(scope_ptr), this_lent, None);
                }

                if held_place(first, &target) {
                    let (_, rest) = arg_values.split_first_mut().unwrap();
                    args.push(loaned.insert(target).as_mut());
                    args.extend(rest.iter_mut());
                } else if target.is_shared() || target.is_temp_value() {
                    arg_values[0] = target.take_or_clone().flatten();
                    args.extend(arg_values.iter_mut());
                } else {
                    // Turn it into a method call only if the object is not shared and not a simple value
                    // func(x, ...) -> x.func(...)
                    let (first, rest) = arg_values.split_first_mut().unwrap();
                    first_arg_value = Some(first);
                    first_by_ref = true;
                    #[cfg(feature = "debugging")]
                    {
                        lent.2 = target.held_address().map(crate::eval::Held::Local);
                    }
                    let obj_ref = target.take_ref().unwrap();
                    args.push(obj_ref);
                    args.extend(rest.iter_mut());
                }
            }
            Some(_) => {
                // func(..., ...) or func(mod::x, ...)
                for expr in args_expr {
                    let (value, ..) =
                        self.get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
                    arg_values.push(value.flatten());
                }
                args.extend(arg_values.iter_mut());
                #[cfg(feature = "debugging")]
                {
                    lent = (
                        Some(std::ptr::NonNull::from(&mut *scope)),
                        this_ptr.as_deref_mut().map(std::ptr::NonNull::from),
                        None,
                    );
                }
            }
            None => {
                #[cfg(feature = "debugging")]
                {
                    lent = (
                        Some(std::ptr::NonNull::from(&mut *scope)),
                        this_ptr.map(std::ptr::NonNull::from),
                        None,
                    );
                }
            }
        }

        // Search for the root namespace
        let module = self
            .search_imports(global, namespace)
            .ok_or_else(|| ERR::ErrorModuleNotFound(namespace.to_string(), namespace.position()))?;

        // First search script-defined functions in namespace (can override built-in)
        let mut func = module.get_qualified_fn(hash).or_else(|| {
            // Then search native Rust functions
            let hash_qualified_fn = calc_fn_hash_full(hash, args.iter().map(|a| a.type_id()));
            module.get_qualified_fn(hash_qualified_fn)
        });

        // Check for `Dynamic` parameters.
        //
        // Note - This is done during every function call mismatch without cache,
        //        so hopefully the number of arguments should not be too many
        //        (expected because closures cannot be qualified).
        if func.is_none() && !args.is_empty() {
            let num_args = args.len();
            let max_dynamic_count = usize::min(num_args, MAX_DYNAMIC_PARAMETERS);
            let max_bitmask = 1usize << max_dynamic_count;
            let mut bitmask = 1usize; // Bitmask of which parameter to replace with `Dynamic`

            // Try all permutations with `Dynamic` wildcards
            while bitmask < max_bitmask {
                let hash_qualified_fn = calc_fn_hash_full(
                    hash,
                    args.iter().enumerate().map(|(i, a)| {
                        if i < max_dynamic_count
                            && bitmask & (1usize << (max_dynamic_count - i - 1)) != 0
                        {
                            // Replace with `Dynamic`
                            TypeId::of::<Dynamic>()
                        } else {
                            a.type_id()
                        }
                    }),
                );

                if let Some(f) = module.get_qualified_fn(hash_qualified_fn) {
                    func = Some(f);
                    break;
                }

                bitmask += 1;
            }
        }

        // Clone first argument if the function is not a method after-all
        if !func.is_none_or(RawrFunc::is_method)
            && let Some(first) = first_arg_value
        {
            *first = args[0].clone();
            args[0] = first;
            first_by_ref = false;
        }

        defer! { let orig_level = global.level; global.level += 1 }

        // A native function's frame has its name and position only (#513).
        #[cfg(feature = "debugging")]
        let orig_call_stack_len = global.debugger.call_stack().len();
        #[cfg(feature = "debugging")]
        {
            self.lend_bindings(global, lent.0, lent.1, lent.2);
            if self.is_debugger_registered() && func.is_some_and(RawrFunc::is_native) {
                let source = module.id_raw().cloned();
                global.debugger_mut().push_call_stack_frame(
                    self.get_interned_string(fn_name),
                    source,
                    pos,
                    first_by_ref,
                );
            }
        }
        #[cfg(not(feature = "debugging"))]
        let _ = first_by_ref;

        let result = match func {
            Some(RawrFunc::Script { fn_def, env }) => {
                let env = env.as_deref();
                let scope = &mut Scope::new();

                let orig_source = mem::replace(&mut global.source, module.id_raw().cloned());
                defer! { global => move |g| g.source = orig_source }

                self.call_script_fn(global, caches, scope, None, env, fn_def, args, true, pos)
            }

            Some(f) if !f.is_pure() && args[0].is_read_only() => {
                // If function is not pure, there must be at least one argument
                Err(ERR::ErrorNonPureMethodCallOnConstant(fn_name.to_string(), pos).into())
            }

            Some(RawrFunc::Plugin { func }) => {
                let context = func
                    .has_context()
                    .then(|| (self, fn_name, module.id(), &*global, pos).into());
                func.call(context, args)
                    .and_then(|r| self.check_data_size(r, pos))
            }

            Some(
                RawrFunc::Pure {
                    func, has_context, ..
                }
                | RawrFunc::Method {
                    func, has_context, ..
                },
            ) => {
                let context =
                    has_context.then(|| (self, fn_name, module.id(), &*global, pos).into());
                func(context, args).and_then(|r| self.check_data_size(r, pos))
            }

            Some(RawrFunc::Iterator { .. }) => {
                unreachable!("iterator functions should not occur here")
            }

            None => Err(ERR::ErrorFunctionNotFound(
                if namespace.is_empty() {
                    self.gen_fn_call_signature(fn_name, args)
                } else {
                    format!(
                        "{namespace}{}{}",
                        crate::engine::NAMESPACE_SEPARATOR,
                        self.gen_fn_call_signature(fn_name, args)
                    )
                },
                pos,
            )
            .into()),
        };
        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            global.debugger_mut().rewind_call_stack(orig_call_stack_len);
            self.unlend_bindings(global);
        }
        result
    }

    /// # Main Entry-Point (`FnCallExpr`)
    ///
    /// Evaluate a function call expression.
    ///
    /// This method tries to short-circuit function resolution under Fast Operators mode if the
    /// function call is an operator.
    pub(crate) fn eval_fn_call_expr(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        expr: &FnCallExpr,
        pos: Position,
    ) -> RawrResult {
        let FnCallExpr {
            namespace,
            name,
            hashes,
            args,
            op_token,
            capture_parent_scope: capture,
            ..
        } = expr;

        let op_token = op_token.as_ref();

        // Short-circuit native unary operator call if under Fast Operators mode
        if self.fast_operators() && args.len() == 1 && op_token == Some(&Token::Bang) {
            let mut value = self
                .get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), &args[0])?
                .0
                .flatten();

            return if let Union::Bool(b, ..) = value.0 {
                Ok((!b).into())
            } else {
                let operand = &mut [&mut value];
                #[cfg(feature = "debugging")]
                self.lend_bindings(
                    global,
                    Some(std::ptr::NonNull::from(&mut *scope)),
                    this_ptr.as_deref_mut().map(std::ptr::NonNull::from),
                    None,
                );
                let result = self
                    .exec_fn_call(
                        global, caches, None, name, op_token, *hashes, None, operand, false, false,
                        pos,
                    )
                    .map(|(v, ..)| v);
                #[cfg(feature = "debugging")]
                self.unlend_bindings(global);
                result
            };
        }

        // Short-circuit native binary operator call if under Fast Operators mode
        if let Some(op_token) = op_token.filter(|_| self.fast_operators() && args.len() == 2) {
            let mut lhs = self
                .get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), &args[0])?
                .0
                .flatten();

            let mut rhs = self
                .get_arg_value(global, caches, scope, this_ptr.as_deref_mut(), &args[1])?
                .0
                .flatten();

            if lhs.is_variant() || rhs.is_variant() {
                // For custom types, give registered functions a chance to run first before considering the built-in fallback
            } else {
                // For other types, try to get a built-in
                if let Some((func, need_context)) = get_builtin_binary_op_fn(op_token, &lhs, &rhs) {
                    // We may not need to bump the level because built-in's do not need it.
                    //defer! { let orig_level = global.level; global.level += 1 }

                    let context =
                        need_context.then(|| (self, name.as_str(), None, &*global, pos).into());
                    // A panic, as `10 / 0`'s, is at the operator.
                    return func(context, &mut [&mut lhs, &mut rhs])
                        .map_err(|error| error.fill_position(pos));
                }
            }

            let operands = &mut [&mut lhs, &mut rhs];

            // The operands are copies: the call holds none of this
            // caller's bindings (#540).
            #[cfg(feature = "debugging")]
            self.lend_bindings(
                global,
                Some(std::ptr::NonNull::from(&mut *scope)),
                this_ptr.as_deref_mut().map(std::ptr::NonNull::from),
                None,
            );
            let result = self
                .exec_fn_call(
                    global,
                    caches,
                    None,
                    name,
                    Some(op_token),
                    *hashes,
                    Some(&expr.site),
                    operands,
                    false,
                    false,
                    pos,
                )
                .map(|(v, ..)| v);
            #[cfg(feature = "debugging")]
            self.unlend_bindings(global);
            return result;
        }

        if !namespace.is_empty() {
            // Qualified function call
            let hash = hashes.native();

            return self.make_qualified_function_call(
                global, caches, scope, this_ptr, namespace, name, args, hash, pos,
            );
        }

        // Normal function call
        let (first_arg, rest_args) = args.split_first().map_or_else(
            || (None, args.as_ref()),
            |(first, rest)| (Some(first), rest),
        );

        self.make_function_call(
            global,
            caches,
            scope,
            this_ptr,
            name,
            op_token,
            first_arg,
            rest_args,
            *hashes,
            Some(&expr.site),
            *capture,
            pos,
        )
    }
}

/// `()` at the part of `value` that `path` reaches: each index a struct's
/// field, an enum variant's payload or an array's element. A part that is
/// not there is left as it is.
fn clear_part(value: &mut Dynamic, path: &[usize]) {
    use crate::types::dynamic::Union;
    let Some((&index, rest)) = path.split_first() else {
        *value = Dynamic::UNIT;
        return;
    };
    let part = match &mut value.0 {
        Union::Struct(value, ..) => value.fields_mut().get_mut(index),
        Union::Enum(value, ..) => value.payload_mut().get_mut(index),
        Union::Array(value, ..) => value.get_mut(index),
        Union::Shared(cell, ..) => {
            if let Some(mut inner) = crate::func::locked_write(cell) {
                clear_part(&mut inner, path);
            }
            return;
        }
        _ => None,
    };
    if let Some(part) = part {
        clear_part(part, rest);
    }
}

/// The local or `this` that `expr` lends, when it is `__rawr_lend(x)`.
pub(crate) fn lent_local(expr: &Expr) -> Option<&Expr> {
    match expr {
        Expr::FnCall(call, ..)
            if call.name == crate::engine::KEYWORD_LEND && call.args.len() == 1 =>
        {
            call.args.first()
        }
        _ => None,
    }
}

/// The parameter that `expr` passes on, when it is `__rawr_pass(p)`.
fn passed_local(expr: &Expr) -> Option<&Expr> {
    match expr {
        Expr::FnCall(call, ..)
            if call.name == crate::engine::KEYWORD_PASS && call.args.len() == 1 =>
        {
            call.args.first()
        }
        _ => None,
    }
}

/// What `__rawr_lend` lends: a local or `this`, and the field slots below
/// it (`x[0][1]`, each a literal). `None` for any other expression.
pub(crate) fn lent_place(expr: &Expr) -> Option<(&Expr, crate::StaticVec<usize>)> {
    let mut slots = crate::StaticVec::new();
    let (root, mut steps) = match expr {
        Expr::Index(chain, ..) => (&chain.lhs, Some(&chain.rhs)),
        root => (root, None),
    };
    while let Some(step) = steps {
        let (slot, rest) = match step {
            Expr::Index(chain, ..) => (&chain.lhs, Some(&chain.rhs)),
            slot => (slot, None),
        };
        let Expr::IntegerConstant(slot, ..) = slot else {
            return None;
        };
        slots.push(usize::try_from(*slot).ok()?);
        steps = rest;
    }
    match root {
        Expr::ThisPtr(..) => Some((root, slots)),
        Expr::Variable(v, ..) if v.2.is_empty() => Some((root, slots)),
        _ => None,
    }
}

/// The place a closure reaches through the handle `holder` it captured and
/// the path `holder` followed by `HELD_STEPS` holds (`KEYWORD_HELD`), made
/// shared where it is, and its shared handle.
fn lend_held(scope: &mut Scope, holder: &str) -> Option<Dynamic> {
    let mut at = crate::SmartString::new_const();
    at.push_str(holder);
    at.push_str(crate::engine::HELD_STEPS);
    let path = scope.search(&at)?;
    let (_, steps) = Engine::held_path(scope.get_mut_by_index(path))?;
    let index = scope.search(holder)?;
    share_part(scope.get_mut_by_index(index), &steps)
}

/// The local a place's path starts at (`root`: its slot, `-1` for `this`,
/// or its name in an async body) made shared where it is, and its shared
/// handle: the same value, not a copy. A root that is a handle already (a
/// stored `&mut`'s, or a closure's captured one) is that handle.
pub(crate) fn shared_root(
    scope: &mut Scope,
    this_ptr: Option<&mut Dynamic>,
    root: Dynamic,
) -> Option<Dynamic> {
    if root.is_shared() {
        return Some(root);
    }
    let place = match root.as_int() {
        Ok(-1) => this_ptr?,
        Ok(slot) => {
            let slot = usize::try_from(slot)
                .ok()
                .filter(|slot| *slot < scope.len())?;
            scope.get_mut_by_index(slot)
        }
        // An async body's local, by its name.
        Err(_) => {
            let local = root.read_lock::<crate::ImmutableString>()?.clone();
            let index = scope.search(&local)?;
            scope.get_mut_by_index(index)
        }
    };
    if !place.is_shared() {
        *place = place.take().into_shared();
    }
    Some(place.clone())
}

/// The value `root` (a local or `this`) holds, itself.
fn root_place<'s>(
    scope: &'s mut Scope,
    this_ptr: Option<&'s mut Dynamic>,
    root: &Expr,
) -> Option<&'s mut Dynamic> {
    match root {
        Expr::ThisPtr(..) => this_ptr,
        Expr::Variable(v, ..) => scope
            .search(v.1.as_str())
            .map(|index| scope.get_mut_by_index(index)),
        _ => None,
    }
}

/// The part of `place` that `slots` reach made shared where it is, and its
/// shared handle. A shared value on the way is locked to reach below it;
/// `None` where one is held already, or where a part is missing.
pub(crate) fn share_part(place: &mut Dynamic, slots: &[usize]) -> Option<Dynamic> {
    let Some((&slot, rest)) = slots.split_first() else {
        if !place.is_shared() {
            *place = place.take().into_shared();
        }
        return Some(place.clone());
    };
    if place.is_shared() {
        let mut guard = place.write_lock::<Dynamic>()?;
        return share_part(guard.part_mut(slot)?, rest);
    }
    share_part(place.part_mut(slot)?, rest)
}

/// The part of `place` that `slots` reach, taken out with `()` left in its
/// place. A shared value on the way is locked to reach below it; `None`
/// where one is held already, or where a part is missing.
pub(crate) fn take_part(place: &mut Dynamic, slots: &[usize]) -> Option<Dynamic> {
    let Some((&slot, rest)) = slots.split_first() else {
        let mut value = place.take();
        value.set_access_mode(crate::types::dynamic::AccessMode::ReadWrite);
        return Some(value);
    };
    if place.is_shared() {
        let mut guard = place.write_lock::<Dynamic>()?;
        return take_part(guard.part_mut(slot)?, rest);
    }
    take_part(place.part_mut(slot)?, rest)
}

/// The part of `place` that `slots` reach made plain again where nothing
/// else holds it (`share_part`).
pub(crate) fn unshare_part(place: &mut Dynamic, slots: &[usize]) {
    let Some((&slot, rest)) = slots.split_first() else {
        place.unshare_if_unique();
        return;
    };
    if place.is_shared() {
        if let Some(mut guard) = place.write_lock::<Dynamic>()
            && let Some(part) = guard.part_mut(slot)
        {
            unshare_part(part, rest);
        }
    } else if let Some(part) = place.part_mut(slot) {
        unshare_part(part, rest);
    }
}

/// Whether `first`, a call's first argument, is a place reached under a
/// shared value's lock: a part of a local a closure captured, or the place
/// a closure reaches through a shared handle (`KEYWORD_HELD`) or a `&mut`
/// local or binding names (`KEYWORD_THROUGH`). The call is lent the place
/// itself, not a copy.
pub(crate) fn held_place(first: &Expr, target: &crate::eval::Target) -> bool {
    match target {
        crate::eval::Target::SharedPart { .. } | crate::eval::Target::Window(..) => true,
        crate::eval::Target::SharedValue { .. } => matches!(first, Expr::Variable(v, ..)
            if v.1.starts_with(crate::engine::KEYWORD_HELD)
                || v.1.starts_with(crate::engine::KEYWORD_THROUGH)),
        _ => false,
    }
}
