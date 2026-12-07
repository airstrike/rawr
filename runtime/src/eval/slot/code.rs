//! The slot engine's instructions: a function's body as a flat list the
//! engine steps through, with every local at a slot fixed when it lowered.

use crate::ast::{Expr, FnCallExpr, NominalPattern, OpAssignment};
use crate::tokenizer::Token;
use crate::types::dynamic::AccessMode;
use crate::{Dynamic, ImmutableString, Position};

/// A function's body, lowered (`super::lower`).
pub(crate) struct Code {
    pub(super) ops: Vec<Op>,
    /// The node each instruction's statement starts at, if one does, for a
    /// debugger registered while a frame runs.
    #[cfg(feature = "debugging")]
    pub(super) steps: Vec<Option<Box<super::step::Node>>>,
}

/// One instruction. Each reads and leaves values on the frame's operand
/// stack, and reaches a local by its slot: its place in the scope from the
/// function's first parameter, where the tree-walker keeps it too.
pub(super) enum Op {
    /// Push a literal.
    Const(Dynamic),
    /// Push a local's value, read as the tree-walker reads a variable: a
    /// copy, or a shared local's handle, flattened when `flatten`.
    Local { slot: usize, flatten: bool },
    /// Push a copy of `this`, flattened when `flatten`.
    This { pos: Position, flatten: bool },
    /// Push what the place a `&mut` reaches holds, by the name the
    /// variable `expr` gives it (`__rawr_through_x`, `__rawr_slot_of_x`,
    /// `__rawr_in_held_x`), flattened when `flatten`.
    Place { expr: Box<Expr>, flatten: bool },
    /// Push a closure, its environment the call's own.
    Closure(Box<Dynamic>),
    /// Make the locals at these slots shared where they are, for a closure
    /// to capture.
    Share(Box<[usize]>),
    /// `__rawr_locate(place, root)`: the root under the place's chain
    /// operands, which `layout` orders as for a chain.
    Locate { layout: Box<[usize]>, pos: Position },
    /// `__rawr_curry(f, ..)`'s function on top, which must be a function
    /// pointer.
    CurryOf(Position),
    /// `__rawr_curry(f, ..)`: the function under its `count` new curried
    /// arguments.
    Curry(usize),
    /// `__rawr_share(path)`, the path on top.
    SharePath(Position),
    /// `__rawr_ref(path)`, the path on top.
    RefPath(Position),
    /// `__rawr_move(x)` of a local: its value, leaving `()` in it.
    MoveLocal(usize),
    /// `__rawr_move(self)`: the receiver's value, leaving `()` in it.
    MoveThis(Position),
    /// `__rawr_move(x)` of the place a `&mut` reaches, by its variable.
    MovePlace(Box<Expr>),
    /// `__rawr_move(x[i]..)`: the part taken out where it is, or, when it
    /// can't be, the code after this reads it and goes on at `skip`. The
    /// part is found by `part`'s slot, or by `place`'s names without one.
    MovePart {
        place: Box<Expr>,
        part: Option<Box<Part>>,
        skip: usize,
    },
    /// `__rawr_lend(x[i]..)`: the place's shared handle, or, when it can't
    /// be lent, the code after this reads it and goes on at `skip`. The
    /// place is found by `part`'s slot, or by `place`'s names without one.
    Lend {
        place: Box<Expr>,
        part: Option<Box<Part>>,
        skip: usize,
    },
    /// Flatten the value on top.
    Flatten,
    /// Settle the value on top (`scope::settle`) and drop it: a statement's
    /// value no one reads.
    Discard,
    /// Intern the string on top.
    Intern,
    /// Drop the value on top.
    Pop,
    /// Drop the value under the top.
    Nip,
    /// An array of the top `n` values.
    Array(usize),
    /// A binary operator, its operands on top.
    Binary(Box<Operator>),
    /// `!`, its operand on top.
    Not(Box<Operator>),
    /// `\0rawr.number.narrow(value, code, message)` of the value on top,
    /// which `f32` arithmetic and integer arithmetic of a narrow kind wrap
    /// their result in (`lower_nominal::narrow`).
    Narrow(Box<Narrow>),
    /// `\0rawr.number.unsigned.shaped.{u,f}.flags(value)` of the value on
    /// top: an integer tagged unsigned, or a float tagged `f32`, as a
    /// value passed to a generic parameter is (`compare::tag_unsigned`).
    Tag(Tag),
    /// A call, its arguments on top.
    Call(Box<Call>),
    /// Go on at `by_ref` when `this` is a plain value, so a call takes it
    /// by reference; else on, to the code that copies it.
    ThisArm { by_ref: usize },
    /// A dot or index chain, its operands on top.
    Chain(Box<Chain>),
    /// A method call on a local or `this`, its arguments on top.
    Method(Box<Method>),
    /// The error the tree-walker gives when `this` is not bound.
    ThisBound(Position),
    /// Pop a `bool` and go on at the target when it is false.
    JumpUnless(usize, Position),
    /// Pop a `bool` and go on at the target when it is true.
    JumpIf(usize, Position),
    /// Go on at the target.
    Jump(usize),
    /// `let`: bind the value on top, flattened and interned, as a new
    /// local. `end` is where the block's value is complete, for a scope
    /// frame the value opens.
    Let {
        name: ImmutableString,
        access: AccessMode,
        flatten: bool,
        end: usize,
    },
    /// `let` into a slot the block declared already, the value flattened
    /// and interned.
    SetLocal {
        slot: usize,
        access: AccessMode,
        flatten: bool,
        end: usize,
    },
    /// An assignment to a local, `this` or a part of one, the new value on
    /// top.
    Assign(Box<Assign>),
    /// Start a block: the global state its end restores.
    Enter,
    /// End a block, its locals from slot `depth` on gone.
    Leave(usize),
    /// The locals from slot `depth` on gone: a match arm's bindings.
    Rewind(usize),
    /// Leave every block, loop and value a `break` or `continue` jumps
    /// out of, keeping the value on top when `keep`.
    Unwind(Unwind),
    /// Start a `for` loop over the value on top.
    For(Box<For>),
    /// The loop's next item, or on at `exit` once there is none.
    Next(Box<Next>),
    /// End a `for` loop: its iterator and locals gone, the value on top
    /// kept.
    EndFor(usize),
    /// Match the subject on top against one enum case, binding its
    /// payload in new slots; on at `miss` when it doesn't match.
    Case(Box<Case>),
    /// A statement's start, where a debugger registered while this frame
    /// runs stops it, shown the node the tree-walker shows it there.
    #[cfg(feature = "debugging")]
    Step(Box<super::step::Node>),
    /// Return the value on top.
    Return,
    /// Throw the value on top.
    Throw(Position),
}

/// An operator call.
pub(super) struct Operator {
    pub(super) call: FnCallExpr,
    /// The operator as an instruction of its own on two integers or two
    /// floats, which `call` runs on any other operands.
    pub(super) scalar: Option<Scalar>,
    pub(super) pos: Position,
    /// Whether its value is flattened.
    pub(super) flatten: bool,
}

/// An arithmetic or comparison operator the engine runs itself on two
/// integers or two floats, as the built-in operators run it.
#[derive(Clone, Copy)]
pub(super) enum Scalar {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Scalar {
    pub(super) const fn of(token: &Token) -> Option<Self> {
        Some(match token {
            Token::Plus => Self::Add,
            Token::Minus => Self::Subtract,
            Token::Multiply => Self::Multiply,
            Token::Divide => Self::Divide,
            Token::Modulo => Self::Remainder,
            Token::EqualsTo => Self::Equal,
            Token::NotEqualsTo => Self::NotEqual,
            Token::LessThan => Self::Less,
            Token::LessThanEqualsTo => Self::LessOrEqual,
            Token::GreaterThan => Self::Greater,
            Token::GreaterThanEqualsTo => Self::GreaterOrEqual,
            _ => return None,
        })
    }
}

/// `\0rawr.number.narrow`'s kind and overflow message, which the lowering
/// writes as literals.
pub(super) struct Narrow {
    pub(super) code: crate::INT,
    pub(super) message: ImmutableString,
    pub(super) pos: Position,
}

/// The tag [`Op::Tag`] gives the value of its kind.
#[derive(Clone, Copy)]
pub(super) enum Tag {
    /// An integer's, as an unsigned one's.
    Unsigned,
    /// A float's, as an `f32`'s.
    Single,
}

impl Tag {
    /// The tag of the shape `shape` that a tagging call's name gives, as
    /// the lowering writes it: `u` or `f`. `None` for any other shape,
    /// which the call tags itself.
    pub(super) fn of(shape: &str) -> Option<Self> {
        match shape {
            "u" => Some(Self::Unsigned),
            "f" => Some(Self::Single),
            _ => None,
        }
    }
}

/// A call's site and how its first argument is passed.
pub(super) struct Call {
    pub(super) call: FnCallExpr,
    pub(super) pos: Position,
    pub(super) first: First,
    /// How many values the call takes off the stack.
    pub(super) values: usize,
    /// The places its arguments lend (`__rawr_lend`), which the call's end
    /// makes plain again.
    pub(super) loans: Loans,
    /// Whether its value is flattened.
    pub(super) flatten: bool,
    /// For a match subject's check, the schema it passed.
    pub(super) check: Option<Box<Checked>>,
}

/// A script type's own check of a value, a receiver's entry check
/// (`validate`) or a match subject's (`match-subject`), and the schema of
/// the value it last passed where its site settled. The check depends on
/// the value's identity, schema and member count alone, which its schema
/// names, so a value of that very schema passes it again.
pub(super) struct Checked {
    passed: std::sync::Mutex<Option<crate::program::schema::Fingerprint>>,
}

impl Checked {
    /// The check a call of `name` with `count` arguments, a method's
    /// receiver among them, makes: `None` for any other call.
    pub(super) fn of(name: &str, count: usize, method: bool) -> Option<Box<Self>> {
        let operation = name
            .strip_prefix(crate::naming::NOMINAL)?
            .rsplit('.')
            .next()?;
        let checks = match (operation, method) {
            ("validate", true) => count == 0,
            ("match-subject", false) => count == 1,
            _ => false,
        };
        checks.then(|| {
            Box::new(Self {
                passed: std::sync::Mutex::new(None),
            })
        })
    }

    /// Whether `value` is of the schema this check last passed.
    pub(super) fn passes(&self, value: &crate::Dynamic) -> bool {
        let Some(schema) = schema(value) else {
            return false;
        };
        self.passed
            .try_lock()
            .is_ok_and(|passed| passed.as_ref().is_some_and(|passed| passed.is(schema)))
    }

    /// Keep the schema of `value`, which this check passed.
    pub(super) fn pass(&self, value: &crate::Dynamic) {
        if let Some(schema) = schema(value)
            && let Ok(mut passed) = self.passed.try_lock()
            && !passed.as_ref().is_some_and(|passed| passed.is(schema))
        {
            *passed = Some(schema.clone());
        }
    }
}

/// The schema of a script type's value held plainly.
fn schema(value: &crate::Dynamic) -> Option<&crate::program::schema::Fingerprint> {
    match &value.0 {
        crate::types::dynamic::Union::Struct(value, ..) => Some(value.schema()),
        crate::types::dynamic::Union::Enum(value, ..) => Some(value.schema()),
        _ => None,
    }
}

/// How a call's first argument is passed, as the tree-walker passes it.
pub(super) enum First {
    /// Every argument is a value on the stack.
    Value,
    /// The local at this slot, by reference unless it is shared.
    Local(usize),
    /// The place a `&mut` reaches, by its variable.
    Place(Box<Expr>),
    /// `this`, by reference.
    This,
}

/// A dot or index chain.
pub(super) struct Chain {
    /// The chain itself, whose shape the walk follows.
    pub(super) expr: Expr,
    /// For each operand the walk takes, in its order, which one the code
    /// evaluated, in evaluation order. Empty for `fields`, whose slots
    /// are the operands.
    pub(super) layout: Box<[usize]>,
    /// Whether the chain starts at an expression, whose value is on top,
    /// above the operands.
    pub(super) start: bool,
    /// The slot of the local the chain starts at, which its walk reaches
    /// there rather than by its name.
    pub(super) local: Option<usize>,
    /// A field read or write through literal slots below a local or
    /// `this`, reached directly when every value on the way is a plain
    /// struct.
    pub(super) fields: Option<Fields>,
    /// The assignment through the chain, its new value under the operands.
    pub(super) assign: Option<OpAssignment>,
    /// Whether a read's value is flattened.
    pub(super) flatten: bool,
}

/// A method call on a local or `this`: the chain `x.m(..)` whose walk is
/// the call alone.
pub(super) struct Method {
    pub(super) root: Root,
    pub(super) call: FnCallExpr,
    pub(super) pos: Position,
    /// Where `this` is, for the error when it is not bound.
    pub(super) this_pos: Position,
    /// The places its arguments lend (`__rawr_lend`).
    pub(super) loans: Loans,
    /// Whether its value is flattened.
    pub(super) flatten: bool,
    /// For a receiver's entry check, the schema it passed.
    pub(super) check: Option<Box<Checked>>,
}

/// A part of a local or `this` below literal field slots, which a loan or
/// a move reaches by the local's slot.
#[derive(Clone)]
pub(super) struct Part {
    pub(super) root: Root,
    pub(super) slots: Box<[usize]>,
}

/// The places a call's arguments lend.
#[derive(Clone)]
pub(super) enum Loans {
    /// None.
    None,
    /// These parts, each found by its local's slot.
    Parts(Box<[Part]>),
    /// Places found by their names, as the tree-walker finds them: some
    /// argument's place has no slot.
    Named,
}

/// The fields a chain reaches below its root.
pub(super) struct Fields {
    pub(super) root: Root,
    pub(super) slots: Box<[usize]>,
}

/// Where a chain or an assignment starts.
#[derive(Clone, Copy)]
pub(super) enum Root {
    Local(usize),
    This,
    /// The place a `&mut` reaches, by the assigned variable's name.
    Place,
}

/// An assignment to a local or `this`.
pub(super) struct Assign {
    pub(super) root: Root,
    pub(super) op: OpAssignment,
    /// The assigned expression, which names the local in an error.
    pub(super) lhs: Expr,
}

/// What a jump out of blocks and loops leaves.
#[derive(Clone, Copy)]
pub(super) struct Unwind {
    pub(super) values: usize,
    pub(super) iterations: usize,
    pub(super) blocks: usize,
    pub(super) depth: usize,
    pub(super) keep: bool,
}

/// A `for` loop's start.
pub(super) struct For {
    pub(super) var: ImmutableString,
    pub(super) counter: Option<ImmutableString>,
    pub(super) expr_pos: Position,
}

/// A `for` loop's step.
pub(super) struct Next {
    pub(super) exit: usize,
    pub(super) var: usize,
    pub(super) counter: Option<usize>,
    pub(super) expr_pos: Position,
    pub(super) var_pos: Position,
    /// The body is empty: the items are drawn and nothing else.
    pub(super) drain: bool,
}

/// One enum case of a `match`.
pub(super) struct Case {
    /// The place a `match` on `__rawr_through_x` matches where it is: the
    /// local holding its path, whether the subject is `Some(&mut place)`,
    /// and the subject.
    pub(super) place: Option<(ImmutableString, bool, Box<Expr>)>,
    pub(super) pattern: NominalPattern,
    /// The names the case binds, in the order its slots take them.
    pub(super) names: Box<[ImmutableString]>,
    pub(super) pos: Position,
    pub(super) miss: usize,
}
