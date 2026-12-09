//! Implement script function-calling mechanism for [`Engine`].

use super::call::FnCallArgs;
use crate::ast::{EncapsulatedEnviron, ScriptFuncDef};
use crate::eval::{Caches, GlobalRuntimeState};
use crate::{Dynamic, Engine, Position, RawrResult, Scope, ERR};

impl Engine {
    /// # Main Entry-Point
    ///
    /// Call a script-defined function.
    ///
    /// If `rewind_scope` is `false`, arguments are removed from the scope but new variables are not.
    ///
    /// # WARNING
    ///
    /// Function call arguments may be _consumed_ when the function requires them to be passed by value.
    /// All function arguments not in the first position are always passed by value and thus consumed.
    ///
    /// **DO NOT** reuse the argument values except for the first `&mut` argument - all others are silently replaced by `()`!
    pub(crate) fn call_script_fn(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        _env: Option<&EncapsulatedEnviron>,
        fn_def: &ScriptFuncDef,
        args: &mut FnCallArgs,
        rewind_scope: bool,
        pos: Position,
    ) -> RawrResult {
        assert_eq!(
            fn_def.params.len(),
            args.len(),
            "a call resolves to the function of its arity"
        );

        self.track_operation(global, pos)?;

        // Check for stack overflow
        if global.level > self.max_call_levels() {
            return Err(ERR::ErrorStackOverflow(pos).into());
        }

        // Live while the call runs, for an admission's checks (D1141).
        #[cfg(feature = "rust-import")]
        let _frame = crate::future::frame(fn_def, args, global.level);

        #[cfg(feature = "debugging")]
        if !self.is_debugger_registered() && fn_def.body.is_empty() {
            return Ok(Dynamic::UNIT);
        }
        #[cfg(not(feature = "debugging"))]
        if fn_def.body.is_empty() {
            return Ok(Dynamic::UNIT);
        }

        let orig_scope_len = scope.len();
        let orig_lib_len = global.lib.len();
        // A closure in the body that reaches the caller's place `this`
        // makes it shared (`KEYWORD_SHARE`); once the closure is gone, the
        // caller's place is plain again.
        let this_shared = this_ptr.as_deref().is_some_and(Dynamic::is_shared);
        let orig_imports_len = global.num_imports();

        #[cfg(feature = "debugging")]
        let orig_call_stack_len = global.debugger.call_stack().len();

        // Guard against too many variables
        if scope.len() + fn_def.params.len() > self.max_variables() {
            return Err(ERR::ErrorTooManyVariables(pos).into());
        }

        // Put arguments into scope as variables, each taken out of the
        // call's arguments, by the parameter's own name.
        scope.push_parameters(&fn_def.params, args);

        // Push a new call stack frame. Its bindings stay where the call
        // keeps them: the scope from here, and the receiver (#511, #513),
        // read there while this call is the innermost and through what it
        // lends each call it makes (#540).
        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            let bindings = crate::eval::FrameBindings {
                start: orig_scope_len,
                this_name: fn_def.this_name.clone(),
            };
            let source = global.source.clone();
            let holds_this = this_ptr.is_some();
            global.debugger_mut().push_script_frame(
                fn_def.name.clone(),
                source,
                pos,
                bindings,
                holds_this,
            );
        }

        // Merge in encapsulated environment, if any
        let orig_fn_resolution_caches_len = caches.fn_resolution_caches_len();

        // A function value made in a generation a save replaced runs with
        // the current one's libraries (D553.5).
        #[cfg(feature = "rust-import")]
        let followed = _env.and_then(crate::island::followed);
        #[cfg(feature = "rust-import")]
        let _env = followed.as_ref().or(_env);
        if let Some(EncapsulatedEnviron { lib, imports }) = _env {
            imports
                .iter()
                .cloned()
                .for_each(|(n, m)| global.push_import(n, m));

            global.lib.extend(lib.clone());
        }

        // The frame stays until the call ends, below, even when the
        // debugger fails here: the frame points into this call.
        #[cfg(feature = "debugging")]
        let entered = if self.is_debugger_registered() {
            let node = crate::ast::Stmt::Noop(fn_def.body.position());
            self.dbg(global, caches, scope, this_ptr.as_deref_mut(), &node)
        } else {
            Ok(())
        };
        #[cfg(not(feature = "debugging"))]
        let entered: crate::RawrResultOf<()> = Ok(());

        // Evaluate the function. `this_ptr` is reborrowed because the
        // debugger reads it after the call.
        #[cfg_attr(not(feature = "debugging"), allow(clippy::needless_option_as_deref))]
        let evaluated = entered.and_then(|()| {
            crate::eval::stack::with_room(|| match &fn_def.machine {
                Some(machine) => self.run_machine(
                    global,
                    caches,
                    scope,
                    this_ptr.as_deref_mut(),
                    machine,
                    orig_scope_len,
                ),
                None => match fn_def
                    .slot
                    .code(fn_def)
                    .filter(|_| rewind_scope && self.runs_slots(global))
                {
                    Some(code) => self.run_slot(
                        global,
                        caches,
                        scope,
                        this_ptr.as_deref_mut(),
                        code,
                        orig_scope_len,
                    ),
                    None => self.eval_stmt_block(
                        global,
                        caches,
                        scope,
                        this_ptr.as_deref_mut(),
                        fn_def.body.statements(),
                        rewind_scope,
                    ),
                },
            })
        });
        let mut _result: RawrResult =
            evaluated.or_else(|err| Self::call_failed(global, fn_def, _env, err, pos));

        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            let trigger = match global.debugger_mut().status {
                crate::eval::DebuggerStatus::FunctionExit(n) => n >= global.level,
                crate::eval::DebuggerStatus::Next(.., true) => true,
                _ => false,
            };

            if trigger {
                let node = crate::ast::Stmt::Noop(fn_def.body.end_position().or_else(pos));
                let node = (&node).into();
                let event = match _result {
                    Ok(ref r) => crate::eval::DebuggerEvent::FunctionExitWithValue(r),
                    Err(ref err) => crate::eval::DebuggerEvent::FunctionExitWithError(err),
                };
                match self.dbg_raw(global, caches, scope, this_ptr.as_deref_mut(), node, event) {
                    Ok(_) => (),
                    Err(err) => _result = Err(err),
                }
            }

            // Pop the call stack. A call entered before the debugger was
            // registered pushed no frame, and the frames above its length
            // are its callees', which have returned.
            global.debugger.rewind_call_stack(orig_call_stack_len);
        }

        // Remove all local variables and imported modules
        if rewind_scope {
            scope.rewind(orig_scope_len);
        } else if !args.is_empty() {
            // Remove arguments only, leaving new variables in the scope
            scope.remove_range(orig_scope_len, args.len());
        }
        global.lib.truncate(orig_lib_len);
        global.truncate_imports(orig_imports_len);
        if !this_shared && let Some(this) = this_ptr {
            this.unshare_if_unique();
        }

        // Restore state
        caches.rewind_fn_resolution_caches(orig_fn_resolution_caches_len);

        _result
    }

    /// Call `fn_def`, a script function with no environment of its own
    /// and no machine, with `args` and, for a method, `this_ptr`, as
    /// `call_script_fn` calls it in a scope of its own while no debugger
    /// is registered: in an empty scope an ended call left, with
    /// `source`, and with none of the debugger's steps or an environment
    /// to merge.
    pub(crate) fn call_plain(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        fn_def: &ScriptFuncDef,
        source: Option<&crate::ImmutableString>,
        mut this_ptr: Option<&mut Dynamic>,
        args: &mut FnCallArgs,
        pos: Position,
    ) -> RawrResult {
        assert_eq!(
            fn_def.params.len(),
            args.len(),
            "a call resolves to the function of its arity"
        );
        self.track_operation(global, pos)?;
        if global.level > self.max_call_levels() {
            return Err(ERR::ErrorStackOverflow(pos).into());
        }
        // Live while the call runs, for an admission's checks (D1141).
        #[cfg(feature = "rust-import")]
        let _frame = crate::future::frame(fn_def, args, global.level);
        // The call's scope holds its parameters alone at first.
        if fn_def.params.len() > self.max_variables() {
            return Err(ERR::ErrorTooManyVariables(pos).into());
        }
        let this_shared = this_ptr.as_deref().is_some_and(Dynamic::is_shared);
        let source = std::mem::replace(&mut global.source, source.cloned());
        let lib = global.lib.len();
        let imports = global.num_imports();
        let resolutions = caches.fn_resolution_caches_len();
        let mut scope = caches.take_scope();
        scope.push_parameters(&fn_def.params, args);
        let ran = crate::eval::stack::with_room(|| {
            match fn_def.slot.code(fn_def).filter(|_| self.runs_slots(global)) {
                Some(code) => {
                    self.run_slot(global, caches, &mut scope, this_ptr.as_deref_mut(), code, 0)
                }
                None => self.eval_stmt_block(
                    global,
                    caches,
                    &mut scope,
                    this_ptr.as_deref_mut(),
                    fn_def.body.statements(),
                    true,
                ),
            }
        });
        let result = ran.or_else(|err| Self::call_failed(global, fn_def, None, err, pos));
        caches.keep_scope(scope);
        global.lib.truncate(lib);
        global.truncate_imports(imports);
        global.source = source;
        if !this_shared && let Some(this) = this_ptr {
            this.unshare_if_unique();
        }
        caches.rewind_fn_resolution_caches(resolutions);
        result
    }

    /// What a call of `fn_def` at `pos` gives when its body stopped at
    /// `err`, while `global` has the call's source: a `return`'s value, an
    /// exit or a system error as it is, any other error wrapped in the
    /// call that failed.
    pub(crate) fn call_failed(
        global: &GlobalRuntimeState,
        fn_def: &ScriptFuncDef,
        env: Option<&EncapsulatedEnviron>,
        err: Box<ERR>,
        pos: Position,
    ) -> RawrResult {
        match *err {
            // Convert return statement to return value
            ERR::Return(x, ..) => Ok(x),
            // Exit value is passed straight-through
            mut err @ ERR::Exit(..) => {
                err.set_position(pos);
                Err(err.into())
            }
            // System errors are passed straight-through
            mut err if err.is_system_exception() => {
                err.set_position(pos);
                Err(err.into())
            }
            // Other errors are wrapped in `ErrorInFunctionCall`
            _ => Err(ERR::ErrorInFunctionCall(
                fn_def.name.to_string(),
                env.and_then(|env| env.lib.last())
                    .and_then(|m| m.id())
                    .unwrap_or_else(|| global.source().unwrap_or(""))
                    .to_string(),
                err,
                pos,
            )
            .into()),
        }
    }
}
