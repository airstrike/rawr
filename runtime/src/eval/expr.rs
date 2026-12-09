//! Module defining functions for evaluating an expression.

use super::{Caches, EvalContext, GlobalRuntimeState, Target};
use crate::ast::Expr;
use crate::engine::{HELD_STEPS, KEYWORD_HELD, KEYWORD_SLOT_OF, KEYWORD_THIS, KEYWORD_THROUGH};
use crate::types::dynamic::AccessMode;
use crate::{Dynamic, Engine, RawrResult, RawrResultOf, Scope, SmartString, ERR};
use std::{convert::TryInto, num::NonZeroUsize};

impl Engine {
    /// Search for a module within an imports stack.
    #[inline]
    #[must_use]
    pub(crate) fn search_imports(
        &self,
        global: &GlobalRuntimeState,
        namespace: &crate::ast::Namespace,
    ) -> Option<crate::SharedModule> {
        assert!(
            !namespace.is_empty(),
            "only a qualified name searches the imports"
        );

        let root = namespace.root();

        // Qualified - check if the root module is directly indexed
        if !global.always_search_scope
            && let Some(index) = namespace.index
        {
            let offset = global.num_imports() - index.get();

            if let m @ Some(_) = global.get_shared_import(offset) {
                return m;
            }
        }

        // Do a text-match search if the index doesn't work
        global.find_import(root).map_or_else(
            || self.global_sub_modules.get(root).cloned(),
            |offset| global.get_shared_import(offset),
        )
    }
    /// Search for a variable within the scope
    ///
    /// # Panics
    ///
    /// Panics if `expr` is not [`Expr::Variable`].
    pub(crate) fn search_scope_only<'s>(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &'s mut Scope,
        this_ptr: Option<&'s mut Dynamic>,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        // Make sure that the pointer indirection is taken only when absolutely necessary.

        // Where a local is, and the local a `&mut` local given new borrows
        // refers to (`KEYWORD_SLOT_OF`): names no `let` declares, so the
        // parser gave them no index.
        if let Expr::Variable(v, None, ..) = expr
            && v.0.is_none()
            && (v.1.starts_with(KEYWORD_SLOT_OF)
                || v.1.starts_with(KEYWORD_THROUGH)
                || v.1.starts_with(KEYWORD_HELD))
        {
            return Self::search_place(scope, this_ptr, v.1.as_str(), expr);
        }

        // A bare script-function name is a function pointer, not a variable read.
        //
        // Checked ahead of `always_search_scope` rather than inside the match:
        // that flag means "do not trust the parse-time variable indices", and a
        // name resolving to a function has no index to distrust. Gating this on
        // it made the name stop resolving for the rest of a run as soon as
        // anything set it — an `eval` that changes the scope, a variable
        // resolver that does, or a program still holding an AST fragment — so
        // `fn f(x) { x } eval("let m = 1;"); [1].map(f)` reported `f` as an
        // unknown variable while the same script without the `eval` worked.
        //
        // Still only for a variable with no cached index, which is what it was
        // before: an index means the parser resolved the name to a real
        // variable, and that variable keeps winning over a function sharing its
        // name. So does a local the scope holds by the name, as a closure's
        // capture is (a local shadows a function in Rust), which also spares
        // each read of one a walk of every function.
        if let Expr::Variable(v, None, ..) = expr
            && scope.search(v.1.as_str()).is_none()
            && let Some(func) = global
                .lib
                .iter()
                .flat_map(|m| m.iter_fn())
                .filter(|(f, _)| f.is_script())
                .filter(|(_, m)| m.name == v.1.as_str())
                .map(|(f, _)| f)
                .next()
        {
            // Embedded environment for scripted function
            let env = func
                .get_shared_encapsulated_environ()
                .cloned()
                .unwrap_or_else(|| {
                    // Create a new environment with the current module
                    crate::Shared::new((&*global).into())
                });

            let val: Dynamic = crate::FnPtr {
                name: v.1.clone(),
                curry: <_>::default(),
                env: Some(env),
                typ: crate::types::fn_ptr::FnPtrType::Script(
                    func.get_script_fn_def().cloned().unwrap(),
                ),
            }
            .into();
            return Ok(val.into());
        }

        let index = match expr {
            // Check if the variable is `this`
            Expr::ThisPtr(..) => unreachable!("Expr::ThisPtr should have been handled outside"),

            _ if global.always_search_scope => 0,

            Expr::Variable(_, Some(i), ..) => i.get() as usize,
            Expr::Variable(v, None, ..) => {
                assert!(v.2.is_empty(), "the parser gives a variable no namespace");

                v.0.map_or(0, NonZeroUsize::get)
            }

            _ => unreachable!("Expr::Variable expected but gets {:?}", expr),
        };

        // Check the variable resolver, if any
        if let Some(ref resolve_var) = self.resolve_var {
            let orig_scope_len = scope.len();

            let context = EvalContext::new(self, global, caches, scope, this_ptr);
            let var_name = expr.get_variable_name(true).unwrap();
            let resolved_var = resolve_var(var_name, index, context);

            if orig_scope_len != scope.len() {
                // The scope is changed, always search from now on
                global.always_search_scope = true;
            }

            match resolved_var {
                Ok(Some(mut result)) => {
                    result.set_access_mode(AccessMode::ReadOnly);
                    return Ok(result.into());
                }
                Ok(None) => (),
                Err(err) => return Err(err.fill_position(expr.position())),
            }
        }

        let index = if index > 0 {
            scope.len() - index
        } else {
            // Find the variable in the scope
            let var_name = expr.get_variable_name(true).unwrap();

            match scope.search(var_name) {
                Some(index) => index,
                None => {
                    return self
                        .global_modules
                        .iter()
                        .find_map(|m| m.get_var(var_name))
                        .map_or_else(
                            || {
                                Err(ERR::ErrorVariableNotFound(
                                    var_name.to_string(),
                                    expr.position(),
                                )
                                .into())
                            },
                            |val| Ok(val.into()),
                        )
                }
            }
        };

        let val = scope.get_mut_by_index(index);

        val.try_into()
    }
    /// `__rawr_slot_of_b`, where the local `b` is (its index in the scope,
    /// or `-1` for `this`), and `__rawr_through_r`, the local itself that
    /// the index `r` holds names: the place, written through, not a copy.
    /// `r` may hold a path instead, `[slot, part, ..]`, and the place is
    /// then the part each step reaches below that local (`KEYWORD_LOCATE`).
    pub(crate) fn search_place<'s>(
        scope: &'s mut Scope,
        this_ptr: Option<&'s mut Dynamic>,
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        let missing = |name: &str| -> crate::RawrError {
            ERR::ErrorVariableNotFound(name.to_string(), expr.position()).into()
        };
        if let Some(local) = name.strip_prefix(KEYWORD_SLOT_OF) {
            if let Some(holder) = local.strip_prefix(KEYWORD_HELD) {
                return Self::held_located(scope, holder, name, expr);
            }
            let slot = if local == KEYWORD_THIS {
                -1
            } else {
                scope.search(local).ok_or_else(|| missing(local))? as crate::INT
            };
            return Ok(Dynamic::from_int(slot).into());
        }
        if let Some(holder) = name.strip_prefix(KEYWORD_HELD) {
            return Self::held_place(scope, holder, name, expr);
        }
        let holder = name.strip_prefix(KEYWORD_THROUGH).unwrap_or(name);
        let index = scope.search(holder).ok_or_else(|| missing(holder))?;
        // A stored `&mut [T]` reaches a range of an array's elements.
        if let Some((handle, steps, low, high)) =
            Self::reference_window(scope.get_mut_by_index(index))
        {
            return Self::reach_window(handle, steps, (low, high), name, expr);
        }
        // A `&mut` a crate's call gave in a value, as `(Layout, &mut Tree)`
        // of iced's `layout.iter_mut(..)`'s items: native code's lend
        // (`scope::Lent`), which reaches the crate value itself. A copy of
        // the lend reaches it as well, and a store into the copy, as a
        // `&mut` argument's copy back after a call, changes nothing the
        // lend doesn't already reach. So does a native place (D651), as an
        // element of a crate's `Vec<Tree>` that `iter_mut` lends where it
        // is: a copy of it is authority over the same storage.
        let local = scope.get_mut_by_index(index);
        if local.is::<crate::scope::Lent>() || crate::place::get(local).is_some() {
            return Ok(Target::TempValue(local.flatten_clone()));
        }
        let (root, steps) =
            Self::held_path(scope.get_mut_by_index(index)).ok_or_else(|| missing(name))?;
        if root.is_shared() {
            return Self::reach_stored(scope.get_mut_by_index(index), &steps, name, expr);
        }
        Self::place_at(scope, this_ptr, &root, &steps, name, expr)
    }

    /// What the stored `&mut` `value` (`KEYWORD_REF`) refers to, read: a
    /// copy of its place's value, as a derive's `Debug` or `PartialEq`
    /// reads through `&mut T`. `None` for any other value.
    pub fn stored_referent(value: &Dynamic) -> Option<Dynamic> {
        if let Some((handle, steps, low, high)) = Self::reference_window(value) {
            let guard = handle.read_lock::<Dynamic>()?;
            let mut place = &*guard;
            for &step in &steps {
                place = place.part(step)?;
            }
            let array = place.as_array_ref().ok()?;
            let elements = array.get(low..high)?.iter().map(Dynamic::flatten_clone);
            return Some(Dynamic::from_array(elements.collect()));
        }
        let path = value.as_array_ref().ok()?;
        let (handle, steps) = path.split_first()?;
        if !handle.is_shared() {
            return None;
        }
        let steps = steps
            .iter()
            .map(|step| usize::try_from(step.as_int().ok()?).ok())
            .collect::<Option<crate::StaticVec<usize>>>()?;
        let guard = handle.read_lock::<Dynamic>()?;
        let mut place = &*guard;
        for &step in &steps {
            place = place.part(step)?;
        }
        Some(place.flatten_clone())
    }

    /// The place a stored `&mut` (`KEYWORD_REF`) the local `held` holds
    /// reaches, itself: `steps` below its handle, the first part of the
    /// path, which reaches the same value in any frame (D1113).
    pub(crate) fn reach_stored<'s>(
        held: &'s mut Dynamic,
        steps: &[usize],
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        let Some(handle) = held.part_mut(0) else {
            return Err(ERR::ErrorVariableNotFound(name.to_string(), expr.position()).into());
        };
        Self::reach(handle, steps, name, expr)
    }

    /// `__rawr_in_held_h` (`KEYWORD_HELD`): the place a closure reaches through
    /// the shared handle `h` of the place's local, which it captured where
    /// it was made, and the path below that local, which `h_at` holds.
    fn held_place<'s>(
        scope: &'s mut Scope,
        holder: &str,
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        let missing = |name: &str| -> crate::RawrError {
            ERR::ErrorVariableNotFound(name.to_string(), expr.position()).into()
        };
        let mut at = SmartString::new_const();
        at.push_str(holder);
        at.push_str(HELD_STEPS);
        let path = scope.search(&at).ok_or_else(|| missing(&at))?;
        let (_, steps, window) =
            Self::windowed_path(scope.get_mut_by_index(path)).ok_or_else(|| missing(name))?;
        let index = scope.search(holder).ok_or_else(|| missing(holder))?;
        // A stored `&mut [T]` the closure captured reaches its window.
        if let Some(window) = window {
            let handle = scope.get_mut_by_index(index).clone();
            return Self::reach_window(handle, steps, window, name, expr);
        }
        Self::reach(scope.get_mut_by_index(index), &steps, name, expr)
    }

    /// `__rawr_slot_of___rawr_in_held_h`: the path of the place a closure
    /// reaches through the shared handle `h` (`held_place`), as a path
    /// that starts at `h` by its name, then the steps `h_at` holds. A part
    /// of the place is located below it (`KEYWORD_LOCATE`), and a use of
    /// that path finds `h` by its name wherever the body's locals are.
    fn held_located<'s>(
        scope: &'s mut Scope,
        holder: &str,
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        let missing = |name: &str| -> crate::RawrError {
            ERR::ErrorVariableNotFound(name.to_string(), expr.position()).into()
        };
        let mut at = SmartString::new_const();
        at.push_str(holder);
        at.push_str(HELD_STEPS);
        let index = scope.search(&at).ok_or_else(|| missing(&at))?;
        let (_, steps, window) =
            Self::windowed_path(scope.get_mut_by_index(index)).ok_or_else(|| missing(name))?;
        let mut path = crate::Array::with_capacity(steps.len() + 2);
        path.push(Dynamic::from(crate::ImmutableString::from(holder)));
        path.extend(
            steps
                .iter()
                .map(|&step| Dynamic::from_int(step as crate::INT)),
        );
        if let Some((low, high)) = window {
            let range: crate::ExclusiveRange = (low as crate::INT)..(high as crate::INT);
            path.push(Dynamic::from(range));
        }
        Ok(Dynamic::from_array(path).into())
    }

    /// The place `root` (a local's slot, `-1` for `this`, or in an async
    /// body the local's name) then `steps` reach, itself. `name` is what
    /// reached it, for an error.
    pub(crate) fn place_at<'s>(
        scope: &'s mut Scope,
        this_ptr: Option<&'s mut Dynamic>,
        root: &Dynamic,
        steps: &[usize],
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        let missing = |name: &str| -> crate::RawrError {
            ERR::ErrorVariableNotFound(name.to_string(), expr.position()).into()
        };
        let slot = match root.as_int() {
            Ok(slot) => slot,
            // An async body's locals move between scopes at each `.await`,
            // so a place there is found by its local's name.
            Err(_) => {
                let local =
                    (root.read_lock::<crate::ImmutableString>()).ok_or_else(|| missing(name))?;
                scope.search(&local).ok_or_else(|| missing(&local))? as crate::INT
            }
        };
        let place = match usize::try_from(slot) {
            Ok(slot) if slot < scope.len() => scope.get_mut_by_index(slot),
            Ok(_) => return Err(missing(name)),
            Err(_) => this_ptr.ok_or_else(|| missing(KEYWORD_THIS))?,
        };
        Self::reach(place, steps, name, expr)
    }

    /// The part of `place` that `steps` reach, itself. A shared value on
    /// the way (a local a closure captured) is locked, and the target holds
    /// the lock and reaches the part below it at each use.
    pub(crate) fn reach<'s>(
        mut place: &'s mut Dynamic,
        steps: &[usize],
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        for (at, &step) in steps.iter().enumerate() {
            if place.is_shared() {
                let Some(mut guard) = place.write_lock::<Dynamic>() else {
                    return Err(ERR::ErrorDataRace(name.to_string(), expr.position()).into());
                };
                Self::step_through(&mut guard, &steps[at..], name, expr)?;
                return Ok(Target::SharedPart {
                    guard,
                    steps: steps[at..].iter().copied().collect(),
                });
            }
            place = Self::step_through(place, &[step], name, expr)?;
        }
        place.try_into()
    }

    /// The part of `place` that `steps` reach, none of them shared.
    fn step_through<'p>(
        mut place: &'p mut Dynamic,
        steps: &[usize],
        name: &str,
        expr: &Expr,
    ) -> RawrResultOf<&'p mut Dynamic> {
        for &step in steps {
            if let Ok(array) = place.as_array_ref()
                && step >= array.len()
            {
                let length = array.len();
                return Err(
                    ERR::ErrorArrayBounds(length, step as crate::INT, expr.position()).into(),
                );
            }
            let Some(part) = place.part_mut(step) else {
                return Err(ERR::ErrorVariableNotFound(name.to_string(), expr.position()).into());
            };
            place = part;
        }
        Ok(place)
    }

    /// What a local naming a place holds: where the local is and the parts
    /// below it, or `None` for another value.
    pub(crate) fn held_path(held: &Dynamic) -> Option<(Dynamic, crate::StaticVec<usize>)> {
        // A path a closure captured is shared: its indexes are read out.
        if held.is_shared() {
            return Self::held_path(&held.flatten_clone());
        }
        if held.is_int() {
            return Some((held.clone(), crate::StaticVec::new()));
        }
        Self::path_parts(&held.as_array_ref().ok()?)
    }

    /// A place's path, `[root, part, ..]`, as where its local is (its slot,
    /// `-1` for `this`, or its name) and the parts below it.
    pub(crate) fn path_parts(path: &[Dynamic]) -> Option<(Dynamic, crate::StaticVec<usize>)> {
        let (root, steps) = path.split_first()?;
        let steps = steps
            .iter()
            .map(|step| {
                step.as_int()
                    .ok()
                    .and_then(|step| usize::try_from(step).ok())
            })
            .collect::<Option<_>>()?;
        Some((root.clone(), steps))
    }

    /// Search for a variable within the scope or within imports,
    /// depending on whether the variable name is namespace-qualified.
    pub(crate) fn search_namespace<'s>(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &'s mut Scope,
        this_ptr: Option<&'s mut Dynamic>,
        expr: &Expr,
    ) -> RawrResultOf<Target<'s>> {
        match expr {
            Expr::Variable(_, Some(_), _) => {
                self.search_scope_only(global, caches, scope, this_ptr, expr)
            }
            Expr::Variable(v, None, ..) => match &**v {
                // Qualified variable access
                (_, var_name, ns, hash_var) if !ns.is_empty() => {
                    // foo:bar::baz::VARIABLE
                    if let Some(module) = self.search_imports(global, ns) {
                        return module.get_qualified_var(*hash_var).map_or_else(
                            || {
                                let sep = crate::engine::NAMESPACE_SEPARATOR;

                                Err(ERR::ErrorVariableNotFound(
                                    format!("{ns}{sep}{var_name}"),
                                    ns.position(),
                                )
                                .into())
                            },
                            |mut target| {
                                // Module variables are constant
                                target.set_access_mode(AccessMode::ReadOnly);
                                Ok(target.into())
                            },
                        );
                    }

                    Err(ERR::ErrorModuleNotFound(ns.to_string(), ns.position()).into())
                }

                // Normal variable access
                _ => self.search_scope_only(global, caches, scope, this_ptr, expr),
            },
            _ => unreachable!("Expr::Variable expected but gets {:?}", expr),
        }
    }
    /// Evaluate an expression.
    pub(crate) fn eval_expr(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        expr: &Expr,
    ) -> RawrResult {
        self.track_operation(global, expr.position())?;

        #[cfg(feature = "debugging")]
        let reset = self.dbg_reset(global, caches, scope, this_ptr.as_deref_mut(), expr)?;
        #[cfg(feature = "debugging")]
        defer! { global if Some(reset) => move |g| g.debugger_mut().reset_status(reset) }

        // Constants
        let is_simple_constant = matches!(
            expr,
            Expr::DynamicConstant(..)
                | Expr::IntegerConstant(..)
                | Expr::CharConstant(..)
                | Expr::StringConstant(..)
                | Expr::BoolConstant(..)
                | Expr::Unit(..)
                | Expr::FloatConstant(..)
        );
        if is_simple_constant && let Some(value) = expr.get_literal_value(Some(global)) {
            return Ok(value);
        }

        // Other expressions
        match expr {
            // A call's arguments nest without limit, so it evaluates on a
            // stack grown when it runs low (#962).
            Expr::FnCall(x, pos) => crate::eval::stack::with_room(|| {
                self.eval_fn_call_expr(global, caches, scope, this_ptr, x, *pos)
            }),

            Expr::ThisPtr(var_pos) => this_ptr
                .ok_or_else(|| ERR::ErrorUnboundThis(*var_pos).into())
                .cloned(),

            Expr::Variable(..) => self
                .search_namespace(global, caches, scope, this_ptr, expr)
                .map(Target::take_or_clone),

            Expr::Array(x, ..) => {
                let mut array = crate::Array::with_capacity(x.len());

                let mut total_data_sizes = (0, 0, 0);

                for item_expr in &**x {
                    let value = self
                        .eval_expr(global, caches, scope, this_ptr.as_deref_mut(), item_expr)?
                        .flatten();

                    if self.has_data_size_limit() {
                        let val_sizes = crate::eval::calc_data_sizes(&value, true);

                        total_data_sizes = (
                            total_data_sizes.0 + val_sizes.0 + 1,
                            total_data_sizes.1 + val_sizes.1,
                            total_data_sizes.2 + val_sizes.2,
                        );
                        self.throw_on_size(total_data_sizes)
                            .map_err(|err| err.fill_position(item_expr.position()))?;
                    }

                    array.push(value);
                }

                Ok(Dynamic::from_array(array))
            }

            Expr::Map(x, ..) => {
                let mut map = x.1.clone();

                let mut total_data_sizes = (0, 0, 0);

                for (key, value_expr) in &x.0 {
                    let value = self
                        .eval_expr(global, caches, scope, this_ptr.as_deref_mut(), value_expr)?
                        .flatten();

                    if self.has_data_size_limit() {
                        let delta = crate::eval::calc_data_sizes(&value, true);
                        total_data_sizes = (
                            total_data_sizes.0 + delta.0,
                            total_data_sizes.1 + delta.1 + 1,
                            total_data_sizes.2 + delta.2,
                        );
                        self.throw_on_size(total_data_sizes)
                            .map_err(|err| err.fill_position(value_expr.position()))?;
                    }

                    *map.get_mut(key.as_str()).unwrap() = value;
                }

                Ok(Dynamic::from_map(map))
            }

            Expr::And(x, ..) => {
                let mut value = Dynamic::TRUE;

                for expr in &***x {
                    if !self
                        .eval_expr(global, caches, scope, this_ptr.as_deref_mut(), expr)?
                        .as_bool()
                        .map_err(|typ| self.make_type_mismatch_err::<bool>(typ, expr.position()))?
                    {
                        value = Dynamic::FALSE;
                        break;
                    }
                }

                Ok(value)
            }

            Expr::Or(x, ..) => {
                let mut value = Dynamic::FALSE;

                for expr in &***x {
                    if self
                        .eval_expr(global, caches, scope, this_ptr.as_deref_mut(), expr)?
                        .as_bool()
                        .map_err(|typ| self.make_type_mismatch_err::<bool>(typ, expr.position()))?
                    {
                        value = Dynamic::TRUE;
                        break;
                    }
                }

                Ok(value)
            }

            Expr::Stmt(x) => {
                self.eval_stmt_block(global, caches, scope, this_ptr, x.statements(), true)
            }

            Expr::Index(..) => {
                self.eval_dot_index_chain(global, caches, scope, this_ptr, expr, None)
            }

            Expr::Dot(..) => self.eval_dot_index_chain(global, caches, scope, this_ptr, expr, None),

            #[allow(unreachable_patterns)]
            _ => unreachable!("expression cannot be evaluated: {:?}", expr),
        }
    }
}
