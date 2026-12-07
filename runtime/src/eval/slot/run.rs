//! Running a function's slot instructions.
//!
//! Each instruction does what the tree-walker does for the node it came
//! from, through the same helpers, on values the engine evaluated itself:
//! a call goes through `exec_fn_call`, an operator through the built-in
//! operators or `exec_fn_call`, a chain through `walk_chain`. `Dynamic`
//! stays the value at every boundary.

use super::code::{
    Call, Case, Chain, Code, Fields, First, For, Loans, Method, Next, Op, Operator, Part, Root,
    Scalar, Tag, Unwind,
};
use crate::eval::{Caches, GlobalRuntimeState, Target};
use crate::func::get_builtin_binary_op_fn;
use crate::types::dynamic::{AccessMode, Union};
use crate::{Dynamic, Engine, FnArgsVec, RawrResult, RawrResultOf, Scope, ERR, INT};
use smallvec::SmallVec;

/// Where a run stopped.
enum Exit {
    /// At the end of its range, its value on top.
    End,
    /// At a `return`.
    Return(Dynamic),
    /// At a jump out of its range.
    Jump(usize),
}

/// A running function's state beside its scope.
struct Frame<'f, 's, 't> {
    scope: &'f mut Scope<'s>,
    this: Option<&'t mut Dynamic>,
    /// Where the function's first parameter is in the scope.
    base: usize,
    /// The operand stack, one an ended frame left (`Caches::take_operands`).
    values: Vec<Dynamic>,
    iterations: SmallVec<[Iteration; 2]>,
    blocks: SmallVec<[Saved; 8]>,
}

/// A running `for` loop.
struct Iteration {
    items: Box<dyn Iterator<Item = RawrResultOf<Dynamic>>>,
    index: INT,
}

/// What a block's end restores, as `eval_stmt_block` restores it.
struct Saved {
    always_search_scope: bool,
    imports: usize,
    caches: usize,
}

impl Frame<'_, '_, '_> {
    fn local(&mut self, slot: usize) -> &mut Dynamic {
        self.scope.get_mut_by_index(self.base + slot)
    }

    fn pop(&mut self) -> Dynamic {
        self.values.pop().expect("a value the lowering left")
    }

    fn enter(&mut self, global: &mut GlobalRuntimeState, caches: &Caches) {
        self.blocks.push(Saved {
            always_search_scope: global.always_search_scope,
            imports: global.num_imports(),
            caches: caches.fn_resolution_caches_len(),
        });
        global.scope_level += 1;
    }

    /// End the blocks entered after the first `count`.
    fn leave_to(&mut self, global: &mut GlobalRuntimeState, caches: &mut Caches, count: usize) {
        while self.blocks.len() > count {
            let saved = self.blocks.pop().expect("checked");
            global.scope_level -= 1;
            global.truncate_imports(saved.imports);
            global.always_search_scope = saved.always_search_scope;
            caches.rewind_fn_resolution_caches(saved.caches);
        }
    }
}

impl Engine {
    /// Run `code`, the body of a function whose parameters are in `scope`
    /// from `base` on.
    pub(crate) fn run_slot(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        scope: &mut Scope,
        this_ptr: Option<&mut Dynamic>,
        code: &Code,
        base: usize,
    ) -> RawrResult {
        let mut frame = Frame {
            scope,
            this: this_ptr,
            base,
            values: caches.take_operands(),
            iterations: SmallVec::new(),
            blocks: SmallVec::new(),
        };
        let ran = self.execute(global, caches, &mut frame, code, 0, code.ops.len());
        frame.leave_to(global, caches, 0);
        let value = match ran {
            Ok(Exit::End) => Ok(frame.pop()),
            Ok(Exit::Return(value)) => Ok(value),
            Ok(Exit::Jump(..)) => unreachable!("a jump out of the body"),
            Err(error) => Err(error),
        };
        caches.keep_operands(std::mem::take(&mut frame.values));
        value
    }

    /// Run `code` from `start` until `end`, or a `return` or a jump out of
    /// that range.
    fn execute(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        code: &Code,
        start: usize,
        end: usize,
    ) -> RawrResultOf<Exit> {
        let mut pc = start;
        // A debugger registered while this frame runs stops it at each
        // statement from the next call or loop on.
        #[cfg(feature = "debugging")]
        let mut debugging = self.is_debugger_registered();
        while pc < end {
            #[cfg(feature = "debugging")]
            if debugging && let Some(node) = &code.steps[pc] {
                self.step(global, caches, frame, node)?;
            }
            let op = &code.ops[pc];
            pc += 1;
            match op {
                Op::Const(value) => frame.values.push(value.clone()),
                Op::Local { slot, flatten } => {
                    // A plain local is copied where it is; a shared one is
                    // read through its lock, as a variable is.
                    let local = frame.local(*slot);
                    let value = if local.is_shared() {
                        Target::try_from(local)?.take_or_clone()
                    } else {
                        local.clone()
                    };
                    frame.values.push(flattened(value, *flatten));
                }
                Op::This { pos, flatten } => {
                    let this = frame.this.as_deref().ok_or(ERR::ErrorUnboundThis(*pos))?;
                    let value = this.clone();
                    frame.values.push(flattened(value, *flatten));
                }
                Op::MoveLocal(slot) => {
                    let value = moved(Target::try_from(frame.local(*slot))?);
                    frame.values.push(value);
                }
                Op::MovePlace(expr) => {
                    let value = moved(Self::place(frame, expr)?);
                    frame.values.push(value);
                }
                Op::Place { expr, flatten } => {
                    let value = Self::place(frame, expr)?.take_or_clone();
                    frame.values.push(flattened(value, *flatten));
                }
                Op::Closure(value) => {
                    let mut value = (**value).clone();
                    if let Some(mut pointer) = value.write_lock::<crate::FnPtr>() {
                        pointer.env = Some(crate::Shared::new((&*global).into()));
                    }
                    frame.values.push(value);
                }
                Op::Share(slots) => {
                    for &slot in slots {
                        let local = frame.local(slot);
                        if !local.is_shared() {
                            *local = local.take().into_shared();
                        }
                    }
                }
                Op::Locate { layout, pos } => {
                    let at = frame.values.len() - layout.len();
                    let mut evaluated: FnArgsVec<Dynamic> = frame.values.drain(at..).collect();
                    let steps = layout
                        .iter()
                        .map(|&k| std::mem::take(&mut evaluated[k]))
                        .collect();
                    let start = frame.pop();
                    frame.values.push(Self::locate(start, steps, *pos)?);
                }
                Op::CurryOf(pos) => {
                    let value = frame.pop();
                    let pointer = value.try_cast_result::<crate::FnPtr>().map_err(|value| {
                        self.make_type_mismatch_err::<crate::FnPtr>(
                            self.map_type_name(value.type_name()),
                            *pos,
                        )
                    })?;
                    frame.values.push(pointer.into());
                }
                Op::Curry(count) => {
                    let at = frame.values.len() - count;
                    let curried: FnArgsVec<Dynamic> = frame.values.drain(at..).collect();
                    let mut pointer = frame.pop().cast::<crate::FnPtr>();
                    for value in curried {
                        pointer.add_curry(value);
                    }
                    frame.values.push(pointer.into());
                }
                Op::SharePath(pos) => {
                    let path = frame.pop();
                    let this = frame.this.as_deref_mut();
                    let handle = Self::share_path(frame.scope, this, &path, *pos)?;
                    frame.values.push(handle);
                }
                Op::RefPath(pos) => {
                    let path = frame.pop();
                    let this = frame.this.as_deref_mut();
                    let reference = Self::reference_path(frame.scope, this, path, *pos)?;
                    frame.values.push(reference);
                }
                Op::MoveThis(pos) => {
                    let this = frame
                        .this
                        .as_deref_mut()
                        .ok_or(ERR::ErrorUnboundThis(*pos))?;
                    let mut value = std::mem::take(this);
                    value.set_access_mode(AccessMode::ReadWrite);
                    frame.values.push(value.flatten());
                }
                Op::MovePart { place, part, skip } => {
                    let moved = match part {
                        Some(part) => Self::part_place(frame, part)
                            .and_then(|place| crate::func::call::take_part(place, &part.slots)),
                        None => {
                            let this = frame.this.as_deref_mut();
                            Self::move_part(frame.scope, this, place)
                        }
                    };
                    if let Some(value) = moved {
                        frame.values.push(value.flatten());
                        pc = *skip;
                    }
                }
                Op::Lend { place, part, skip } => {
                    let lent = match part {
                        Some(part) => Self::part_place(frame, part)
                            .and_then(|place| crate::func::call::share_part(place, &part.slots)),
                        None => {
                            let this = frame.this.as_deref_mut();
                            Self::lend_place(frame.scope, this, place)
                        }
                    };
                    if let Some(handle) = lent {
                        frame.values.push(handle);
                        pc = *skip;
                    }
                }
                Op::Flatten => {
                    let top = frame.values.last_mut().expect("a value the lowering left");
                    if top.is_shared() {
                        *top = std::mem::take(top).flatten();
                    }
                }
                Op::Discard => {
                    let value = frame.pop();
                    drop(crate::scope::settle(value)?);
                }
                Op::Intern => {
                    let value = frame.pop();
                    frame.values.push(self.intern_string(value));
                }
                Op::Pop => drop(frame.pop()),
                Op::Nip => {
                    let at = frame.values.len() - 2;
                    drop(frame.values.remove(at));
                }
                Op::Array(count) => {
                    let at = frame.values.len() - count;
                    let items = frame.values.drain(at..).collect();
                    frame.values.push(Dynamic::from_array(items));
                }
                Op::Binary(operator) => {
                    if let Some(scalar) = operator.scalar
                        && let Some(value) = Self::scalar(frame, scalar, operator.pos)
                    {
                        frame.values.push(value?);
                        continue;
                    }
                    let value = self.binary(global, caches, frame, operator)?;
                    frame.values.push(flattened(value, operator.flatten));
                    #[cfg(feature = "debugging")]
                    self.recheck_debugger(&mut debugging);
                }
                Op::Narrow(narrow) => {
                    let top = frame.values.last_mut().expect("a value the lowering left");
                    *top = crate::std_value::narrow::narrow(top, narrow.code, &narrow.message)
                        .map_err(|error| error.fill_position(narrow.pos))?;
                }
                Op::Tag(tag) => {
                    let top = frame.values.last_mut().expect("a value the lowering left");
                    match tag {
                        Tag::Unsigned if top.is_int() => {
                            top.set_tag(crate::types::dynamic::UNSIGNED_TAG);
                        }
                        Tag::Single if top.is_float() => {
                            top.set_tag(crate::types::dynamic::SINGLE_TAG);
                        }
                        Tag::Unsigned | Tag::Single => {}
                    }
                }
                Op::Not(operator) => {
                    let value = self.not(global, caches, frame, operator)?;
                    frame.values.push(flattened(value, operator.flatten));
                    #[cfg(feature = "debugging")]
                    self.recheck_debugger(&mut debugging);
                }
                Op::Call(call) => {
                    let value = self.call_at(global, caches, frame, call)?;
                    frame.values.push(flattened(value, call.flatten));
                    #[cfg(feature = "debugging")]
                    self.recheck_debugger(&mut debugging);
                }
                Op::ThisArm { by_ref } => {
                    if frame.this.as_deref().is_some_and(|this| !this.is_shared()) {
                        pc = *by_ref;
                    }
                }
                Op::Method(method) => {
                    let value = self.method_at(global, caches, frame, method)?;
                    frame.values.push(flattened(value, method.flatten));
                    #[cfg(feature = "debugging")]
                    self.recheck_debugger(&mut debugging);
                }
                Op::Chain(chain) => {
                    if let Some(value) = self.chain_at(global, caches, frame, chain)? {
                        frame.values.push(flattened(value, chain.flatten));
                    }
                    #[cfg(feature = "debugging")]
                    self.recheck_debugger(&mut debugging);
                }
                Op::ThisBound(pos) => {
                    if frame.this.is_none() {
                        return Err(ERR::ErrorUnboundThis(*pos).into());
                    }
                }
                Op::JumpUnless(to, pos) | Op::JumpIf(to, pos) => {
                    let value = frame.pop();
                    let test = value
                        .as_bool()
                        .map_err(|typ| self.make_type_mismatch_err::<bool>(typ, *pos))?;
                    if test == matches!(op, Op::JumpIf(..)) {
                        pc = *to;
                    }
                }
                Op::Jump(to) => {
                    pc = *to;
                    #[cfg(feature = "debugging")]
                    self.recheck_debugger(&mut debugging);
                }
                Op::Let {
                    name,
                    access,
                    flatten,
                    end,
                } => {
                    let value = self.intern_string(flattened(frame.pop(), *flatten));
                    frame.scope.push_entry(name.clone(), *access, value);
                    let at = frame.scope.len() - 1;
                    match self.open(global, caches, frame, code, at, pc, *end)? {
                        Resume::At(to) => pc = to,
                        Resume::Stop(exit) => return Ok(exit),
                    }
                }
                Op::SetLocal {
                    slot,
                    access,
                    flatten,
                    end,
                } => {
                    let mut value = self.intern_string(flattened(frame.pop(), *flatten));
                    value.set_access_mode(*access);
                    *frame.local(*slot) = value;
                    let at = frame.base + slot;
                    match self.open(global, caches, frame, code, at, pc, *end)? {
                        Resume::At(to) => pc = to,
                        Resume::Stop(exit) => return Ok(exit),
                    }
                }
                Op::Assign(assign) => {
                    let value = frame.pop();
                    let mut target = match assign.root {
                        Root::Local(slot) => Target::try_from(frame.local(slot))?,
                        Root::This => Target::try_from(frame.this.as_deref_mut().expect("bound"))?,
                        Root::Place => Self::place(frame, &assign.lhs)?,
                    };
                    self.eval_op_assignment(
                        global,
                        caches,
                        &assign.op,
                        &assign.lhs,
                        &mut target,
                        value,
                    )?;
                }
                Op::Enter => frame.enter(global, caches),
                Op::Leave(depth) => {
                    let count = frame.blocks.len() - 1;
                    frame.leave_to(global, caches, count);
                    frame.scope.rewind(frame.base + depth);
                }
                Op::Rewind(depth) => {
                    frame.scope.rewind(frame.base + depth);
                }
                Op::Unwind(unwind) => Self::unwind(global, caches, frame, *unwind),
                Op::For(start) => self.start_for(global, frame, start)?,
                Op::Next(next) => {
                    if let Some(to) = Self::next(frame, next)? {
                        pc = to;
                    }
                }
                Op::EndFor(depth) => {
                    frame.iterations.pop();
                    frame.scope.rewind(frame.base + depth);
                }
                Op::Case(case) => {
                    if !Self::case(frame, case)? {
                        pc = case.miss;
                    }
                }
                #[cfg(feature = "debugging")]
                Op::Step(node) => {
                    if self.is_debugger_registered() {
                        self.step(global, caches, frame, node)?;
                    }
                }
                Op::Return => {
                    let value = frame.pop().flatten();
                    return Ok(Exit::Return(value));
                }
                Op::Throw(pos) => {
                    let value = frame.pop().flatten();
                    return Err(ERR::ErrorRuntime(value, *pos).into());
                }
            }
            if pc < start || pc > end {
                return Ok(Exit::Jump(pc));
            }
        }
        Ok(Exit::End)
    }

    /// After a call, an operator or a jump, notice a debugger registered
    /// while this frame runs.
    #[cfg(feature = "debugging")]
    #[inline(always)]
    fn recheck_debugger(&self, debugging: &mut bool) {
        if !*debugging {
            *debugging = self.is_debugger_registered();
        }
    }

    /// Stop for a debugger at a statement's first step.
    #[cfg(feature = "debugging")]
    fn step(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        node: &super::step::Node,
    ) -> RawrResultOf<()> {
        let this = frame.this.as_deref_mut();
        match node {
            super::step::Node::Stmt(stmt) => self.dbg(global, caches, frame.scope, this, stmt),
            super::step::Node::Expr(expr) => self.dbg(global, caches, frame.scope, this, expr),
        }
    }

    /// When the value just bound at scope index `at` is a scope frame a
    /// call made (D558 tier 1), the rest of the block, from `next` to
    /// `end`, runs inside it, as `eval_stmts_from` runs it.
    #[allow(clippy::too_many_arguments)]
    fn open(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        code: &Code,
        at: usize,
        next: usize,
        end: usize,
    ) -> RawrResultOf<Resume> {
        if !crate::scope::is_opening(frame.scope.get_mut_by_index(at)) {
            return Ok(Resume::At(next));
        }
        let bound = std::mem::take(frame.scope.get_mut_by_index(at));
        let access = bound.access_mode();
        let opening = bound.cast::<crate::scope::Opening>();
        let mut stopped = None;
        let made = opening.open(&mut |mut value: Dynamic| {
            value.set_access_mode(access);
            *frame.scope.get_mut_by_index(at) = value;
            match self.execute(global, caches, frame, code, next, end)? {
                Exit::End => Ok(frame.pop()),
                exit => {
                    stopped = Some(exit);
                    Ok(Dynamic::UNIT)
                }
            }
        })?;
        Ok(match stopped {
            Some(Exit::Jump(to)) => Resume::At(to),
            Some(exit) => Resume::Stop(exit),
            None => {
                frame.values.push(made);
                Resume::At(end)
            }
        })
    }

    fn binary(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        operator: &Operator,
    ) -> RawrResult {
        let Operator { call, pos, .. } = operator;
        let mut rhs = frame.pop();
        let mut lhs = frame.pop();
        let token = call.op_token.as_ref().expect("an operator");
        if !lhs.is_variant()
            && !rhs.is_variant()
            && let Some((func, need_context)) = get_builtin_binary_op_fn(token, &lhs, &rhs)
        {
            let context =
                need_context.then(|| (self, call.name.as_str(), None, &*global, *pos).into());
            return func(context, &mut [&mut lhs, &mut rhs])
                .map_err(|error| error.fill_position(*pos));
        }
        let operands = &mut [&mut lhs, &mut rhs];
        self.exec_fn_call(
            global,
            caches,
            None,
            &call.name,
            Some(token),
            call.hashes,
            Some(&call.site),
            operands,
            false,
            false,
            *pos,
        )
        .map(|(value, ..)| value)
    }

    /// `scalar` of the two values on top, taken off, when both are
    /// integers or both are floats: what the built-in operator gives,
    /// its overflow and division errors included. `None` leaves them.
    fn scalar(frame: &mut Frame, scalar: Scalar, pos: crate::Position) -> Option<RawrResult> {
        use crate::packages::arithmetic::arith_basic::INT::functions as int;
        let at = frame.values.len() - 2;
        let value = match (&frame.values[at].0, &frame.values[at + 1].0) {
            (Union::Int(x, ..), Union::Int(y, ..)) => {
                let (x, y) = (*x, *y);
                match scalar {
                    Scalar::Add => int::add(x, y).map(Dynamic::from),
                    Scalar::Subtract => int::subtract(x, y).map(Dynamic::from),
                    Scalar::Multiply => int::multiply(x, y).map(Dynamic::from),
                    Scalar::Divide => int::divide(x, y).map(Dynamic::from),
                    Scalar::Remainder => int::modulo(x, y).map(Dynamic::from),
                    Scalar::Equal => Ok((x == y).into()),
                    Scalar::NotEqual => Ok((x != y).into()),
                    Scalar::Less => Ok((x < y).into()),
                    Scalar::LessOrEqual => Ok((x <= y).into()),
                    Scalar::Greater => Ok((x > y).into()),
                    Scalar::GreaterOrEqual => Ok((x >= y).into()),
                }
                .map_err(|error| error.fill_position(pos))
            }
            (Union::Float(x, ..), Union::Float(y, ..)) => {
                let (x, y): (crate::FLOAT, crate::FLOAT) = (**x, **y);
                Ok(match scalar {
                    Scalar::Add => (x + y).into(),
                    Scalar::Subtract => (x - y).into(),
                    Scalar::Multiply => (x * y).into(),
                    Scalar::Divide => (x / y).into(),
                    Scalar::Remainder => (x % y).into(),
                    Scalar::Equal => (x == y).into(),
                    Scalar::NotEqual => (x != y).into(),
                    Scalar::Less => (x < y).into(),
                    Scalar::LessOrEqual => (x <= y).into(),
                    Scalar::Greater => (x > y).into(),
                    Scalar::GreaterOrEqual => (x >= y).into(),
                })
            }
            _ => return None,
        };
        frame.values.truncate(at);
        Some(value)
    }

    fn not(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        operator: &Operator,
    ) -> RawrResult {
        let Operator { call, pos, .. } = operator;
        let mut value = frame.pop();
        if let Union::Bool(b, ..) = value.0 {
            return Ok((!b).into());
        }
        let operand = &mut [&mut value];
        self.exec_fn_call(
            global,
            caches,
            None,
            &call.name,
            call.op_token.as_ref(),
            call.hashes,
            None,
            operand,
            false,
            false,
            *pos,
        )
        .map(|(value, ..)| value)
    }

    /// A call, its first argument passed as `make_function_call` passes it.
    fn call_at(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        call: &Call,
    ) -> RawrResult {
        let Call {
            call: expr,
            pos,
            first,
            values,
            loans,
            ..
        } = call;
        // The arguments stay on the stack while the call takes them.
        let at = frame.values.len() - values;
        let mut loaned = None;
        let mut copy = Dynamic::UNIT;
        let Frame {
            scope,
            this,
            base,
            values: stack,
            ..
        } = &mut *frame;
        let mut by_ref: Option<&mut Dynamic> = None;
        match first {
            First::Value => {}
            First::This => by_ref = Some(this.as_deref_mut().expect("a plain receiver")),
            First::Local(..) | First::Place(..) => {
                let (target, held) = match first {
                    First::Local(slot) => {
                        let local = scope.get_mut_by_index(*base + slot);
                        (Target::try_from(local)?, false)
                    }
                    First::Place(expr) => {
                        let crate::ast::Expr::Variable(v, ..) = &**expr else {
                            unreachable!("a variable");
                        };
                        let target = Self::search_place(scope, this.as_deref_mut(), &v.1, expr)?;
                        let held = crate::func::call::held_place(expr, &target);
                        (target, held)
                    }
                    First::Value | First::This => unreachable!("a local"),
                };
                if held
                    || matches!(target, Target::SharedValue { .. })
                        && !stack[at..].iter().any(Dynamic::is_fnptr)
                {
                    by_ref = Some(loaned.insert(target).as_mut());
                } else if target.is_shared() || target.is_temp_value() {
                    stack.insert(at, target.take_or_clone().flatten());
                } else {
                    by_ref = Some(target.take_ref().expect("a plain local"));
                }
            }
        }
        let is_ref_mut = by_ref.is_some();
        let mut args: FnArgsVec<&mut Dynamic> =
            by_ref.into_iter().chain(stack[at..].iter_mut()).collect();
        // A script function the site resolved to is entered directly, its
        // first argument a copy where it is passed by reference, as
        // `exec_fn_call` passes it.
        let direct = (!expr.hashes.is_native_only())
            .then(|| self.resolved_script(global, &expr.site, None))
            .flatten();
        let result = match direct {
            Some(entry) => crate::func::call::ensure_no_data_race(&expr.name, &args, is_ref_mut)
                .and_then(|()| {
                    if is_ref_mut && let Some(first) = args.first_mut() {
                        copy = first.clone();
                        *first = &mut copy;
                    }
                    let level = global.level;
                    global.level += 1;
                    let result = self.enter_resolved(global, caches, &entry, None, &mut args, *pos);
                    global.level = level;
                    result
                }),
            // A native function the site settled on is called directly,
            // as `exec_fn_call` calls it once it finds no script function.
            None => match self.settled_native(global, &expr.site, expr.hashes, None, &args) {
                Some(entry) => self
                    .native_at(
                        global, caches, &expr.name, entry, &mut args, is_ref_mut, true, *pos,
                    )
                    .map(|(value, ..)| value),
                None => self
                    .exec_fn_call(
                        global,
                        caches,
                        None,
                        &expr.name,
                        expr.op_token.as_ref(),
                        expr.hashes,
                        Some(&expr.site),
                        &mut args,
                        is_ref_mut,
                        false,
                        *pos,
                    )
                    .map(|(value, ..)| value),
            },
        };
        drop(args);
        drop(loaned);
        frame.values.truncate(at);
        Self::end_slot_loans(frame, loans, &expr.args);
        result
    }

    /// Enter `entry`, the script function a call site resolved, with
    /// `args` and, for a method, `this`, as `enter_script` enters it: one
    /// that runs no machine and has no environment of its own runs here,
    /// in a scope an ended call left, without the debugger's steps (none
    /// is registered) or an environment to merge; any other, or any while
    /// a debugger is registered, through `enter_script`.
    fn enter_resolved(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        entry: &crate::eval::FnResolutionCacheEntry,
        mut this: Option<&mut Dynamic>,
        args: &mut crate::func::FnCallArgs,
        pos: crate::Position,
    ) -> RawrResult {
        #[cfg(feature = "debugging")]
        let debugging = self.is_debugger_registered();
        #[cfg(not(feature = "debugging"))]
        let debugging = false;
        let fn_def = match &entry.func {
            crate::func::RawrFunc::Script { fn_def, env: None }
                if !debugging && fn_def.machine.is_none() && !fn_def.body.is_empty() =>
            {
                fn_def
            }
            _ => return self.enter_script(global, caches, None, entry, this, args, pos),
        };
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
        let this_shared = this.as_deref().is_some_and(Dynamic::is_shared);
        let source = std::mem::replace(&mut global.source, entry.source.clone());
        let lib = global.lib.len();
        let imports = global.num_imports();
        let resolutions = caches.fn_resolution_caches_len();
        let mut scope = caches.take_scope();
        scope.push_parameters(&fn_def.params, args);
        let ran = crate::eval::stack::with_room(|| {
            match fn_def.slot.code(fn_def).filter(|_| self.runs_slots(global)) {
                Some(code) => {
                    self.run_slot(global, caches, &mut scope, this.as_deref_mut(), code, 0)
                }
                None => self.eval_stmt_block(
                    global,
                    caches,
                    &mut scope,
                    this.as_deref_mut(),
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
        if !this_shared && let Some(this) = this {
            this.unshare_if_unique();
        }
        caches.rewind_fn_resolution_caches(resolutions);
        result
    }

    /// A call of `entry`, the native function its site settled on, as
    /// `exec_fn_call` makes it: one level deeper, `args` checked for a
    /// data race first. `by_value` is a function-call syntax call's.
    #[allow(clippy::too_many_arguments)]
    fn native_at(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        name: &str,
        entry: &crate::eval::FnResolutionCacheEntry,
        args: &mut crate::func::FnCallArgs,
        is_ref_mut: bool,
        by_value: bool,
        pos: crate::Position,
    ) -> RawrResultOf<(Dynamic, bool)> {
        crate::func::call::ensure_no_data_race(name, args, is_ref_mut)?;
        self.track_operation(global, pos)?;
        let level = global.level;
        global.level += 1;
        let called = self.call_native(
            global, caches, name, entry, args, is_ref_mut, by_value, false, pos,
        );
        global.level = level;
        called
    }

    /// The local or `this` that `part` starts at.
    fn part_place<'f>(frame: &'f mut Frame, part: &Part) -> Option<&'f mut Dynamic> {
        match part.root {
            Root::Local(slot) => Some(frame.scope.get_mut_by_index(frame.base + slot)),
            Root::This => frame.this.as_deref_mut(),
            Root::Place => None,
        }
    }

    /// Once a call ends, each place `loans` names, which its `args` lent,
    /// is plain again where nothing else holds it.
    fn end_slot_loans(frame: &mut Frame, loans: &Loans, args: &[crate::ast::Expr]) {
        match loans {
            Loans::None => {}
            Loans::Parts(parts) => {
                for part in parts {
                    if let Some(place) = Self::part_place(frame, part) {
                        crate::func::call::unshare_part(place, &part.slots);
                    }
                }
            }
            Loans::Named => Self::end_loans(frame.scope, frame.this.as_deref_mut(), args.iter()),
        }
    }

    /// `ensure_no_data_race` of a method call's receiver `this`, passed by
    /// reference when `is_ref_mut`, and its other `args`.
    fn no_data_race(
        name: &str,
        this: &Dynamic,
        args: &[&mut Dynamic],
        is_ref_mut: bool,
    ) -> RawrResultOf<()> {
        let locked = std::iter::once(this)
            .chain(args.iter().map(|arg| &**arg))
            .skip(usize::from(is_ref_mut))
            .position(Dynamic::is_locked);
        match locked {
            None => Ok(()),
            Some(n) => Err(ERR::ErrorDataRace(
                format!("argument #{} of function '{name}'", n + 1),
                crate::Position::NONE,
            )
            .into()),
        }
    }

    /// The place a `&mut` reaches that the variable `expr` names, found by
    /// its name as the tree-walker finds it.
    fn place<'f>(frame: &'f mut Frame, expr: &crate::ast::Expr) -> RawrResultOf<Target<'f>> {
        let crate::ast::Expr::Variable(v, ..) = expr else {
            unreachable!("a variable");
        };
        Self::search_place(frame.scope, frame.this.as_deref_mut(), &v.1, expr)
    }

    /// `x.m(..)` of a local or `this`, as the chain's walk calls it.
    fn method_at(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        method: &Method,
    ) -> RawrResult {
        let Method {
            root,
            call,
            pos,
            this_pos,
            loans,
            ..
        } = method;
        // The arguments stay on the stack while the call takes them.
        let at = frame.values.len() - call.args.len();
        let Frame {
            scope,
            this,
            base,
            values: stack,
            ..
        } = &mut *frame;
        let call_args = &mut stack[at..];
        let mut target = match root {
            Root::Local(slot) => Target::try_from(scope.get_mut_by_index(*base + slot))?,
            Root::This => {
                let this = this
                    .as_deref_mut()
                    .ok_or(ERR::ErrorUnboundThis(*this_pos))?;
                Target::try_from(this)?
            }
            Root::Place => unreachable!("a method on a local or `this`"),
        };
        // A script method the site resolved to is entered directly: no
        // `Fn` call, no map's own function, no second lookup.
        let direct = (!call.hashes.is_native_only()
            && call.name != crate::engine::KEYWORD_FN_PTR_CALL
            && !target.as_ref().is_map())
        .then(|| self.resolved_script(global, &call.site, Some(target.as_mut().type_id())))
        .flatten();
        let result = match direct {
            Some(entry) => {
                let is_ref_mut = target.is_ref();
                let this = target.as_mut();
                let mut args: FnArgsVec<&mut Dynamic> = call_args.iter_mut().collect();
                Self::no_data_race(&call.name, this, &args, is_ref_mut).and_then(|()| {
                    let level = global.level;
                    global.level += 1;
                    let result =
                        self.enter_resolved(global, caches, &entry, Some(this), &mut args, *pos);
                    global.level = level;
                    result
                })
            }
            None if let Some(entry) = (call.name != crate::engine::KEYWORD_FN_PTR_CALL
                && !target.as_ref().is_map())
            .then(|| {
                let receiver = target.as_mut().type_id();
                let this = std::iter::once(&*target.as_mut());
                let types = this.chain(call_args.iter()).map(Dynamic::type_id);
                let seen = crate::eval::site::Seen {
                    engine: self,
                    lib: &global.lib,
                    imports: global.num_imports(),
                };
                let named = !call.hashes.is_native_only();
                call.site.settled_native(seen, named, Some(receiver), types)
            })
            .flatten() =>
            {
                // A native method the site settled on is called directly,
                // as `make_method_call` calls it once it finds no script
                // method.
                let is_ref_mut = target.is_ref();
                let mut args: FnArgsVec<&mut Dynamic> = std::iter::once(target.as_mut())
                    .chain(call_args.iter_mut())
                    .collect();
                let called = self.native_at(
                    global, caches, &call.name, entry, &mut args, is_ref_mut, false, *pos,
                );
                drop(args);
                match called {
                    Ok((value, true)) => target.propagate_changed_value(*pos).map(|()| value),
                    called => called.map(|(value, ..)| value),
                }
            }
            None => {
                let first_pos = call
                    .args
                    .first()
                    .map_or(crate::Position::NONE, crate::ast::Expr::position);
                self.make_method_call(
                    global,
                    caches,
                    &call.name,
                    call.hashes,
                    Some(&call.site),
                    &mut target,
                    call_args,
                    first_pos,
                    *pos,
                )
                .map(|(value, ..)| value)
            }
        };
        drop(target);
        frame.values.truncate(at);
        Self::end_slot_loans(frame, loans, &call.args);
        result
    }

    /// A chain read, or assigned through: its value, or `None` for an
    /// assignment.
    fn chain_at(
        &self,
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        chain: &Chain,
    ) -> RawrResultOf<Option<Dynamic>> {
        let Chain {
            expr,
            layout,
            start,
            fields,
            assign,
            ..
        } = chain;
        let (mut idx_values, start, new_val): (FnArgsVec<Dynamic>, _, _) = match fields {
            Some(fields) => {
                let new_val = assign.as_ref().map(|op| (frame.pop(), op));
                let new_val =
                    match Self::fields_at(global, caches, self, frame, expr, fields, new_val)? {
                        Reached::Done(value) => return Ok(value),
                        Reached::Walk(new_val) => new_val,
                    };
                let slots = fields.slots.iter().rev();
                let slots = slots.map(|&slot| Dynamic::from_int(slot as INT)).collect();
                (slots, None, new_val)
            }
            None => {
                let start = start.then(|| frame.pop());
                let at = frame.values.len() - layout.len();
                let mut evaluated: FnArgsVec<Dynamic> = frame.values.drain(at..).collect();
                let operands = layout
                    .iter()
                    .map(|&k| std::mem::take(&mut evaluated[k]))
                    .collect();
                let new_val = assign.as_ref().map(|op| (frame.pop(), op));
                (operands, start, new_val)
            }
        };
        let assigned = new_val.is_some();
        let result = self.walk_chain(
            global,
            caches,
            frame.scope,
            frame.this.as_deref_mut(),
            expr,
            &mut idx_values,
            new_val,
            start,
        );
        if let crate::ast::Expr::Index(x, ..) | crate::ast::Expr::Dot(x, ..) = expr {
            let mut this = frame.this.as_deref_mut();
            Self::end_chain_loans(frame.scope, &mut this, &x.rhs);
        }
        let value = result?;
        Ok((!assigned).then_some(value))
    }

    /// The fields below a local or `this`, read or assigned directly when
    /// every value on the way is a plain struct; else the walk's to reach.
    #[allow(clippy::too_many_arguments)]
    fn fields_at<'v>(
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        engine: &Engine,
        frame: &mut Frame,
        expr: &crate::ast::Expr,
        fields: &Fields,
        new_val: Option<(Dynamic, &'v crate::ast::OpAssignment)>,
    ) -> RawrResultOf<Reached<'v>> {
        let root = match fields.root {
            Root::Local(slot) => Some(frame.scope.get_mut_by_index(frame.base + slot)),
            Root::This => frame.this.as_deref_mut(),
            Root::Place => unreachable!("fields of a local or `this`"),
        };
        let Some(mut place) = root else {
            return Ok(Reached::Walk(new_val));
        };
        let Some((value, op)) = new_val else {
            // A read changes nothing, so it reaches the field through each
            // struct's shared fields: a struct whose fields another copy
            // shares is not copied to be read.
            let mut place: &Dynamic = place;
            for &slot in &fields.slots {
                let Union::Struct(value, ..) = &place.0 else {
                    return Ok(Reached::Walk(None));
                };
                let Some(field) = value.fields().get(slot) else {
                    return Ok(Reached::Walk(None));
                };
                place = field;
            }
            if place.is_shared() {
                return Ok(Reached::Walk(None));
            }
            return Ok(Reached::Done(Some(place.clone())));
        };
        for &slot in &fields.slots {
            let Union::Struct(changed, ..) = &mut place.0 else {
                return Ok(Reached::Walk(Some((value, op))));
            };
            let Some(field) = changed.fields_mut().get_mut(slot) else {
                return Ok(Reached::Walk(Some((value, op))));
            };
            place = field;
        }
        if place.is_shared() {
            return Ok(Reached::Walk(Some((value, op))));
        }
        let (crate::ast::Expr::Index(x, ..) | crate::ast::Expr::Dot(x, ..)) = expr else {
            unreachable!("a chain");
        };
        let mut target = Target::RefMut(place);
        engine.eval_op_assignment(global, caches, op, &x.lhs, &mut target, value)?;
        Ok(Reached::Done(None))
    }

    fn unwind(
        global: &mut GlobalRuntimeState,
        caches: &mut Caches,
        frame: &mut Frame,
        unwind: Unwind,
    ) {
        let kept = unwind.keep.then(|| frame.pop());
        frame.values.truncate(unwind.values);
        frame.iterations.truncate(unwind.iterations);
        frame.leave_to(global, caches, unwind.blocks);
        frame.scope.rewind(frame.base + unwind.depth);
        if let Some(value) = kept {
            frame.values.push(value);
        }
    }

    /// Start a `for` loop over the value on top, as `Stmt::For` does.
    fn start_for(
        &self,
        global: &GlobalRuntimeState,
        frame: &mut Frame,
        start: &For,
    ) -> RawrResultOf<()> {
        let iterated = frame.pop().flatten();
        let iterated_type = iterated.type_id();
        let iterate = self
            .global_modules
            .iter()
            .find_map(|m| m.get_iter(iterated_type))
            .or_else(|| global.get_iter(iterated_type))
            .or_else(|| {
                self.global_sub_modules
                    .values()
                    .find_map(|m| m.get_qualified_iter(iterated_type))
            })
            .ok_or(ERR::ErrorFor(start.expr_pos))?;
        let items = iterate(iterated);
        if let Some(counter) = &start.counter {
            frame.scope.push(counter.clone(), 0 as INT);
        }
        frame.scope.push(start.var.clone(), ());
        frame.iterations.push(Iteration { items, index: -1 });
        Ok(())
    }

    /// The loop's next item in its locals, or where to go when there is
    /// none.
    fn next(frame: &mut Frame, next: &Next) -> RawrResultOf<Option<usize>> {
        let iteration = frame.iterations.last_mut().expect("a running loop");
        let Some(item) = iteration.items.next() else {
            return Ok(Some(next.exit));
        };
        if next.drain {
            return Ok(None);
        }
        let index = iteration.index;
        iteration.index = index.checked_add(1).ok_or_else(|| {
            ERR::ErrorArithmetic(format!("for-loop counter overflow: {index}"), next.var_pos)
        })?;
        let index = iteration.index;
        if let Some(counter) = next.counter {
            *frame.local(counter).write_lock().expect("a plain local") = Dynamic::from_int(index);
        }
        let value = item
            .map_err(|err| err.fill_position(next.expr_pos))?
            .flatten();
        *frame.local(next.var).write_lock().expect("a plain local") = value;
        Ok(None)
    }

    /// Match the subject on top against `case`, binding its payload.
    fn case(frame: &mut Frame, case: &Case) -> RawrResultOf<bool> {
        let mut bindings = Vec::new();
        let matched = match &case.place {
            Some((holder, some, subject)) => Self::collect_place(
                frame.scope,
                frame.this.as_deref_mut(),
                holder,
                *some,
                &case.pattern,
                &mut bindings,
                subject,
            )?,
            None => crate::eval::stmt::collect_nominal_root(
                frame.values.last().expect("the subject"),
                &case.pattern,
                &mut bindings,
                crate::Array::new(),
            ),
        };
        match matched {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(message) => return Err(ERR::ErrorRuntime(message.into(), case.pos).into()),
        }
        debug_assert_eq!(bindings.len(), case.names.len());
        for name in &case.names {
            let value = bindings
                .iter_mut()
                .find(|(bound, _)| bound == name)
                .map(|(_, value)| std::mem::take(value))
                .unwrap_or_default();
            frame
                .scope
                .push_entry(name.clone(), AccessMode::ReadWrite, value);
        }
        Ok(true)
    }
}

/// What `__rawr_move` takes out of `target`, leaving `()` where it is.
fn moved(target: Target) -> Dynamic {
    let mut value = match target {
        Target::RefMut(slot) => std::mem::take(slot),
        Target::SharedValue { mut guard, .. } => std::mem::take(&mut *guard),
        target => target.take_or_clone(),
    };
    value.set_access_mode(AccessMode::ReadWrite);
    value.flatten()
}

/// `value`, flattened when `flatten`.
fn flattened(value: Dynamic, flatten: bool) -> Dynamic {
    if flatten && value.is_shared() {
        value.flatten()
    } else {
        value
    }
}

/// Where a run goes on after a `let`.
enum Resume {
    At(usize),
    Stop(Exit),
}

/// What reaching a chain's fields directly did.
enum Reached<'v> {
    /// The read's value, or `None` after an assignment.
    Done(Option<Dynamic>),
    /// The fields can't be reached directly: the walk takes the new value.
    Walk(Option<(Dynamic, &'v crate::ast::OpAssignment)>),
}
