//! Types to support chaining operations (i.e. indexing and dotting).

use super::{Caches, GlobalRuntimeState, Target};
use crate::ast::{ASTFlags, BinaryExpr, Expr, OpAssignment};
use crate::engine::{FN_IDX_GET, FN_IDX_SET};
use crate::types::dynamic::Union;
use crate::{
    calc_fn_hash, Dynamic, Engine, FnArgsVec, OnceCell, Position, RawrResult, RawrResultOf, Scope,
    ERR,
};
use std::{
    convert::{TryFrom, TryInto},
    hash::Hash,
};

/// Function call hashes to index getters and setters.
static INDEXER_HASHES: OnceCell<(u64, u64)> = OnceCell::new();

/// Get the pre-calculated index getter/setter hashes.
#[inline]
#[must_use]
fn hash_idx() -> (u64, u64) {
    *INDEXER_HASHES.get_or_init(|| {
        #[allow(clippy::useless_conversion)]
        (
            calc_fn_hash(None, FN_IDX_GET, 2),
            calc_fn_hash(None, FN_IDX_SET, 3),
        )
            .into()
    })
}

/// Whether the debugger was called at `parent`, an index step of a chain
/// on `root`, before the chain ran: the chain's own expression, which
/// `eval_expr` calls it at as for any expression, unless the chain
/// `assigns`, which a statement starts. Each node calls it once.
#[cfg(feature = "debugging")]
fn reported(root: &Expr, parent: &Expr, assigns: bool) -> bool {
    !assigns && matches!(parent, Expr::Index(x, ..) if std::ptr::eq(&x.lhs, root))
}

/// What a chain's method calls are lent of the code running the chain,
/// for a debugger to read its bindings while a call runs (#540): what the
/// chain's start took before it borrowed its root, and the root the calls
/// hold by reference. A call takes the scope passed down the chain when
/// the start took none.
#[derive(Debug, Clone, Copy, Default)]
struct ChainLent {
    #[cfg(feature = "debugging")]
    scope: Option<std::ptr::NonNull<Scope<'static>>>,
    #[cfg(feature = "debugging")]
    this: Option<std::ptr::NonNull<Dynamic>>,
    #[cfg(feature = "debugging")]
    held: Option<crate::eval::Held>,
    /// The value a chain on the receiver starts at, its root target's: only
    /// compared with a target's, never dereferenced.
    #[cfg(feature = "debugging")]
    root: Option<*const Dynamic>,
}

impl ChainLent {
    /// A chain on the receiver, which its calls hold, starting at `root`.
    #[allow(unused_variables)]
    fn this_held(root: &Target) -> Self {
        #[cfg_attr(not(feature = "debugging"), allow(unused_mut))]
        let mut lent = Self::default();
        #[cfg(feature = "debugging")]
        {
            lent.held = Some(crate::eval::Held::This);
            lent.root = Some(std::ptr::from_ref(root.as_ref()));
        }
        lent
    }

    /// The receiver a step inside the chain shows a debugger when the
    /// chain took the code's own (#541): the one its start lent, which the
    /// chain doesn't hold; or, in a chain on the receiver, the target while
    /// it is the receiver itself. `None` further into the receiver, where
    /// the target borrows it.
    #[cfg(feature = "debugging")]
    fn step_this<'t>(&self, target: &'t mut Target) -> Option<&'t mut Dynamic> {
        match self.root {
            Some(root) => std::ptr::eq(target.as_ref(), root).then(|| target.as_mut()),
            // SAFETY: the start's own borrow of the receiver, which nothing
            // else uses while the chain runs (`Self::local`); the chain's
            // target is a local, not the receiver. The reference lives for
            // one debugger callback.
            None => self.this.map(|this| unsafe { &mut *this.as_ptr() }),
        }
    }

    /// A chain on the local `target`, which the start found through
    /// `scope` and `this`.
    #[allow(unused_variables)]
    fn local(
        scope: std::ptr::NonNull<Scope>,
        this: Option<std::ptr::NonNull<Dynamic>>,
        target: &Target,
    ) -> Self {
        Self {
            #[cfg(feature = "debugging")]
            scope: Some(scope.cast()),
            #[cfg(feature = "debugging")]
            this,
            #[cfg(feature = "debugging")]
            held: target.held_address().map(crate::eval::Held::Local),
            #[cfg(feature = "debugging")]
            root: None,
        }
    }
}

/// Method of chaining.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum ChainType {
    /// Indexing.
    Indexing,
    /// Dotting.
    Dotting,
}

impl From<&Expr> for ChainType {
    #[inline(always)]
    fn from(expr: &Expr) -> Self {
        match expr {
            Expr::Index(..) => Self::Indexing,
            Expr::Dot(..) => Self::Dotting,
            expr => unreachable!("Expr::Index or Expr::Dot expected but gets {:?}", expr),
        }
    }
}

impl Engine {
    /// Call a get indexer.
    #[inline]
    fn call_indexer_get(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        target: &mut Dynamic,
        idx: &mut Dynamic,
        pos: Position,
    ) -> RawrResultOf<Dynamic> {
        defer! { let orig_level = global.level; global.level += 1 }

        let hash = hash_idx().0;
        let args = &mut [target, idx];

        self.exec_native_fn_call(
            global, caches, FN_IDX_GET, None, hash, None, args, true, false, false, pos,
        )
        .map(|(r, ..)| r)
    }

    /// Call a set indexer.
    #[inline]
    fn call_indexer_set(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        target: &mut Dynamic,
        idx: &mut Dynamic,
        new_val: &mut Dynamic,
        is_ref_mut: bool,
        pos: Position,
    ) -> RawrResultOf<(Dynamic, bool)> {
        defer! { let orig_level = global.level; global.level += 1 }

        let hash = hash_idx().1;
        let args = &mut [target, idx, new_val];

        self.exec_native_fn_call(
            global, caches, FN_IDX_SET, None, hash, None, args, is_ref_mut, false, false, pos,
        )
    }

    /// Get the value at the indexed position of a base type.
    ///
    /// # Panics
    ///
    /// Panics if the target object is shared.
    ///
    /// Shared objects should be handled (dereferenced) before calling this method.
    pub(crate) fn get_indexed_mut<'t>(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        _scope: &mut Scope,
        _this_ptr: Option<&mut Dynamic>,
        target: &'t mut Dynamic,
        idx: &mut Dynamic,
        idx_pos: Position,
        op_pos: Position,
        _add_if_not_found: bool,
        use_indexers: bool,
    ) -> RawrResultOf<Target<'t>> {
        self.track_operation(global, Position::NONE)?;

        match target {
            Dynamic(Union::Array(arr, ..)) => {
                // val_array[idx]
                let index = idx
                    .as_int()
                    .map_err(|typ| self.make_type_mismatch_err::<crate::INT>(typ, idx_pos))?;
                let len = arr.len();

                let arr_idx = match super::calc_index(len, index, true, || {
                    ERR::ErrorArrayBounds(len, index, idx_pos).into()
                }) {
                    Ok(idx) => idx,
                    Err(err) => {
                        #[cfg(feature = "internals")]
                        if let Some(ref cb) = self.invalid_array_index {
                            let context =
                                super::EvalContext::new(self, global, caches, _scope, _this_ptr);
                            return cb(arr, index, context)
                                .map_err(|err| err.fill_position(idx_pos));
                        }
                        return Err(err);
                    }
                };

                arr.get_mut(arr_idx).unwrap().try_into()
            }

            // A struct's field by its slot, as checked Rawr writes a field
            // place (`s.a.b` is `s[0][1]`): the field itself, not a copy.
            Dynamic(Union::Struct(value, ..)) => {
                let index = idx
                    .as_int()
                    .map_err(|typ| self.make_type_mismatch_err::<crate::INT>(typ, idx_pos))?;
                let fields = value.fields_mut();
                let len = fields.len();
                usize::try_from(index)
                    .ok()
                    .and_then(|slot| fields.get_mut(slot))
                    .ok_or_else(|| ERR::ErrorArrayBounds(len, index, idx_pos))?
                    .try_into()
            }

            Dynamic(Union::Blob(arr, ..)) => {
                // val_blob[idx]
                let index = idx
                    .as_int()
                    .map_err(|typ| self.make_type_mismatch_err::<crate::INT>(typ, idx_pos))?;
                let len = arr.len();
                let arr_idx = super::calc_index(len, index, true, || {
                    ERR::ErrorArrayBounds(len, index, idx_pos).into()
                })?;

                let value = arr.get(arr_idx).map(|&v| (v as crate::INT).into()).unwrap();

                Ok(Target::BlobByte {
                    source: target,
                    value,
                    index: arr_idx,
                })
            }

            Dynamic(Union::Map(map, ..)) => {
                // val_map[idx]
                let index = idx.read_lock::<crate::ImmutableString>().ok_or_else(|| {
                    self.make_type_mismatch_err::<crate::ImmutableString>(idx.type_name(), idx_pos)
                })?;

                #[cfg(feature = "internals")]
                if let Some(ref cb) = self.missing_map_property
                    && !map.contains_key(index.as_str())
                {
                    let context = super::EvalContext::new(self, global, caches, _scope, _this_ptr);
                    return cb(map, index.as_str(), context)
                        .map_err(|err| err.fill_position(idx_pos));
                }

                if _add_if_not_found && (map.is_empty() || !map.contains_key(index.as_str())) {
                    map.insert(index.clone().into(), Dynamic::UNIT);
                }

                if let Some(value) = map.get_mut(index.as_str()) {
                    value.try_into()
                } else if self.fail_on_invalid_map_property() {
                    Err(ERR::ErrorPropertyNotFound(index.to_string(), idx_pos).into())
                } else {
                    Ok(Target::from(Dynamic::UNIT))
                }
            }

            Dynamic(Union::Int(value, ..))
                if idx.is::<crate::ExclusiveRange>() || idx.is::<crate::InclusiveRange>() =>
            {
                // val_int[range]
                let (shift, mask) = if let Some(range) = idx.read_lock::<crate::ExclusiveRange>() {
                    let start = range.start;
                    let end = if range.end == crate::INT::MAX {
                        crate::INT_BITS as crate::INT
                    } else {
                        range.end
                    };

                    let start = super::calc_index(crate::INT_BITS, start, false, || {
                        ERR::ErrorBitFieldBounds(crate::INT_BITS, start, idx_pos).into()
                    })?;
                    let end = super::calc_index(crate::INT_BITS, end, false, || {
                        usize::try_from(end)
                            .ok()
                            .and_then(|x| (x <= crate::INT_BITS).then_some(x))
                            .ok_or_else(|| ERR::ErrorBitFieldBounds(crate::INT_BITS, end, idx_pos))
                    })?;

                    if end <= start {
                        (0, 0)
                    } else if end == crate::INT_BITS && start == 0 {
                        // -1 = all bits set
                        (0, -1)
                    } else {
                        (
                            u8::try_from(start).unwrap(),
                            // 2^bits - 1
                            (((2 as crate::UNSIGNED_INT).pow(u32::try_from(end - start).unwrap())
                                - 1) as crate::INT)
                                << start,
                        )
                    }
                } else if let Some(range) = idx.read_lock::<crate::InclusiveRange>() {
                    let start = *range.start();
                    let end = if *range.end() == crate::INT::MAX {
                        (crate::INT_BITS - 1) as crate::INT
                    } else {
                        *range.end()
                    };

                    let start = super::calc_index(crate::INT_BITS, start, false, || {
                        ERR::ErrorBitFieldBounds(crate::INT_BITS, start, idx_pos).into()
                    })?;
                    let end = super::calc_index(crate::INT_BITS, end, false, || {
                        ERR::ErrorBitFieldBounds(crate::INT_BITS, end, idx_pos).into()
                    })?;

                    if end < start {
                        (0, 0)
                    } else if end == crate::INT_BITS - 1 && start == 0 {
                        // -1 = all bits set
                        (0, -1)
                    } else {
                        (
                            u8::try_from(start).unwrap(),
                            // 2^bits - 1
                            (((2 as crate::UNSIGNED_INT)
                                .pow(u32::try_from(end - start + 1).unwrap())
                                - 1) as crate::INT)
                                << start,
                        )
                    }
                } else {
                    unreachable!("Range or RangeInclusive expected but gets {:?}", idx);
                };

                let field_value = (*value & mask) >> shift;

                Ok(Target::BitField {
                    source: target,
                    value: field_value.into(),
                    mask,
                    shift,
                })
            }

            Dynamic(Union::Int(value, ..)) => {
                // val_int[idx]
                let index = idx
                    .as_int()
                    .map_err(|typ| self.make_type_mismatch_err::<crate::INT>(typ, idx_pos))?;

                let bit = super::calc_index(crate::INT_BITS, index, true, || {
                    ERR::ErrorBitFieldBounds(crate::INT_BITS, index, idx_pos).into()
                })?;

                let bit_value = (*value & (1 << bit)) != 0;
                let bit = u8::try_from(bit).unwrap();

                Ok(Target::Bit {
                    source: target,
                    value: bit_value.into(),
                    bit,
                })
            }

            Dynamic(Union::Str(s, ..)) => {
                // Numeric index - character
                match idx.as_int() {
                    Ok(index) => {
                        let (ch, offset) = if index >= 0 {
                            let Ok(offset) = usize::try_from(index) else {
                                return Err(ERR::ErrorStringBounds(
                                    s.chars().count(),
                                    index,
                                    idx_pos,
                                )
                                .into());
                            };

                            (
                                s.chars().nth(offset).ok_or_else(|| {
                                    ERR::ErrorStringBounds(s.chars().count(), index, idx_pos)
                                })?,
                                offset,
                            )
                        } else {
                            let Ok(offset) = usize::try_from(index.unsigned_abs()) else {
                                return Err(ERR::ErrorStringBounds(
                                    s.chars().count(),
                                    index,
                                    idx_pos,
                                )
                                .into());
                            };

                            (
                                // Count from end if negative
                                s.chars().rev().nth(offset - 1).ok_or_else(|| {
                                    ERR::ErrorStringBounds(s.chars().count(), index, idx_pos)
                                })?,
                                offset,
                            )
                        };

                        Ok(Target::StringChar {
                            source: target,
                            value: ch.into(),
                            index: offset,
                        })
                    }

                    // Range index on empty string - empty slice
                    Err(typ)
                        if (typ == std::any::type_name::<crate::ExclusiveRange>()
                            || typ == std::any::type_name::<crate::InclusiveRange>())
                            && s.is_empty() =>
                    {
                        let value = s.clone().into();
                        Ok(Target::StringSlice {
                            source: target,
                            value,
                            start: 0,
                            end: 0,
                            exclusive: true,
                        })
                    }

                    // Range index - slice
                    Err(typ) if typ == std::any::type_name::<crate::ExclusiveRange>() => {
                        // val_str[range]
                        let range = idx.read_lock::<crate::ExclusiveRange>().unwrap().clone();
                        let chars_count = s.chars().count();

                        let start = if range.start >= 0 {
                            range.start as usize
                        } else {
                            super::calc_index(chars_count, range.start, true, || {
                                ERR::ErrorStringBounds(chars_count, range.start, idx_pos).into()
                            })?
                        };
                        let end = if range.end >= 0 {
                            range.end as usize
                        } else {
                            super::calc_index(chars_count, range.end, true, || {
                                ERR::ErrorStringBounds(chars_count, range.end, idx_pos).into()
                            })
                            .unwrap_or(0)
                        };

                        let value = if start == 0 && end >= chars_count {
                            s.clone().into()
                        } else {
                            let take = end.saturating_sub(start);
                            s.chars().skip(start).take(take).collect::<String>().into()
                        };

                        Ok(Target::StringSlice {
                            source: target,
                            value,
                            start,
                            end,
                            exclusive: true,
                        })
                    }
                    Err(typ) if typ == std::any::type_name::<crate::InclusiveRange>() => {
                        // val_str[range]
                        let range = idx.read_lock::<crate::InclusiveRange>().unwrap().clone();
                        let chars_count = s.chars().count();

                        let start = if *range.start() >= 0 {
                            *range.start() as usize
                        } else {
                            super::calc_index(chars_count, *range.start(), true, || {
                                ERR::ErrorStringBounds(chars_count, *range.start(), idx_pos).into()
                            })?
                        };
                        let end = if *range.end() >= 0 {
                            *range.end() as usize
                        } else {
                            super::calc_index(chars_count, *range.end(), true, || {
                                ERR::ErrorStringBounds(chars_count, *range.end(), idx_pos).into()
                            })
                            .unwrap_or(0)
                        };

                        let value = if start == 0 && end >= chars_count - 1 {
                            s.clone().into()
                        } else {
                            let take = if end > start { end - start + 1 } else { 0 };
                            s.chars().skip(start).take(take).collect::<String>().into()
                        };

                        Ok(Target::StringSlice {
                            source: target,
                            value,
                            start,
                            end,
                            exclusive: false,
                        })
                    }

                    // Unsupported index type
                    Err(typ) => Err(self.make_type_mismatch_err::<crate::INT>(typ, idx_pos)),
                }
            }

            Dynamic(Union::Shared(..)) => {
                unreachable!("`get_indexed_mut` cannot handle shared values")
            }

            _ if use_indexers => self
                .call_indexer_get(global, caches, target, idx, op_pos)
                .map(Into::into),

            _ => Err(ERR::ErrorIndexingType(
                format!(
                    "{} [{}]",
                    self.map_type_name(target.type_name()),
                    self.map_type_name(idx.type_name())
                ),
                op_pos,
            )
            .into()),
        }
    }

    /// Evaluate a dot/index chain. Once it ends, a local a method call in
    /// it lent (`KEYWORD_LEND`) is plain again where nothing else holds it.
    pub(crate) fn eval_dot_index_chain(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        expr: &Expr,
        new_val: Option<(Dynamic, &OpAssignment)>,
    ) -> RawrResult {
        let result = self.eval_chain(
            global,
            caches,
            scope,
            this_ptr.as_deref_mut(),
            expr,
            new_val,
        );
        if let Expr::Index(x, ..) | Expr::Dot(x, ..) = expr {
            Self::end_chain_loans(scope, &mut this_ptr, &x.rhs);
        }
        result
    }

    /// `end_loans` of each method call's arguments in a chain's `rhs`.
    pub(crate) fn end_chain_loans(
        scope: &mut Scope,
        this_ptr: &mut Option<&mut Dynamic>,
        rhs: &Expr,
    ) {
        match rhs {
            Expr::MethodCall(x, ..) => {
                Self::end_loans(scope, this_ptr.as_deref_mut(), x.args.iter())
            }
            Expr::Index(x, ..) | Expr::Dot(x, ..) => {
                Self::end_chain_loans(scope, this_ptr, &x.lhs);
                Self::end_chain_loans(scope, this_ptr, &x.rhs);
            }
            _ => {}
        }
    }

    fn eval_chain(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        expr: &Expr,
        new_val: Option<(Dynamic, &OpAssignment)>,
    ) -> RawrResult {
        let BinaryExpr { rhs, .. } = match expr {
            Expr::Index(x, ..) => &**x,
            Expr::Dot(x, ..) => &**x,
            expr => unreachable!("Expr::Index or Expr::Dot expected but gets {:?}", expr),
        };

        let idx_values = &mut FnArgsVec::new();

        match (rhs, ChainType::from(expr)) {
            // Short-circuit for simple property access: {expr}.prop
            (Expr::Property(..), ChainType::Dotting) => (),
            (Expr::Property(..), ChainType::Indexing) => {
                unreachable!("unexpected Expr::Property for indexing")
            }
            // Short-circuit for indexing with literal: {expr}[1]
            (_, ChainType::Indexing) if rhs.get_literal_value(Some(global)).is_some() => {
                idx_values.push(rhs.get_literal_value(Some(global)).unwrap())
            }
            // Short-circuit for simple method call: {expr}.func()
            (Expr::MethodCall(x, ..), ChainType::Dotting) if x.args.is_empty() => (),
            // All other patterns - evaluate the arguments chain
            _ => {
                let this_ptr = this_ptr.as_deref_mut();
                self.eval_dot_index_chain_arguments(
                    global, caches, scope, this_ptr, expr, rhs, idx_values,
                )?
            }
        }

        self.walk_chain(
            global, caches, scope, this_ptr, expr, idx_values, new_val, None, None,
        )
    }

    /// Walk the chain `expr` with its operands evaluated already into
    /// `idx_values`, in the order `eval_dot_index_chain_arguments` leaves
    /// them. A chain whose start is an expression, not a local or `this`,
    /// starts at `start` when it is given, evaluated after the operands,
    /// as here; the slot engine gives it (`eval::slot`), and `slot`, what
    /// it knows of the chain.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn walk_chain(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        expr: &Expr,
        idx_values: &mut FnArgsVec<Dynamic>,
        new_val: Option<(Dynamic, &OpAssignment)>,
        start: Option<Dynamic>,
        slot: Option<Slotted>,
    ) -> RawrResult {
        let local = slot.and_then(|slot| slot.local);
        let BinaryExpr { lhs, rhs } = match expr {
            Expr::Index(x, ..) => &**x,
            Expr::Dot(x, ..) => &**x,
            expr => unreachable!("Expr::Index or Expr::Dot expected but gets {:?}", expr),
        };

        if new_val.is_none()
            && let Some(result) = self.lent_part_call(
                global,
                caches,
                scope,
                this_ptr.as_deref_mut(),
                lhs,
                expr,
                rhs,
                idx_values,
                slot,
            )?
        {
            return Ok(result);
        }

        match (lhs, new_val) {
            // this.??? or this[???]
            (Expr::ThisPtr(var_pos), new_val) => {
                self.track_operation(global, *var_pos)?;

                #[cfg(feature = "debugging")]
                self.dbg(global, caches, scope, this_ptr.as_deref_mut(), lhs)?;

                this_ptr.map_or_else(
                    || Err(ERR::ErrorUnboundThis(*var_pos).into()),
                    |this_ptr| {
                        let target = &mut this_ptr.try_into()?;
                        let scope = Some(scope);
                        let lent = ChainLent::this_held(target);
                        // Its steps further into the receiver show it
                        // through the root target, which they aren't lent.
                        #[cfg(feature = "debugging")]
                        let before = global
                            .debugger_mut()
                            .chain_this(std::ptr::from_ref(target.as_ref()));
                        let result = self.eval_dot_index_chain_raw(
                            lent, global, caches, scope, None, lhs, expr, target, rhs, idx_values,
                            new_val,
                        );
                        #[cfg(feature = "debugging")]
                        global.debugger_mut().unchain(before);
                        result
                    },
                )
            }
            // id.??? or id[???]
            (Expr::Variable(.., var_pos), new_val) => {
                self.track_operation(global, *var_pos)?;

                #[cfg(feature = "debugging")]
                self.dbg(global, caches, scope, this_ptr.as_deref_mut(), lhs)?;

                // The search borrows the scope and receiver through the
                // pointers the chain's calls are lent, so they stay the most
                // recent borrows while the chain runs (#540).
                let scope_ptr = std::ptr::NonNull::from(&mut *scope);
                let this_lent = this_ptr.map(std::ptr::NonNull::from);
                // SAFETY: the pointer is this function's own borrow of
                // `scope`, which nothing else uses while the target lives,
                // until the chain returns.
                let searched = unsafe { &mut *scope_ptr.as_ptr() };
                let target = &mut match local {
                    Some(index) => Target::try_from(searched.get_mut_by_index(index))?,
                    None => self.search_namespace(
                        global,
                        caches,
                        searched,
                        // SAFETY: as the scope's, this function's own
                        // borrow of `this_ptr`.
                        this_lent.map(|this| unsafe { &mut *this.as_ptr() }),
                        lhs,
                    )?,
                };
                let lent = ChainLent::local(scope_ptr, this_lent, target);
                // Its steps show the frame's locals through the scope the
                // search borrowed, which they aren't lent.
                #[cfg(feature = "debugging")]
                let before = global.debugger_mut().chain_scope(scope_ptr);
                let result = self.eval_dot_index_chain_raw(
                    lent, global, caches, None, None, lhs, expr, target, rhs, idx_values, new_val,
                );
                #[cfg(feature = "debugging")]
                global.debugger_mut().unchain(before);
                result
            }
            // {expr}.??? = ??? or {expr}[???] = ???
            (_, Some(..)) => unreachable!("cannot assign to an expression"),
            // {expr}.??? or {expr}[???]
            (lhs_expr, None) => {
                let value = match start {
                    Some(value) => value,
                    None => {
                        self.eval_expr(global, caches, scope, this_ptr.as_deref_mut(), lhs_expr)?
                    }
                };
                // A lent place (`KEYWORD_LEND`) stays its shared handle, so
                // a method whose future holds its receiver holds the place.
                let value = if crate::func::call::lent_local(lhs_expr).is_some() {
                    value
                } else {
                    value.flatten()
                };
                let item_ptr = &mut value.into();
                let scope = Some(scope);
                let lent = ChainLent::default();
                self.eval_dot_index_chain_raw(
                    lent, global, caches, scope, this_ptr, lhs_expr, expr, item_ptr, rhs,
                    idx_values, None,
                )
            }
        }
        .map(|(v, ..)| v)
    }

    /// `x[i].method(..)` (or `x[i][j]..`) of a local `x` that is shared (a
    /// closure captured it, or a stored `&mut` borrows a part of it), or
    /// `r.method(..)` and `r[i].method(..)` of the place a `&mut` reaches
    /// below a shared handle (`KEYWORD_THROUGH`, `KEYWORD_HELD`): the part
    /// is lent alone, a cell of its own for the call, so what the call runs
    /// reaches the root's other parts, as Rust's disjoint borrows of them
    /// allow (T178, D591.3, D1113). It is lent so where a closure is passed
    /// or the method is the program's own; a native method reaches nothing
    /// else. The part is moved into the cell and back, not copied. `None`
    /// for any other chain, which is evaluated as before.
    fn lent_part_call(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        root: &Expr,
        parent: &Expr,
        rhs: &Expr,
        idx_values: &mut FnArgsVec<Dynamic>,
        slot: Option<Slotted>,
    ) -> RawrResultOf<Option<Dynamic>> {
        let local = slot.and_then(|slot| slot.local);
        // The index steps down to the method call: `[i]`, then `[j]`, ..
        let mut steps = 0;
        let call = match parent {
            Expr::Dot(..) if matches!(rhs, Expr::MethodCall(..)) => parent,
            Expr::Index(..) => {
                let mut node = rhs;
                loop {
                    match node {
                        Expr::Index(x, ..) => {
                            steps += 1;
                            node = &x.rhs;
                        }
                        Expr::Dot(x, ..) if matches!(x.rhs, Expr::MethodCall(..)) => {
                            steps += 1;
                            break node;
                        }
                        _ => return Ok(None),
                    }
                }
            }
            _ => return Ok(None),
        };
        let Expr::Dot(dot, ..) = call else {
            return Ok(None);
        };
        let Expr::MethodCall(method, method_pos) = &dot.rhs else {
            return Ok(None);
        };
        if idx_values.len() < steps {
            return Ok(None);
        }
        let closure = idx_values.iter().any(Dynamic::is_fnptr);
        let indexes: FnArgsVec<Dynamic> = idx_values.iter().rev().take(steps).cloned().collect();
        let mut cell = {
            let mut target = match root {
                Expr::ThisPtr(..) => match this_ptr.as_deref_mut() {
                    Some(this) if this.is_shared() => Target::try_from(this)?,
                    _ => return Ok(None),
                },
                Expr::Variable(..) => match local {
                    Some(index) => Target::try_from(scope.get_mut_by_index(index))?,
                    None => {
                        self.search_namespace(global, caches, scope, this_ptr.as_deref_mut(), root)?
                    }
                },
                _ => return Ok(None),
            };
            // A whole shared local is lent as it is; a stored `&mut`'s
            // place is a part below its handle.
            let below = match &target {
                Target::SharedValue { .. } => !indexes.is_empty(),
                Target::SharedPart { .. } => true,
                _ => false,
            };
            if !below {
                return Ok(None);
            }
            let Some(part) = Self::part_at(target.as_mut(), &indexes) else {
                return Ok(None);
            };
            if !closure && !self.calls_script(global, method, part) {
                return Ok(None);
            }
            if !part.is_shared() {
                *part = part.take().into_shared();
            }
            part.clone()
        };
        idx_values.truncate(idx_values.len() - steps);
        let lent = ChainLent::default();
        let result = Target::try_from(&mut cell).and_then(|mut target| {
            // A slot body enters the script method its site resolved on the
            // lent part directly, as its own method calls on a local do.
            if slot.is_some()
                && let Some(value) = self.enter_resolved_method(
                    global,
                    caches,
                    method,
                    *method_pos,
                    &mut target,
                    idx_values,
                )?
            {
                return Ok((value, false));
            }
            self.eval_dot_index_chain_raw(
                lent,
                global,
                caches,
                Some(scope),
                None,
                root,
                call,
                &mut target,
                &dot.rhs,
                idx_values,
                None,
            )
        });
        drop(cell);
        // The part is plain again where it is, once nothing else holds it.
        let again = match (root, local) {
            (Expr::ThisPtr(..), _) => this_ptr.map(Target::try_from).transpose(),
            (_, Some(index)) => Target::try_from(scope.get_mut_by_index(index)).map(Some),
            (_, None) => self
                .search_namespace(global, caches, scope, this_ptr, root)
                .map(Some),
        };
        if let Ok(Some(mut target)) = again
            && let Some(part) = Self::part_at(target.as_mut(), &indexes)
        {
            part.unshare_if_unique();
        }
        result.map(|(value, _)| Some(value))
    }

    /// `call`, a method call on `target` whose arguments are the last of
    /// `idx_values`, entered directly when its site resolved it to a
    /// script method for `target`'s type, as `make_method_call` enters it:
    /// one level deeper, its arguments checked for a data race first.
    /// `None`, and `idx_values` as they were, for any other call.
    fn enter_resolved_method(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        call: &crate::ast::FnCallExpr,
        pos: Position,
        target: &mut Target,
        idx_values: &mut FnArgsVec<Dynamic>,
    ) -> RawrResultOf<Option<Dynamic>> {
        if call.hashes.is_native_only()
            || call.name == crate::engine::KEYWORD_FN_PTR_CALL
            || target.as_ref().is_map()
        {
            return Ok(None);
        }
        let receiver = target.as_mut().type_id();
        let Some(entry) = self.resolved_script(global, &call.site, Some(receiver)) else {
            return Ok(None);
        };
        let offset = idx_values.len() - call.args.len();
        let is_ref_mut = target.is_ref();
        let mut taken: FnArgsVec<&mut Dynamic> = std::iter::once(target.as_mut())
            .chain(idx_values[offset..].iter_mut())
            .collect();
        crate::func::call::ensure_no_data_race(&call.name, &taken, is_ref_mut)?;
        let (this, args) = taken.split_first_mut().expect("the receiver");
        let level = global.level;
        global.level += 1;
        let result = self.enter_script(global, caches, None, &entry, Some(&mut **this), args, pos);
        global.level = level;
        drop(taken);
        idx_values.truncate(offset);
        result.map(Some)
    }

    /// Whether `call`, a method call on `receiver`, calls one of the
    /// program's own functions, which may reach any place, and not a
    /// native one.
    fn calls_script(
        &self,
        global: &GlobalRuntimeState,
        call: &crate::ast::FnCallExpr,
        receiver: &Dynamic,
    ) -> bool {
        if call.hashes.is_native_only() {
            return false;
        }
        let hash = call.hashes.script();
        let typed =
            crate::func::calc_typed_method_hash(hash, self.map_type_name(receiver.type_name()));
        global.lib.iter().any(|module| {
            [typed, hash].into_iter().any(|hash| {
                module
                    .get_fn(hash)
                    .is_some_and(crate::func::RawrFunc::is_script)
            })
        })
    }

    /// The element or field of `value` that `indexes` reach, itself,
    /// through arrays and structs that are not shared (the part itself may
    /// be); `None` for any other value or index.
    fn part_at<'v>(mut value: &'v mut Dynamic, indexes: &[Dynamic]) -> Option<&'v mut Dynamic> {
        for index in indexes {
            if !value.is_array() && !value.is::<crate::types::nominal::Struct>() {
                return None;
            }
            let index = usize::try_from(index.as_int().ok()?).ok()?;
            value = value.part_mut(index)?;
        }
        Some(value)
    }

    /// Evaluate a chain of indexes and store the results in a [`FnArgsVec`].
    pub(crate) fn eval_dot_index_chain_arguments(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        mut this_ptr: Option<&mut Dynamic>,
        parent: &Expr,
        expr: &Expr,
        idx_values: &mut FnArgsVec<Dynamic>,
    ) -> RawrResultOf<()> {
        self.track_operation(global, expr.position())?;

        match (expr, ChainType::from(parent)) {
            (Expr::MethodCall(x, ..), ChainType::Dotting) => {
                debug_assert!(
                    !x.is_qualified(),
                    "method call in dot chain should not be namespace-qualified"
                );

                for expr in &*x.args {
                    let tp = this_ptr.as_deref_mut();
                    idx_values.push(self.call_arg(global, caches, scope, tp, expr)?);
                }
            }

            (Expr::Property(..), ChainType::Dotting) => (),

            (Expr::Index(x, ..) | Expr::Dot(x, ..), chain_type)
                if !parent.options().intersects(ASTFlags::BREAK) =>
            {
                let BinaryExpr { lhs, rhs, .. } = &**x;

                let mut _arg_values = FnArgsVec::new();

                // Evaluate in left-to-right order
                match (lhs, chain_type) {
                    (Expr::Property(..), ChainType::Dotting) => (),

                    (Expr::MethodCall(x, ..), ChainType::Dotting) => {
                        debug_assert!(
                            !x.is_qualified(),
                            "method call in dot chain should not be namespace-qualified"
                        );

                        for expr in &*x.args {
                            let tp = this_ptr.as_deref_mut();
                            _arg_values.push(self.call_arg(global, caches, scope, tp, expr)?);
                        }
                    }
                    (_, ChainType::Indexing) => {
                        _arg_values.push(
                            self.eval_expr(global, caches, scope, this_ptr.as_deref_mut(), lhs)?
                                .flatten(),
                        );
                    }
                    #[allow(unreachable_patterns)]
                    (expr, chain_type) => {
                        unreachable!("unknown {:?} expression: {:?}", chain_type, expr)
                    }
                }

                // Push in reverse order
                self.eval_dot_index_chain_arguments(
                    global, caches, scope, this_ptr, expr, rhs, idx_values,
                )?;

                idx_values.extend(_arg_values);
            }

            (_, ChainType::Indexing) => idx_values.push(
                self.eval_expr(global, caches, scope, this_ptr, expr)?
                    .flatten(),
            ),
            #[allow(unreachable_patterns)]
            (expr, chain_type) => unreachable!("unknown {:?} expression: {:?}", chain_type, expr),
        }

        Ok(())
    }

    /// Chain-evaluate a dot/index chain.
    /// Lend a method call in a chain what the code running the chain keeps
    /// its bindings in (#540): what the chain's start took, or the scope
    /// passed down the chain, and the receiver `this` passed down a chain
    /// on a value (#575), each taken here after its last use before the
    /// call. A call on a temporary value holds no binding, but one inside
    /// the receiver still borrows it.
    #[cfg(feature = "debugging")]
    fn lend_chain_call(
        &self,
        global: &mut GlobalRuntimeState,
        lent: ChainLent,
        scope: Option<&mut Scope>,
        this: Option<&mut Dynamic>,
        target: &Target,
    ) {
        let scope = lent
            .scope
            .map(std::ptr::NonNull::cast)
            .or_else(|| scope.map(std::ptr::NonNull::from));
        let held = if target.is_temp_value() && lent.root.is_none() {
            None
        } else {
            lent.held
        };
        let this = lent.this.or_else(|| this.map(std::ptr::NonNull::from));
        self.lend_bindings(global, scope, this, held);
    }

    // Without `debugging`, `lent` is empty and only passed down the chain.
    #[cfg_attr(not(feature = "debugging"), allow(clippy::only_used_in_recursion))]
    fn eval_dot_index_chain_raw(
        &self,
        lent: ChainLent,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: Option<&mut Scope>,
        mut this_ptr: Option<&mut Dynamic>,
        root: &Expr,
        parent: &Expr,
        target: &mut Target,
        rhs: &Expr,
        idx_values: &mut FnArgsVec<Dynamic>,
        new_val: Option<(Dynamic, &OpAssignment)>,
    ) -> RawrResultOf<(Dynamic, bool)> {
        let mut b;
        let mut s = scope;

        macro_rules! x {
            ($var:ident, $base:ident) => {{
                if $var.is_none() {
                    $base = Scope::new();
                    $var = Some(&mut $base);
                }
                $var.as_deref_mut().unwrap()
            }};
        }

        // The receiver a step inside the chain shows a debugger: the one
        // passed down, else what the chain took of it (`ChainLent::step_this`).
        #[cfg(feature = "debugging")]
        macro_rules! seen {
            ($this:expr) => {
                $this.or_else(|| lent.step_this(target))
            };
        }

        let is_ref_mut = target.is_ref();
        let op_pos = parent.position();

        match ChainType::from(parent) {
            ChainType::Indexing => {
                let pos = rhs.start_position();

                match (rhs, new_val) {
                    // xxx[idx].expr... | xxx[idx][expr]...
                    (Expr::Dot(x, ..) | Expr::Index(x, ..), new_val)
                        if !parent.options().intersects(ASTFlags::BREAK) =>
                    {
                        #[cfg(feature = "debugging")]
                        if !reported(root, parent, new_val.is_some()) {
                            self.dbg(
                                global,
                                caches,
                                x!(s, b),
                                seen!(this_ptr.as_deref_mut()),
                                parent,
                            )?;
                        }

                        let idx_val = &mut idx_values.pop().unwrap();
                        let mut idx_val_for_setter = idx_val.clone();
                        let idx_pos = x.lhs.start_position();

                        if let Some(place) = crate::place::get(target.as_ref()) {
                            let mut result = None;
                            let mut new_val = new_val;
                            let _ = place.with(
                                crate::place::Operation::Element {
                                    mutable: place.is_mutable(),
                                },
                                &mut [idx_val.clone()],
                                &mut |child| {
                                    let mut child = Target::TempValue(child);
                                    let evaluated = self.eval_dot_index_chain_raw(
                                        lent,
                                        global,
                                        caches,
                                        s.as_deref_mut(),
                                        this_ptr.as_deref_mut(),
                                        root,
                                        rhs,
                                        &mut child,
                                        &x.rhs,
                                        idx_values,
                                        new_val.take(),
                                    )?;
                                    result = Some(evaluated);
                                    Ok(Dynamic::UNIT)
                                },
                            )?;
                            return result.ok_or_else(|| {
                                ERR::ErrorRuntime(
                                    "native element continuation was not entered".into(),
                                    op_pos,
                                )
                                .into()
                            });
                        }

                        let (try_setter, result) = {
                            let obj = target.as_mut();

                            let mut target_guard;
                            let obj = if obj.is_shared() {
                                target_guard = obj.write_lock::<Dynamic>().unwrap();
                                &mut *target_guard
                            } else {
                                obj
                            };

                            let tp = this_ptr.as_deref_mut();
                            let new_scope = x!(s, b);
                            let mut item = self.get_indexed_mut(
                                global, caches, new_scope, tp, obj, idx_val, idx_pos, op_pos,
                                false, true,
                            )?;
                            let is_item_temp_val = item.is_temp_value();
                            let item_ptr = &mut item;

                            match self.eval_dot_index_chain_raw(
                                lent, global, caches, s, this_ptr, root, rhs, item_ptr, &x.rhs,
                                idx_values, new_val,
                            ) {
                                Ok((result, true)) if is_item_temp_val => {
                                    (Some(item.take_or_clone()), (result, true))
                                }
                                Ok(result) => (None, result),
                                Err(err) => return Err(err),
                            }
                        };

                        if let Some(mut new_val) = try_setter {
                            // Try to call index setter if value is changed
                            let target = target.as_mut();
                            let idx = &mut idx_val_for_setter;
                            let new_val = &mut new_val;
                            // The return value of a indexer setter (usually `()`) is thrown away and not used.
                            let _ = self
                                .call_indexer_set(
                                    global, caches, target, idx, new_val, is_ref_mut, op_pos,
                                )
                                .or_else(|e| match *e {
                                    ERR::ErrorIndexingType(..) => Ok((Dynamic::UNIT, false)),
                                    _ => Err(e),
                                })?;
                        }

                        Ok(result)
                    }
                    // xxx[rhs] op= new_val
                    (_, Some((new_val, op_info))) => {
                        #[cfg(feature = "debugging")]
                        self.dbg(
                            global,
                            caches,
                            x!(s, b),
                            seen!(this_ptr.as_deref_mut()),
                            parent,
                        )?;

                        let obj = target.as_mut();

                        let mut target_guard;
                        let obj = if obj.is_shared() {
                            target_guard = obj.write_lock::<Dynamic>().unwrap();
                            &mut *target_guard
                        } else {
                            obj
                        };

                        let new_scope = x!(s, b);
                        let idx_val = &mut idx_values.pop().unwrap();
                        let idx = &mut idx_val.clone();
                        if let Some(place) = crate::place::get(obj) {
                            // The element's own place, given back after a
                            // swap through it, is already where it is.
                            if !op_info.is_op_assignment()
                                && let Some(incoming) = crate::place::get(&new_val)
                                && let Ok(at) = idx_val.as_int()
                                && let Ok(at) = usize::try_from(at)
                                && place.project(at)?.same_storage(&incoming)
                            {
                                return Ok((Dynamic::UNIT, true));
                            }
                            if !op_info.is_op_assignment() {
                                let _ = place.invoke(
                                    crate::place::Operation::Set,
                                    &mut [idx_val.clone(), new_val],
                                )?;
                                return Ok((Dynamic::UNIT, true));
                            }
                            let mut incoming = Some(new_val);
                            let _ = place.with(
                                crate::place::Operation::Element { mutable: true },
                                &mut [idx_val.clone()],
                                &mut |child| {
                                    let mut child = Target::TempValue(child);
                                    self.eval_op_assignment(
                                        global,
                                        caches,
                                        op_info,
                                        root,
                                        &mut child,
                                        incoming.take().expect("one element continuation"),
                                    )?;
                                    Ok(Dynamic::UNIT)
                                },
                            )?;
                            return Ok((Dynamic::UNIT, true));
                        }
                        let try_setter = match self.get_indexed_mut(
                            global, caches, new_scope, this_ptr, obj, idx, pos, op_pos, true, false,
                        ) {
                            // Indexed value is not a temp value - update directly
                            Ok(ref mut item_ptr) => {
                                self.eval_op_assignment(
                                    global, caches, op_info, root, item_ptr, new_val,
                                )?;
                                self.check_data_size(item_ptr.as_ref(), op_info.position())?;
                                None
                            }
                            // Indexed value cannot be referenced - use indexer
                            Err(err) if matches!(*err, ERR::ErrorIndexingType(..)) => Some(new_val),
                            // Any other error
                            Err(err) => return Err(err),
                        };

                        if let Some(mut new_val) = try_setter {
                            // Is this an op-assignment?
                            if op_info.is_op_assignment() {
                                let idx = &mut idx_val.clone();

                                // Call the index getter to get the current value
                                if let Ok(val) =
                                    self.call_indexer_get(global, caches, obj, idx, op_pos)
                                {
                                    let mut val = val.into();
                                    // Run the op-assignment
                                    self.eval_op_assignment(
                                        global, caches, op_info, root, &mut val, new_val,
                                    )?;
                                    // Replace new value
                                    new_val = val.take_or_clone();
                                    self.check_data_size(&new_val, op_info.position())?;
                                }
                            }

                            // Try to call index setter
                            let new_val = &mut new_val;
                            // The return value of a indexer setter (usually `()`) is thrown away and not used.
                            let _ = self.call_indexer_set(
                                global, caches, obj, idx_val, new_val, is_ref_mut, op_pos,
                            )?;
                        }

                        Ok((Dynamic::UNIT, true))
                    }
                    // xxx[rhs]
                    (_, None) => {
                        #[cfg(feature = "debugging")]
                        if !reported(root, parent, false) {
                            self.dbg(
                                global,
                                caches,
                                x!(s, b),
                                seen!(this_ptr.as_deref_mut()),
                                parent,
                            )?;
                        }

                        let obj = target.as_mut();

                        let mut target_guard;
                        let obj = if obj.is_shared() {
                            target_guard = obj.write_lock::<Dynamic>().unwrap();
                            &mut *target_guard
                        } else {
                            obj
                        };

                        let new_scope = x!(s, b);
                        let idx_val = &mut idx_values.pop().unwrap();

                        // `v[i]` of a native sequence: a copy of a `Copy`
                        // element, or the element's own place (D651).
                        if let Some(place) = crate::place::get(obj) {
                            return place.element(idx_val).map(|value| (value, false));
                        }
                        // A struct's field is read through the fields its
                        // copies share, so reading it copies none of them.
                        if let Union::Struct(value, ..) = &obj.0
                            && let Some(field) = idx_val
                                .as_int()
                                .ok()
                                .and_then(|index| usize::try_from(index).ok())
                                .and_then(|slot| value.fields().get(slot))
                        {
                            self.track_operation(global, Position::NONE)?;
                            return Ok((field.clone(), false));
                        }
                        self.get_indexed_mut(
                            global, caches, new_scope, this_ptr, obj, idx_val, pos, op_pos, false,
                            true,
                        )
                        .map(|v| (v.take_or_clone(), false))
                    }
                }
            }

            ChainType::Dotting => {
                match (rhs, new_val, target.as_ref().is_map()) {
                    // xxx.fn_name(...) = ???
                    (Expr::MethodCall(..), Some(..), ..) => {
                        unreachable!("method call cannot be assigned to")
                    }
                    // xxx.fn_name(arg_expr_list)
                    (Expr::MethodCall(x, pos), None, ..) => {
                        debug_assert!(
                            !x.is_qualified(),
                            "method call in dot chain should not be namespace-qualified"
                        );

                        #[cfg(feature = "debugging")]
                        let reset = self.dbg_reset(
                            global,
                            caches,
                            x!(s, b),
                            seen!(this_ptr.as_deref_mut()),
                            rhs,
                        )?;
                        #[cfg(feature = "debugging")]
                        defer! { global if Some(reset) => move |g| g.debugger_mut().reset_status(reset) }

                        let crate::ast::FnCallExpr {
                            name,
                            hashes,
                            args,
                            site,
                            ..
                        } = &**x;

                        // Truncate the index values upon exit
                        defer! { idx_values => truncate; let offset = idx_values.len() - args.len(); }

                        let call_args = &mut idx_values[offset..];
                        let arg1_pos = args.first().map_or(Position::NONE, Expr::position);

                        #[cfg(feature = "debugging")]
                        self.lend_chain_call(
                            global,
                            lent,
                            s.as_deref_mut(),
                            this_ptr.as_deref_mut(),
                            target,
                        );
                        let result = self.make_method_call(
                            global,
                            caches,
                            name,
                            *hashes,
                            Some(site),
                            target,
                            call_args,
                            arg1_pos,
                            *pos,
                        );
                        #[cfg(feature = "debugging")]
                        self.unlend_bindings(global);
                        result
                    }
                    // {xxx:map}.id op= ???
                    (Expr::Property(x, pos), Some((new_val, op_info)), true) => {
                        #[cfg(feature = "debugging")]
                        self.dbg(
                            global,
                            caches,
                            x!(s, b),
                            seen!(this_ptr.as_deref_mut()),
                            rhs,
                        )?;

                        let index = &mut x.2.clone().into();
                        {
                            let obj = target.as_mut();

                            let mut target_guard;
                            let obj = if obj.is_shared() {
                                target_guard = obj.write_lock::<Dynamic>().unwrap();
                                &mut *target_guard
                            } else {
                                obj
                            };

                            let new_scope = x!(s, b);

                            let item = &mut self.get_indexed_mut(
                                global, caches, new_scope, this_ptr, obj, index, *pos, op_pos,
                                true, false,
                            )?;
                            self.eval_op_assignment(global, caches, op_info, root, item, new_val)?;
                        }
                        self.check_data_size(target.source(), op_info.position())?;
                        Ok((Dynamic::UNIT, true))
                    }
                    // {xxx:map}.id
                    (Expr::Property(x, pos), None, true) => {
                        #[cfg(feature = "debugging")]
                        self.dbg(
                            global,
                            caches,
                            x!(s, b),
                            seen!(this_ptr.as_deref_mut()),
                            rhs,
                        )?;

                        let obj = target.as_mut();

                        let mut target_guard;
                        let obj = if obj.is_shared() {
                            target_guard = obj.write_lock::<Dynamic>().unwrap();
                            &mut *target_guard
                        } else {
                            obj
                        };

                        let index = &mut x.2.clone().into();
                        let new_scope = x!(s, b);

                        let item = self.get_indexed_mut(
                            global, caches, new_scope, this_ptr, obj, index, *pos, op_pos, false,
                            false,
                        )?;
                        Ok((item.take_or_clone(), false))
                    }
                    // xxx.id op= ???
                    (Expr::Property(x, pos), Some((mut new_val, op_info)), false) => {
                        #[cfg(feature = "debugging")]
                        self.dbg(global, caches, x!(s, b), seen!(this_ptr), rhs)?;

                        let ((getter, hash_get), (setter, hash_set), name) = &**x;

                        if op_info.is_op_assignment() {
                            let args = &mut [target.as_mut()];

                            let (mut orig_val, ..) = self
                                .exec_native_fn_call(
                                    global, caches, getter, None, *hash_get, None, args,
                                    is_ref_mut, false, false, *pos,
                                )
                                .or_else(|err| match *err {
                                    // Try an indexer if property does not exist
                                    ERR::ErrorDotExpr(..) => {
                                        let target = target.as_mut();
                                        let mut prop = name.into();
                                        self.call_indexer_get(
                                            global, caches, target, &mut prop, op_pos,
                                        )
                                        .map(|r| (r, false))
                                        .map_err(|e| {
                                            match *e {
                                                ERR::ErrorIndexingType(..) => err,
                                                _ => e,
                                            }
                                        })
                                    }
                                    _ => Err(err),
                                })?;

                            {
                                let orig_val = &mut (&mut orig_val).try_into()?;

                                self.eval_op_assignment(
                                    global, caches, op_info, root, orig_val, new_val,
                                )?;
                            }

                            new_val = orig_val;
                        }

                        let args = &mut [target.as_mut(), &mut new_val];

                        self.exec_native_fn_call(
                            global, caches, setter, None, *hash_set, None, args, is_ref_mut, false,
                            false, *pos,
                        )
                        .or_else(|err| match *err {
                            // Try an indexer if property does not exist
                            ERR::ErrorDotExpr(..) => {
                                let target = target.as_mut();
                                let idx = &mut name.into();
                                let new_val = &mut new_val;
                                self.call_indexer_set(
                                    global, caches, target, idx, new_val, is_ref_mut, op_pos,
                                )
                                .map_err(|e| match *e {
                                    ERR::ErrorIndexingType(..) => err,
                                    _ => e,
                                })
                            }
                            _ => Err(err),
                        })
                    }
                    // xxx.id
                    (Expr::Property(x, pos), None, false) => {
                        #[cfg(feature = "debugging")]
                        self.dbg(global, caches, x!(s, b), seen!(this_ptr), rhs)?;

                        let ((getter, hash_get), _, name) = &**x;
                        let args = &mut [target.as_mut()];

                        self.exec_native_fn_call(
                            global, caches, getter, None, *hash_get, None, args, is_ref_mut, false,
                            false, *pos,
                        )
                        .map_or_else(
                            |err| match *err {
                                // Try an indexer if property does not exist
                                ERR::ErrorDotExpr(..) => {
                                    let target = target.as_mut();
                                    let mut prop = name.into();
                                    self.call_indexer_get(global, caches, target, &mut prop, op_pos)
                                        .map(|r| (r, false))
                                        .map_err(|e| match *e {
                                            ERR::ErrorIndexingType(..) => err,
                                            _ => e,
                                        })
                                }
                                _ => Err(err),
                            },
                            // Assume getters are always pure
                            |(v, ..)| Ok((v, false)),
                        )
                    }
                    // {xxx:map}.sub_lhs[expr] | {xxx:map}.sub_lhs.expr
                    (Expr::Index(x, ..) | Expr::Dot(x, ..), new_val, true) => {
                        let _node = &x.lhs;
                        let mut _tp = this_ptr.as_deref_mut();
                        let mut target_guard;

                        let item = &mut match x.lhs {
                            Expr::Property(ref p, pos) => {
                                #[cfg(feature = "debugging")]
                                self.dbg(
                                    global,
                                    caches,
                                    x!(s, b),
                                    seen!(_tp.as_deref_mut()),
                                    _node,
                                )?;

                                let obj = target.as_mut();

                                let obj = if obj.is_shared() {
                                    target_guard = obj.write_lock::<Dynamic>().unwrap();
                                    &mut *target_guard
                                } else {
                                    obj
                                };

                                let new_scope = x!(s, b);
                                let index = &mut p.2.clone().into();

                                self.get_indexed_mut(
                                    global, caches, new_scope, _tp, obj, index, pos, op_pos, false,
                                    true,
                                )?
                            }
                            // {xxx:map}.fn_name(arg_expr_list)[expr] | {xxx:map}.fn_name(arg_expr_list).expr
                            Expr::MethodCall(ref x, pos) => {
                                debug_assert!(
                                    !x.is_qualified(),
                                    "method call in dot chain should not be namespace-qualified"
                                );

                                #[cfg(feature = "debugging")]
                                let reset = self.dbg_reset(
                                    global,
                                    caches,
                                    x!(s, b),
                                    seen!(_tp.as_deref_mut()),
                                    _node,
                                )?;
                                #[cfg(feature = "debugging")]
                                defer! { global if Some(reset) => move |g| g.debugger_mut().reset_status(reset) }

                                let crate::ast::FnCallExpr {
                                    name,
                                    hashes,
                                    args,
                                    site,
                                    ..
                                } = &**x;

                                // Truncate the index values upon exit
                                defer! { idx_values => truncate; let offset = idx_values.len() - args.len(); }

                                let call_args = &mut idx_values[offset..];
                                let arg1_pos = args.first().map_or(Position::NONE, Expr::position);

                                #[cfg(feature = "debugging")]
                                self.lend_chain_call(global, lent, s.as_deref_mut(), _tp, target);
                                let result = self.make_method_call(
                                    global,
                                    caches,
                                    name,
                                    *hashes,
                                    Some(site),
                                    target,
                                    call_args,
                                    arg1_pos,
                                    pos,
                                );
                                #[cfg(feature = "debugging")]
                                self.unlend_bindings(global);
                                result?.0.into()
                            }
                            // Others - syntax error
                            ref expr => unreachable!("invalid dot expression: {:?}", expr),
                        };

                        self.eval_dot_index_chain_raw(
                            lent, global, caches, s, this_ptr, root, rhs, item, &x.rhs, idx_values,
                            new_val,
                        )
                    }
                    // xxx.sub_lhs[expr] | xxx.sub_lhs.expr
                    (Expr::Index(x, ..) | Expr::Dot(x, ..), new_val, ..) => {
                        let _node = &x.lhs;
                        let mut _this_ptr = this_ptr;
                        #[cfg_attr(not(feature = "debugging"), allow(unused_mut))]
                        let mut _tp = _this_ptr.as_deref_mut();

                        match x.lhs {
                            // xxx.prop[expr] | xxx.prop.expr
                            Expr::Property(ref p, pos) => {
                                #[cfg(feature = "debugging")]
                                self.dbg(global, caches, x!(s, b), seen!(_tp), _node)?;

                                let ((getter, hash_get), (setter, hash_set), name) = &**p;
                                let args = &mut [target.as_mut()];

                                // Assume getters are always pure
                                let (mut val, ..) = self
                                    .exec_native_fn_call(
                                        global, caches, getter, None, *hash_get, None, args,
                                        is_ref_mut, false, false, pos,
                                    )
                                    .or_else(|err| match *err {
                                        // Try an indexer if property does not exist
                                        ERR::ErrorDotExpr(..) => {
                                            let target = target.as_mut();
                                            let mut prop = name.into();
                                            self.call_indexer_get(
                                                global, caches, target, &mut prop, op_pos,
                                            )
                                            .map(|r| (r, false))
                                            .map_err(
                                                |e| match *e {
                                                    ERR::ErrorIndexingType(..) => err,
                                                    _ => e,
                                                },
                                            )
                                        }
                                        _ => Err(err),
                                    })?;

                                let val = &mut (&mut val).try_into()?;

                                let (result, may_be_changed) = self.eval_dot_index_chain_raw(
                                    lent, global, caches, s, _this_ptr, root, rhs, val, &x.rhs,
                                    idx_values, new_val,
                                )?;

                                // Feed the value back via a setter just in case it has been updated
                                if may_be_changed {
                                    // Re-use args because the first &mut parameter will not be consumed
                                    let args = &mut [target.as_mut(), val.as_mut()];

                                    // The return value is thrown away and not used.
                                    let _ = self
                                        .exec_native_fn_call(
                                            global, caches, setter, None, *hash_set, None, args,
                                            is_ref_mut, false, false, pos,
                                        )
                                        .or_else(|err| match *err {
                                            // Try an indexer if property does not exist
                                            ERR::ErrorDotExpr(..) => {
                                                let target = target.as_mut();
                                                let idx = &mut name.into();
                                                let new_val = val.as_mut();
                                                self.call_indexer_set(
                                                    global, caches, target, idx, new_val,
                                                    is_ref_mut, op_pos,
                                                )
                                                .or_else(|e| match *e {
                                                    // If there is no setter, no need to feed it
                                                    // back because the property is read-only
                                                    ERR::ErrorIndexingType(..) => {
                                                        Ok((Dynamic::UNIT, false))
                                                    }
                                                    _ => Err(e),
                                                })
                                            }
                                            _ => Err(err),
                                        })?;
                                }

                                Ok((result, may_be_changed))
                            }
                            // xxx.fn_name(arg_expr_list)[expr] | xxx.fn_name(arg_expr_list).expr
                            Expr::MethodCall(ref f, pos) => {
                                debug_assert!(
                                    !f.is_qualified(),
                                    "method call in dot chain should not be namespace-qualified"
                                );

                                let val = {
                                    #[cfg(feature = "debugging")]
                                    let reset = self.dbg_reset(
                                        global,
                                        caches,
                                        x!(s, b),
                                        seen!(_tp.as_deref_mut()),
                                        _node,
                                    )?;
                                    #[cfg(feature = "debugging")]
                                    defer! { global if Some(reset) => move |g| g.debugger_mut().reset_status(reset) }

                                    let crate::ast::FnCallExpr {
                                        name,
                                        hashes,
                                        args,
                                        site,
                                        ..
                                    } = &**f;

                                    // Truncate the index values upon exit
                                    defer! { idx_values => truncate; let offset = idx_values.len() - args.len(); }

                                    let call_args = &mut idx_values[offset..];
                                    let pos1 = args.first().map_or(Position::NONE, Expr::position);

                                    #[cfg(feature = "debugging")]
                                    self.lend_chain_call(
                                        global,
                                        lent,
                                        s.as_deref_mut(),
                                        _tp,
                                        target,
                                    );
                                    let result = self.make_method_call(
                                        global,
                                        caches,
                                        name,
                                        *hashes,
                                        Some(site),
                                        target,
                                        call_args,
                                        pos1,
                                        pos,
                                    );
                                    #[cfg(feature = "debugging")]
                                    self.unlend_bindings(global);
                                    result?.0
                                };

                                let val = &mut val.into();

                                self.eval_dot_index_chain_raw(
                                    lent, global, caches, s, _this_ptr, root, rhs, val, &x.rhs,
                                    idx_values, new_val,
                                )
                            }
                            // Others - syntax error
                            ref expr => unreachable!("invalid dot expression: {:?}", expr),
                        }
                    }
                    // Syntax error
                    (expr, ..) => unreachable!("invalid chaining expression: {:?}", expr),
                }
            }
        }
    }
}

/// What the slot engine knows of a chain it walks (`Engine::walk_chain`).
#[derive(Clone, Copy)]
pub(crate) struct Slotted {
    /// The index in the scope of the local the chain starts at, which no
    /// search finds again.
    pub(crate) local: Option<usize>,
}
