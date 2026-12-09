//! Lowering a function's body to slot instructions, or the reason it stays
//! with the tree-walker. A body lowers whole or not at all.
//!
//! The lowering keeps the scope's layout as the tree-walker builds it: a
//! local is pushed where the tree-walker pushes it and gone where it rewinds
//! it, so the slot of each local is known here, and the runtime's helpers,
//! a debugger and `inspect` find every local where they always have.

use super::code::{
    Assign, Call, Case, Chain, Checked, Code, Fields, First, For, Loans, Method, Narrow, Next, Op,
    Operator, Part, Root, Scalar, Tag, Unwind,
};
use crate::ast::{
    ASTFlags, BinaryExpr, Expr, FlowControl, FnCallExpr, ScriptFuncDef, Stmt, StmtBlock,
    SwitchCasesCollection,
};
use crate::engine::{
    KEYWORD_CLEAR, KEYWORD_COPY_CLOSURE, KEYWORD_DROP, KEYWORD_FN_PTR_CALL, KEYWORD_FN_PTR_CURRY,
    KEYWORD_HELD, KEYWORD_LEND, KEYWORD_LOCATE, KEYWORD_MOVE, KEYWORD_PASS, KEYWORD_REF,
    KEYWORD_SHARE, KEYWORD_SLOT_OF, KEYWORD_SOME_THROUGH, KEYWORD_THROUGH,
};
use crate::tokenizer::Token;
use crate::types::dynamic::AccessMode;
use crate::{Dynamic, ImmutableString, Position};

/// Why a body stays with the tree-walker.
pub(super) type Refusal = String;

/// What a variable names.
enum Var {
    /// A local at its slot.
    Slot(usize),
    /// The place a `&mut` reaches (`__rawr_through_x`, `__rawr_slot_of_x`,
    /// `__rawr_in_held_x`), found by its name where the tree-walker finds
    /// it.
    Place,
}

/// Lower `fn_def`'s body, or say why it can't be.
pub(super) fn lower(fn_def: &ScriptFuncDef) -> Result<Code, Refusal> {
    let mut lower = Lower {
        ops: Vec::new(),
        locals: fn_def.params.iter().cloned().collect(),
        values: 0,
        iterations: 0,
        blocks: 0,
        loops: Vec::new(),
        barrier: 0,
        #[cfg(feature = "debugging")]
        steps: Vec::new(),
        #[cfg(feature = "debugging")]
        pending: None,
    };
    lower.block(&fn_def.body)?;
    assert_eq!(lower.values, 1, "a lowered body leaves its one value");
    Ok(Code {
        ops: lower.ops,
        #[cfg(feature = "debugging")]
        steps: lower.steps,
    })
}

struct Lower {
    ops: Vec<Op>,
    /// Each local's name, by slot.
    locals: Vec<ImmutableString>,
    /// How many values the operand stack holds here.
    values: usize,
    /// How many `for` loops are running here.
    iterations: usize,
    /// How many blocks are entered here.
    blocks: usize,
    loops: Vec<Loop>,
    /// The last instruction a jump lands on.
    barrier: usize,
    /// The node each instruction's statement starts at, if one does.
    #[cfg(feature = "debugging")]
    steps: Vec<Option<Box<super::step::Node>>>,
    /// The node of the statement whose first instruction comes next.
    #[cfg(feature = "debugging")]
    pending: Option<Box<super::step::Node>>,
}

/// A loop being lowered: where `continue` goes, the jumps `break` leaves
/// to patch, and the state both unwind to.
struct Loop {
    head: usize,
    breaks: Vec<usize>,
    unwind: Unwind,
}

impl Lower {
    fn emit(&mut self, op: Op) -> usize {
        self.ops.push(op);
        #[cfg(feature = "debugging")]
        {
            let step = self.pending.take();
            self.steps.push(step);
        }
        self.ops.len() - 1
    }

    /// Flatten the value on top: in the instruction that left it, unless a
    /// jump lands here with another value.
    fn flatten(&mut self) {
        if self.barrier < self.here() {
            match self.ops.last_mut() {
                Some(Op::Const(value)) if !value.is_shared() => return,
                Some(Op::MoveLocal(..) | Op::MoveThis(..) | Op::Narrow(..) | Op::Tag(..)) => return,
                Some(
                    Op::Local { flatten, .. }
                    | Op::This { flatten, .. }
                    | Op::Place { flatten, .. },
                ) => {
                    *flatten = true;
                    return;
                }
                Some(Op::Call(call)) => {
                    call.flatten = true;
                    return;
                }
                Some(Op::Method(method)) => {
                    method.flatten = true;
                    return;
                }
                Some(Op::Chain(chain)) if chain.assign.is_none() => {
                    chain.flatten = true;
                    return;
                }
                Some(Op::Binary(operator) | Op::Not(operator)) => {
                    operator.flatten = true;
                    return;
                }
                _ => {}
            }
        }
        self.emit(Op::Flatten);
    }

    fn here(&self) -> usize {
        self.ops.len()
    }

    /// Point the jump at `at` to `to`.
    fn patch(&mut self, at: usize, to: usize) {
        self.barrier = self.barrier.max(to);
        match &mut self.ops[at] {
            Op::Jump(target) | Op::JumpUnless(target, ..) | Op::JumpIf(target, ..) => *target = to,
            Op::ThisArm { by_ref } => *by_ref = to,
            Op::MovePart { skip, .. } | Op::Lend { skip, .. } => *skip = to,
            Op::Case(case) => case.miss = to,
            Op::Next(next) => next.exit = to,
            Op::Let { end, .. } | Op::SetLocal { end, .. } => *end = to,
            _ => unreachable!("not a jump"),
        }
    }

    fn push(&mut self, op: Op) {
        self.emit(op);
        self.values += 1;
    }

    fn constant(&mut self, value: Dynamic) {
        self.push(Op::Const(value));
    }

    /// A statements block the tree-walker evaluates with its own scope,
    /// leaving its value.
    fn block(&mut self, block: &StmtBlock) -> Result<(), Refusal> {
        let statements = block.statements();
        if statements.is_empty() {
            self.constant(Dynamic::UNIT);
            return Ok(());
        }
        let depth = self.locals.len();
        // A block that binds no local of its own leaves nothing to restore
        // that anything reads: its calls restore what they change.
        let own = statements
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Var(x, ..) if x.2.is_none()));
        if own {
            self.emit(Op::Enter);
            self.blocks += 1;
        }
        let mut lets = Vec::new();
        for (k, stmt) in statements.iter().enumerate() {
            let last = k + 1 == statements.len();
            if let Some(at) = self.statement(stmt, last)? {
                lets.push(at);
            }
        }
        let end = self.here();
        for at in lets {
            self.patch(at, end);
        }
        if own {
            self.emit(Op::Leave(depth));
            self.blocks -= 1;
        }
        self.locals.truncate(depth);
        Ok(())
    }

    /// A statement, leaving its value when it is its block's last and
    /// nothing otherwise. Gives the `let` whose block end is to patch.
    fn statement(&mut self, stmt: &Stmt, last: bool) -> Result<Option<usize>, Refusal> {
        #[cfg(feature = "debugging")]
        if let Some(node) = super::step::of(stmt) {
            // A statement before that left no instruction steps alone.
            if let Some(alone) = self.pending.take() {
                self.emit(Op::Step(alone));
            }
            self.pending = Some(Box::new(node));
        }
        let mut binding = None;
        let valued = match stmt {
            Stmt::Noop(..) => false,
            Stmt::Expr(expr) => {
                self.expr(expr)?;
                self.flatten();
                true
            }
            Stmt::FnCall(call, pos) => {
                self.call(call, *pos)?;
                true
            }
            Stmt::Block(block) => {
                self.block(block)?;
                true
            }
            Stmt::Var(x, options, ..) => {
                binding = Some(self.binding(x, *options)?);
                false
            }
            Stmt::Assignment(x) => {
                self.assignment(&x.0, &x.1)?;
                false
            }
            Stmt::If(x, ..) => {
                self.conditional(x)?;
                true
            }
            Stmt::Switch(x, ..) => {
                self.switch(&x.0, &x.1)?;
                true
            }
            Stmt::While(x, ..) => {
                self.while_loop(x)?;
                true
            }
            Stmt::For(x, ..) => {
                self.for_loop(&x.0.name, x.1.as_ref().map(|c| &c.name), &x.2, x.0.pos)?;
                true
            }
            Stmt::BreakLoop(expr, options, ..) => {
                self.break_loop(expr.as_deref(), options.intersects(ASTFlags::BREAK))?;
                // The code after a jump is not reached; its value keeps the
                // stack's count for the code that follows.
                self.values += 1;
                true
            }
            Stmt::Return(expr, options, pos) => {
                match expr {
                    Some(expr) => self.expr(expr)?,
                    None => self.constant(Dynamic::UNIT),
                }
                if options.intersects(ASTFlags::BREAK) {
                    self.emit(Op::Throw(*pos));
                } else {
                    self.emit(Op::Return);
                }
                true
            }
            Stmt::Share(x) => {
                let slots = x
                    .iter()
                    .map(|(var, index)| match index {
                        Some(index) => self.slot_at(index.get(), &var.name),
                        None => self
                            .locals
                            .iter()
                            .rposition(|local| *local == var.name)
                            .ok_or_else(|| {
                                format!("`{}`, which isn't one of its locals", var.name)
                            }),
                    })
                    .collect::<Result<_, _>>()?;
                self.emit(Op::Share(slots));
                false
            }
            #[allow(unreachable_patterns)]
            _ => return Err("a statement the slot engine doesn't lower".into()),
        };
        match (valued, last) {
            (true, true) | (false, false) => {}
            (true, false) => {
                self.emit(Op::Discard);
                self.values -= 1;
            }
            (false, true) => self.constant(Dynamic::UNIT),
        }
        Ok(binding)
    }

    /// `let`, its value bound in a new slot or one the block has.
    fn binding(
        &mut self,
        x: &(crate::ast::Ident, Expr, Option<std::num::NonZeroUsize>),
        options: ASTFlags,
    ) -> Result<usize, Refusal> {
        let (name, expr, index) = x;
        let access = if options.intersects(ASTFlags::CONSTANT) {
            AccessMode::ReadOnly
        } else {
            AccessMode::ReadWrite
        };
        self.expr(expr)?;
        self.values -= 1;
        // A place's shared handle stays the handle: flattening it would copy
        // the value it shares.
        let flatten = !matches!(expr, Expr::FnCall(call, ..) if call.name == KEYWORD_SHARE);
        let at = match index {
            Some(index) => {
                let slot = self.slot_at(index.get(), &name.name)?;
                self.emit(Op::SetLocal {
                    slot,
                    access,
                    flatten,
                    end: 0,
                })
            }
            None => {
                self.locals.push(name.name.clone());
                self.emit(Op::Let {
                    name: name.name.clone(),
                    access,
                    flatten,
                    end: 0,
                })
            }
        };
        Ok(at)
    }

    fn assignment(&mut self, op: &crate::ast::OpAssignment, x: &BinaryExpr) -> Result<(), Refusal> {
        let BinaryExpr { lhs, rhs } = x;
        match lhs {
            Expr::ThisPtr(pos) => {
                self.emit(Op::ThisBound(*pos));
                self.expr(rhs)?;
                self.flatten();
                self.assign(Root::This, op, lhs);
            }
            Expr::Variable(..) => {
                let root = match self.var(lhs)? {
                    Var::Slot(slot) => Root::Local(slot),
                    Var::Place => Root::Place,
                };
                self.expr(rhs)?;
                self.flatten();
                self.assign(root, op, lhs);
            }
            Expr::Index(..) | Expr::Dot(..) => {
                self.expr(rhs)?;
                self.flatten();
                self.emit(Op::Intern);
                self.chain(lhs, Some(op))?;
            }
            _ => return Err("an assignment to an expression".into()),
        }
        Ok(())
    }

    fn assign(&mut self, root: Root, op: &crate::ast::OpAssignment, lhs: &Expr) {
        self.emit(Op::Assign(Box::new(Assign {
            root,
            op: op.clone(),
            lhs: lhs.clone(),
        })));
        self.values -= 1;
    }

    fn conditional(&mut self, x: &FlowControl) -> Result<(), Refusal> {
        let FlowControl { expr, body, branch } = x;
        self.expr(expr)?;
        let unless = self.emit(Op::JumpUnless(0, expr.position()));
        self.values -= 1;
        self.block(body)?;
        let done = self.emit(Op::Jump(0));
        self.values -= 1;
        let otherwise = self.here();
        self.patch(unless, otherwise);
        self.block(branch)?;
        let end = self.here();
        self.patch(done, end);
        Ok(())
    }

    /// A `match` whose arms are enum cases: each arm's bindings are slots of
    /// their own while its guard and body run.
    fn switch(&mut self, subject: &Expr, cases: &SwitchCasesCollection) -> Result<(), Refusal> {
        let SwitchCasesCollection {
            expressions,
            cases: hashed,
            ranges,
            enum_cases,
            def_case,
        } = cases;
        if !hashed.is_empty() || !ranges.is_empty() {
            return Err("a match on literal values".into());
        }
        // A match on a place (`__rawr_through_x`, or `__rawr_some_through_x`
        // for `Some(&mut place)`) matches it where it is, and doesn't read it.
        let place = match subject {
            Expr::Variable(v, None, ..) if v.0.is_none() => {
                v.1.strip_prefix(KEYWORD_THROUGH)
                    .map(|holder| (holder, false))
                    .or_else(|| {
                        v.1.strip_prefix(KEYWORD_SOME_THROUGH)
                            .map(|holder| (holder, true))
                    })
                    .map(|(holder, some)| {
                        (
                            ImmutableString::from(holder),
                            some,
                            Box::new(subject.clone()),
                        )
                    })
            }
            _ => None,
        };
        match place {
            Some(..) => self.constant(Dynamic::UNIT),
            None => self.expr(subject)?,
        }
        let mut done = Vec::new();
        for case in enum_cases {
            let Some(pattern) = &case.nominal else {
                return Err("a match on a registered enum".into());
            };
            let depth = self.locals.len();
            let names: Box<[ImmutableString]> = case.bindings.iter().flatten().cloned().collect();
            let at = self.emit(Op::Case(Box::new(Case {
                place: place.clone(),
                pattern: pattern.clone(),
                names: names.clone(),
                pos: subject.position(),
                miss: 0,
            })));
            self.locals.extend(names.iter().cloned());
            let block = &expressions[case.index];
            let unless = match &block.lhs {
                Expr::BoolConstant(true, ..) => None,
                guard => {
                    self.expr(guard)?;
                    let unless = self.emit(Op::JumpUnless(0, guard.position()));
                    self.values -= 1;
                    Some(unless)
                }
            };
            self.expr(&block.rhs)?;
            self.emit(Op::Rewind(depth));
            self.emit(Op::Nip);
            done.push(self.emit(Op::Jump(0)));
            self.values -= 1;
            self.locals.truncate(depth);
            if let Some(unless) = unless {
                let unmatched = self.here();
                self.patch(unless, unmatched);
                self.emit(Op::Rewind(depth));
            }
            let next = self.here();
            self.patch(at, next);
        }
        match def_case {
            Some(index) => self.expr(&expressions[*index].rhs)?,
            None => self.constant(Dynamic::UNIT),
        }
        self.emit(Op::Nip);
        self.values -= 1;
        let end = self.here();
        for at in done {
            self.patch(at, end);
        }
        Ok(())
    }

    fn while_loop(&mut self, x: &FlowControl) -> Result<(), Refusal> {
        let FlowControl { expr, body, .. } = x;
        let forever = matches!(expr, Expr::Unit(..) | Expr::BoolConstant(true, ..));
        let head = self.here();
        let unless = if forever {
            None
        } else {
            self.expr(expr)?;
            let unless = self.emit(Op::JumpUnless(0, expr.position()));
            self.values -= 1;
            Some(unless)
        };
        self.loops.push(Loop {
            head,
            breaks: Vec::new(),
            unwind: self.unwind(true),
        });
        if !body.is_empty() {
            self.block(body)?;
            self.emit(Op::Discard);
            self.values -= 1;
        }
        self.emit(Op::Jump(head));
        let exit = self.here();
        if let Some(unless) = unless {
            self.patch(unless, exit);
        }
        self.constant(Dynamic::UNIT);
        let landing = self.here();
        let lowered = self.loops.pop().expect("the loop pushed");
        for at in lowered.breaks {
            self.patch(at, landing);
        }
        Ok(())
    }

    fn for_loop(
        &mut self,
        var: &ImmutableString,
        counter: Option<&ImmutableString>,
        x: &FlowControl,
        var_pos: Position,
    ) -> Result<(), Refusal> {
        let FlowControl { expr, body, .. } = x;
        self.expr(expr)?;
        self.emit(Op::For(Box::new(For {
            var: var.clone(),
            counter: counter.cloned(),
            expr_pos: expr.start_position(),
        })));
        self.values -= 1;
        self.iterations += 1;
        let depth = self.locals.len();
        let counter_slot = counter.map(|counter| {
            self.locals.push(counter.clone());
            self.locals.len() - 1
        });
        self.locals.push(var.clone());
        let var_slot = self.locals.len() - 1;
        let head = self.emit(Op::Next(Box::new(Next {
            exit: 0,
            var: var_slot,
            counter: counter_slot,
            expr_pos: expr.position(),
            var_pos,
            drain: body.is_empty(),
        })));
        self.loops.push(Loop {
            head,
            breaks: Vec::new(),
            unwind: self.unwind(true),
        });
        if !body.is_empty() {
            self.block(body)?;
            self.emit(Op::Discard);
            self.values -= 1;
        }
        self.emit(Op::Jump(head));
        let exit = self.here();
        self.patch(head, exit);
        self.constant(Dynamic::UNIT);
        let landing = self.here();
        let lowered = self.loops.pop().expect("the loop pushed");
        for at in lowered.breaks {
            self.patch(at, landing);
        }
        self.emit(Op::EndFor(depth));
        self.iterations -= 1;
        self.locals.truncate(depth);
        Ok(())
    }

    /// What a jump to the innermost loop's head or end leaves here.
    fn unwind(&self, keep: bool) -> Unwind {
        Unwind {
            values: self.values,
            iterations: self.iterations,
            blocks: self.blocks,
            depth: self.locals.len(),
            keep,
        }
    }

    fn break_loop(&mut self, expr: Option<&Expr>, is_break: bool) -> Result<(), Refusal> {
        let Some(innermost) = self.loops.last() else {
            return Err("a `break` outside a loop".into());
        };
        let (head, unwind) = (innermost.head, innermost.unwind);
        if is_break {
            match expr {
                Some(expr) => self.expr(expr)?,
                None => self.constant(Dynamic::UNIT),
            }
            self.emit(Op::Unwind(unwind));
            let at = self.emit(Op::Jump(0));
            self.values -= 1;
            self.loops.last_mut().expect("checked").breaks.push(at);
        } else {
            if let Some(expr) = expr {
                self.expr(expr)?;
                self.emit(Op::Pop);
                self.values -= 1;
            }
            self.emit(Op::Unwind(Unwind {
                keep: false,
                ..unwind
            }));
            self.emit(Op::Jump(head));
        }
        Ok(())
    }

    /// An expression, leaving its value as `eval_expr` gives it.
    fn expr(&mut self, expr: &Expr) -> Result<(), Refusal> {
        if let Some(value) = literal(expr) {
            self.constant(value);
            return Ok(());
        }
        match expr {
            Expr::DynamicConstant(value, ..) => {
                self.push(Op::Closure(value.clone()));
                Ok(())
            }
            Expr::Variable(..) => {
                match self.var(expr)? {
                    Var::Slot(slot) => self.push(Op::Local {
                        slot,
                        flatten: false,
                    }),
                    Var::Place => self.push(Op::Place {
                        expr: Box::new(expr.clone()),
                        flatten: false,
                    }),
                }
                Ok(())
            }
            Expr::ThisPtr(pos) => {
                self.push(Op::This {
                    pos: *pos,
                    flatten: false,
                });
                Ok(())
            }
            Expr::FnCall(call, pos) => self.call(call, *pos),
            Expr::Array(items, ..) => {
                for item in items {
                    self.expr(item)?;
                    self.flatten();
                }
                self.emit(Op::Array(items.len()));
                self.values -= items.len();
                self.values += 1;
                Ok(())
            }
            Expr::And(items, ..) => self.logic(items, true),
            Expr::Or(items, ..) => self.logic(items, false),
            Expr::Stmt(block) => self.block(block),
            Expr::Index(..) | Expr::Dot(..) => self.chain(expr, None),
            Expr::Map(..) => Err("a map".into()),
            Expr::Property(x, ..) => Err(format!("the property `{}`", x.2)),
            Expr::MethodCall(..) => Err("a method call outside a chain".into()),
            #[allow(unreachable_patterns)]
            _ => Err("an expression the slot engine doesn't lower".into()),
        }
    }

    /// `a && b && ..` (`all`) or `a || b || ..`.
    fn logic(&mut self, items: &[Expr], all: bool) -> Result<(), Refusal> {
        let mut decided = Vec::new();
        for item in items {
            self.expr(item)?;
            let at = if all {
                self.emit(Op::JumpUnless(0, item.position()))
            } else {
                self.emit(Op::JumpIf(0, item.position()))
            };
            self.values -= 1;
            decided.push(at);
        }
        self.constant(all.into());
        let done = self.emit(Op::Jump(0));
        self.values -= 1;
        let short = self.here();
        for at in decided {
            self.patch(at, short);
        }
        self.constant((!all).into());
        let end = self.here();
        self.patch(done, end);
        Ok(())
    }

    /// What a variable names: a local the body declared or a parameter,
    /// or a place a `&mut` reaches.
    fn var(&self, expr: &Expr) -> Result<Var, Refusal> {
        let Expr::Variable(v, short, ..) = expr else {
            unreachable!("a variable");
        };
        let (long, name, namespace, _) = &**v;
        if !namespace.is_empty() {
            return Err("a qualified variable".into());
        }
        if short.is_none()
            && long.is_none()
            && (name.starts_with(KEYWORD_SLOT_OF)
                || name.starts_with(KEYWORD_THROUGH)
                || name.starts_with(KEYWORD_HELD))
        {
            return Ok(Var::Place);
        }
        self.slot(expr).map(Var::Slot)
    }

    /// The part of a local or `this` below literal field slots that `place`
    /// names, by the local's slot: `None` where its root is no local of
    /// the body's, or a place a closure reaches.
    fn part(&self, place: &Expr) -> Option<Part> {
        let (root, slots) = crate::func::call::lent_place(place)?;
        let root = match root {
            Expr::ThisPtr(..) => Root::This,
            Expr::Variable(v, ..) if !v.1.starts_with(crate::engine::KEYWORD_HELD) => {
                match self.var(root).ok()? {
                    Var::Slot(slot) => Root::Local(slot),
                    Var::Place => return None,
                }
            }
            _ => return None,
        };
        Some(Part {
            root,
            slots: slots.into_iter().collect(),
        })
    }

    /// The places `args` lend, each by its local's slot where every one
    /// has one.
    fn loans(&self, args: &[Expr]) -> Loans {
        let lent: Vec<&Expr> = args
            .iter()
            .filter_map(crate::func::call::lent_local)
            .collect();
        if lent.is_empty() {
            return Loans::None;
        }
        lent.into_iter()
            .map(|place| self.part(place))
            .collect::<Option<Box<[Part]>>>()
            .map_or(Loans::Named, Loans::Parts)
    }

    /// The slot of a local the body declared, or a parameter.
    fn slot(&self, expr: &Expr) -> Result<usize, Refusal> {
        let Expr::Variable(v, short, ..) = expr else {
            unreachable!("a variable");
        };
        let (long, name, ..) = &**v;
        let index = match short {
            Some(short) => usize::from(short.get()),
            None => long.map_or(0, std::num::NonZeroUsize::get),
        };
        if index > 0 {
            return self.slot_at(index, name);
        }
        self.locals
            .iter()
            .rposition(|local| local == name)
            .ok_or_else(|| format!("`{name}`, which isn't one of its locals"))
    }

    /// The slot `index` entries down from the scope's top, which must hold
    /// `name`.
    fn slot_at(&self, index: usize, name: &ImmutableString) -> Result<usize, Refusal> {
        self.locals
            .len()
            .checked_sub(index)
            .filter(|&slot| self.locals[slot] == *name)
            .ok_or_else(|| format!("`{name}`, which its index doesn't reach"))
    }

    /// A call, leaving its value.
    fn call(&mut self, call: &FnCallExpr, pos: Position) -> Result<(), Refusal> {
        if !call.namespace.is_empty() {
            return Err("a qualified call".into());
        }
        if call.capture_parent_scope {
            return Err("a call that captures its scope".into());
        }
        let args = &call.args[..];
        if let Some(op) = &call.op_token {
            if args.len() == 2 {
                for arg in args {
                    self.expr(arg)?;
                    self.flatten();
                }
                self.emit(Op::Binary(Box::new(Operator {
                    call: call.clone(),
                    scalar: Scalar::of(op),
                    pos,
                    flatten: false,
                })));
                self.values -= 1;
                return Ok(());
            }
            if args.len() == 1 && *op == Token::Bang {
                self.expr(&args[0])?;
                self.flatten();
                self.emit(Op::Not(Box::new(Operator {
                    call: call.clone(),
                    scalar: None,
                    pos,
                    flatten: false,
                })));
                return Ok(());
            }
        }
        let name = call.name.as_str();
        if call.op_token.is_none()
            && name == crate::naming::NARROW
            && let [value, code, message] = args
            && let Some(code) = code.get_literal_value(None)
            && let Ok(code) = code.as_int()
            && let Some(message) = message.get_literal_value(None)
            && let Some(message) = message.read_lock::<ImmutableString>()
        {
            let message = message.clone();
            self.expr(value)?;
            self.flatten();
            self.emit(Op::Narrow(Box::new(Narrow { code, message, pos })));
            return Ok(());
        }
        // A value passed to a generic parameter is tagged where it is:
        // a plain shape's keeps its value, an unsigned or `f32` one's
        // takes its tag.
        if call.op_token.is_none()
            && let Some(rest) = name.strip_prefix(crate::naming::TAG_SHAPED)
            && let Some(shape) = rest.split('.').next()
            && (shape == "p" || Tag::of(shape).is_some())
            && let [value] = args
        {
            self.expr(value)?;
            self.flatten();
            if let Some(tag) = Tag::of(shape) {
                self.emit(Op::Tag(tag));
            }
            return Ok(());
        }
        if call.op_token.is_none() {
            match (name, args) {
                (KEYWORD_MOVE, [arg]) => return self.moved(arg),
                (KEYWORD_LEND, [arg]) => return self.lent(arg),
                (KEYWORD_PASS, [arg]) => {
                    self.expr(arg)?;
                    self.flatten();
                    return Ok(());
                }
                (KEYWORD_DROP, [arg]) => {
                    self.expr(arg)?;
                    self.emit(Op::Pop);
                    self.values -= 1;
                    self.constant(Dynamic::UNIT);
                    return Ok(());
                }
                (KEYWORD_LOCATE, [place, start]) => return self.locate(place, start, pos),
                (KEYWORD_FN_PTR_CURRY, [function, curried @ ..]) if !curried.is_empty() => {
                    self.expr(function)?;
                    self.emit(Op::CurryOf(function.start_position()));
                    for arg in curried {
                        self.expr(arg)?;
                    }
                    self.emit(Op::Curry(curried.len()));
                    self.values -= curried.len();
                    return Ok(());
                }
                (KEYWORD_SHARE, [path]) => {
                    self.expr(path)?;
                    self.emit(Op::SharePath(path.start_position()));
                    return Ok(());
                }
                (KEYWORD_REF, [path]) => {
                    self.expr(path)?;
                    self.emit(Op::RefPath(path.start_position()));
                    return Ok(());
                }
                (
                    KEYWORD_FN_PTR_CALL | KEYWORD_FN_PTR_CURRY | KEYWORD_LEND | KEYWORD_PASS
                    | KEYWORD_DROP | KEYWORD_COPY_CLOSURE | KEYWORD_MOVE | KEYWORD_CLEAR
                    | KEYWORD_LOCATE | KEYWORD_SHARE | KEYWORD_REF,
                    _,
                ) => return Err(format!("`{name}`")),
                _ => {}
            }
        }
        let loans = self.loans(args);
        let site = |first, values| {
            Op::Call(Box::new(Call {
                call: call.clone(),
                pos,
                first,
                values,
                loans: loans.clone(),
                flatten: false,
                check: Checked::of(&call.name, call.args.len(), false),
            }))
        };
        match args.split_first() {
            Some((Expr::ThisPtr(this_pos), rest)) => {
                // The receiver by reference when it's a plain value, else
                // a copy of it, evaluated first, as the tree-walker's arms.
                let arm = self.emit(Op::ThisArm { by_ref: 0 });
                self.push(Op::This {
                    pos: *this_pos,
                    flatten: false,
                });
                self.flatten();
                for arg in rest {
                    self.call_arg(arg)?;
                }
                self.emit(site(First::Value, args.len()));
                self.values -= args.len();
                let done = self.emit(Op::Jump(0));
                let by_ref = self.here();
                self.patch(arm, by_ref);
                for arg in rest {
                    self.call_arg(arg)?;
                }
                self.emit(site(First::This, rest.len()));
                self.values -= rest.len();
                let end = self.here();
                self.patch(done, end);
            }
            Some((first @ Expr::Variable(..), rest)) => {
                let first = match self.var(first)? {
                    Var::Slot(slot) => First::Local(slot),
                    Var::Place => First::Place(Box::new(first.clone())),
                };
                for arg in rest {
                    self.call_arg(arg)?;
                }
                self.emit(site(first, rest.len()));
                self.values -= rest.len();
            }
            _ => {
                for arg in args {
                    self.call_arg(arg)?;
                }
                self.emit(site(First::Value, args.len()));
                self.values -= args.len();
            }
        }
        self.values += 1;
        Ok(())
    }

    /// A call's argument, as `call_arg` gives it.
    fn call_arg(&mut self, arg: &Expr) -> Result<(), Refusal> {
        if let Some(lent) = crate::func::call::lent_local(arg) {
            return self.lent(lent);
        }
        if let Expr::FnCall(call, ..) = arg
            && call.name == KEYWORD_PASS
            && call.op_token.is_none()
            && let [passed] = &call.args[..]
        {
            return self.expr(passed);
        }
        self.expr(arg)?;
        self.flatten();
        Ok(())
    }

    /// `__rawr_locate(place, start)`: `start`, then the operands of the
    /// place's chain, which is not read.
    fn locate(&mut self, place: &Expr, start: &Expr, pos: Position) -> Result<(), Refusal> {
        self.expr(start)?;
        let mut evaluated = 0;
        let layout = match place {
            Expr::Index(chain, ..) => self.operands(place, &chain.rhs, &mut evaluated)?,
            _ => Vec::new(),
        };
        self.emit(Op::Locate {
            layout: layout.into_boxed_slice(),
            pos,
        });
        self.values -= evaluated;
        Ok(())
    }

    /// `__rawr_move(arg)`.
    fn moved(&mut self, arg: &Expr) -> Result<(), Refusal> {
        match arg {
            Expr::ThisPtr(pos) => self.push(Op::MoveThis(*pos)),
            Expr::Variable(..) => match self.var(arg)? {
                Var::Slot(slot) => self.push(Op::MoveLocal(slot)),
                Var::Place => self.push(Op::MovePlace(Box::new(arg.clone()))),
            },
            Expr::Index(..) => {
                let at = self.emit(Op::MovePart {
                    place: Box::new(arg.clone()),
                    part: self.part(arg).map(Box::new),
                    skip: 0,
                });
                self.expr(arg)?;
                self.flatten();
                let end = self.here();
                self.patch(at, end);
            }
            _ => {
                self.expr(arg)?;
                self.flatten();
            }
        }
        Ok(())
    }

    /// `__rawr_lend(arg)`.
    fn lent(&mut self, arg: &Expr) -> Result<(), Refusal> {
        let at = self.emit(Op::Lend {
            place: Box::new(arg.clone()),
            part: self.part(arg).map(Box::new),
            skip: 0,
        });
        self.expr(arg)?;
        self.flatten();
        let end = self.here();
        self.patch(at, end);
        Ok(())
    }

    /// A dot or index chain, read, or assigned through with the new value
    /// on top.
    fn chain(
        &mut self,
        expr: &Expr,
        assign: Option<&crate::ast::OpAssignment>,
    ) -> Result<(), Refusal> {
        let (Expr::Index(x, ..) | Expr::Dot(x, ..)) = expr else {
            unreachable!("a chain");
        };
        let BinaryExpr { lhs, rhs } = &**x;
        let before = self.values;
        // Literal slots below a local or `this`: the walk's operands are
        // the slots themselves, which the instruction holds.
        let root = match lhs {
            Expr::ThisPtr(..) => Some(Root::This),
            Expr::Variable(..) => match self.var(lhs)? {
                Var::Slot(slot) => Some(Root::Local(slot)),
                // The walk finds the place by its name.
                Var::Place => Some(Root::Place),
            },
            _ => None,
        };
        if let (
            Some(root @ (Root::Local(..) | Root::This)),
            Expr::Dot(..),
            Expr::MethodCall(m, pos),
            None,
        ) = (root, expr, rhs, assign)
        {
            for arg in &m.args {
                self.call_arg(arg)?;
            }
            self.emit(Op::Method(Box::new(Method {
                root,
                call: (**m).clone(),
                pos: *pos,
                this_pos: lhs.position(),
                loans: self.loans(&m.args),
                flatten: false,
                check: Checked::of(&m.name, m.args.len(), true),
            })));
            self.values = before + 1;
            return Ok(());
        }
        if let (Some(root @ (Root::Local(..) | Root::This)), Some(slots)) = (root, fields(expr)) {
            self.emit(Op::Chain(Box::new(Chain {
                expr: expr.clone(),
                layout: Box::default(),
                start: false,
                local: match root {
                    Root::Local(slot) => Some(slot),
                    Root::This | Root::Place => None,
                },
                fields: Some(Fields { root, slots }),
                assign: assign.cloned(),
                flatten: false,
            })));
            match assign {
                Some(..) => self.values -= 1,
                None => self.values += 1,
            }
            return Ok(());
        }
        let mut evaluated = 0;
        let layout = match (rhs, expr) {
            // A getter or setter takes no operand, as a method call with
            // no arguments takes none.
            (Expr::Property(..), Expr::Dot(..)) => Vec::new(),
            (Expr::Property(x, ..), _) => return Err(format!("the property `{}`", x.2)),
            (_, Expr::Index(..)) if literal(rhs).is_some() => {
                self.constant(literal(rhs).expect("checked"));
                vec![0]
            }
            (Expr::MethodCall(m, ..), Expr::Dot(..)) if m.args.is_empty() => Vec::new(),
            _ => self.operands(expr, rhs, &mut evaluated)?,
        };
        assert_eq!(
            self.values - before,
            layout.len(),
            "each operand of the layout pushes one value"
        );
        let start = match (root, assign) {
            (Some(..), _) => false,
            (None, Some(..)) => return Err("an assignment to an expression".into()),
            (None, None) => {
                if crate::func::call::lent_local(lhs).is_some() {
                    self.call_arg(lhs)?;
                } else {
                    self.expr(lhs)?;
                }
                true
            }
        };
        self.emit(Op::Chain(Box::new(Chain {
            expr: expr.clone(),
            layout: layout.into_boxed_slice(),
            start,
            local: match root {
                Some(Root::Local(slot)) => Some(slot),
                _ => None,
            },
            fields: None,
            assign: assign.cloned(),
            flatten: false,
        })));
        self.values = before;
        match assign {
            // The new value under the operands is taken too.
            Some(..) => self.values -= 1,
            None => self.values += 1,
        }
        Ok(())
    }

    /// The operands `eval_dot_index_chain_arguments` evaluates for `expr`
    /// under `parent`, evaluated in its order. Gives, for each operand in
    /// the order it leaves them, which one was evaluated.
    fn operands(
        &mut self,
        parent: &Expr,
        expr: &Expr,
        evaluated: &mut usize,
    ) -> Result<Vec<usize>, Refusal> {
        let dotting = matches!(parent, Expr::Dot(..));
        match expr {
            Expr::MethodCall(m, ..) if dotting => {
                let mut ids = Vec::with_capacity(m.args.len());
                for arg in &m.args {
                    self.call_arg(arg)?;
                    ids.push(*evaluated);
                    *evaluated += 1;
                }
                Ok(ids)
            }
            Expr::Property(..) if dotting => Ok(Vec::new()),
            Expr::Index(x, ..) | Expr::Dot(x, ..)
                if !parent.options().intersects(ASTFlags::BREAK) =>
            {
                let BinaryExpr { lhs, rhs } = &**x;
                let mut first = Vec::new();
                match lhs {
                    Expr::Property(..) if dotting => {}
                    Expr::MethodCall(m, ..) if dotting => {
                        for arg in &m.args {
                            self.call_arg(arg)?;
                            first.push(*evaluated);
                            *evaluated += 1;
                        }
                    }
                    _ if !dotting => {
                        self.expr(lhs)?;
                        self.flatten();
                        first.push(*evaluated);
                        *evaluated += 1;
                    }
                    _ => return Err("a chain step the slot engine doesn't lower".into()),
                }
                let mut ids = self.operands(expr, rhs, evaluated)?;
                ids.extend(first);
                Ok(ids)
            }
            _ if !dotting => {
                self.expr(expr)?;
                self.flatten();
                let id = *evaluated;
                *evaluated += 1;
                Ok(vec![id])
            }
            _ => Err("a chain step the slot engine doesn't lower".into()),
        }
    }
}

/// A literal's value, as `get_literal_value` gives it to an evaluation; a
/// function pointer constant, which takes the call's environment, isn't
/// one here.
fn literal(expr: &Expr) -> Option<Dynamic> {
    if let Expr::DynamicConstant(value, ..) = expr
        && value.is_fnptr()
    {
        return None;
    }
    expr.get_literal_value(None)
}

/// The literal slots of a chain of indexes, `x[0][1]`, read or assigned
/// through: `None` for any other chain.
fn fields(expr: &Expr) -> Option<Box<[usize]>> {
    let Expr::Index(x, options, ..) = expr else {
        return None;
    };
    let mut slots = Vec::new();
    let mut step = &x.rhs;
    let mut terminal = options.intersects(ASTFlags::BREAK);
    loop {
        match step {
            Expr::IntegerConstant(slot, ..) if terminal => {
                slots.push(usize::try_from(*slot).ok()?);
                return Some(slots.into_boxed_slice());
            }
            Expr::Index(x, options, ..) if !terminal => {
                let Expr::IntegerConstant(slot, ..) = x.lhs else {
                    return None;
                };
                slots.push(usize::try_from(slot).ok()?);
                terminal = options.intersects(ASTFlags::BREAK);
                step = &x.rhs;
            }
            _ => return None,
        }
    }
}
