//! The node a statement's first step shows a debugger: the node the
//! tree-walker passes its first debugger check for the statement, as a
//! shell of the same kind at the same position, without the statement's
//! insides. A debugger finds its stops by a node's kind and position.

use crate::ast::{BinaryExpr, Expr, FlowControl, Stmt, StmtBlock, SwitchCasesCollection};
use crate::Position;

/// A step's node.
pub(super) enum Node {
    Stmt(Stmt),
    Expr(Expr),
}

/// The node `stmt`'s first step shows, or `None` when its first step is
/// a statement's inside it, as a block's in an expression.
pub(super) fn of(stmt: &Stmt) -> Option<Node> {
    let flow = |pos: Position| FlowControl {
        expr: Expr::Unit(pos),
        body: StmtBlock::empty(pos),
        branch: StmtBlock::empty(pos),
    };
    let shell = match stmt {
        // The tree-walker passes an expression statement on to its
        // expression.
        Stmt::Expr(expr) => {
            return match &**expr {
                Expr::Stmt(..) => None,
                expr => Some(Node::Expr(expr.clone())),
            };
        }
        Stmt::Noop(pos) => Stmt::Noop(*pos),
        Stmt::FnCall(call, pos) => Stmt::FnCall(call.clone(), *pos),
        Stmt::BreakLoop(_, options, pos) => Stmt::BreakLoop(None, *options, *pos),
        Stmt::Return(_, options, pos) => Stmt::Return(None, *options, *pos),
        Stmt::If(_, pos) => Stmt::If(Box::new(flow(*pos)), *pos),
        Stmt::While(_, pos) => Stmt::While(Box::new(flow(*pos)), *pos),
        Stmt::For(x, pos) => Stmt::For(Box::new((x.0.clone(), x.1.clone(), flow(*pos))), *pos),
        Stmt::Switch(_, pos) => Stmt::Switch(
            Box::new((
                Expr::Unit(*pos),
                SwitchCasesCollection {
                    expressions: Default::default(),
                    cases: Default::default(),
                    ranges: Default::default(),
                    enum_cases: Default::default(),
                    def_case: None,
                },
            )),
            *pos,
        ),
        Stmt::Var(x, options, pos) => Stmt::Var(
            Box::new((x.0.clone(), Expr::Unit(*pos), x.2)),
            *options,
            *pos,
        ),
        Stmt::Assignment(x) => {
            let pos = x.0.position();
            let operands = BinaryExpr {
                lhs: Expr::Unit(pos),
                rhs: Expr::Unit(pos),
            };
            Stmt::Assignment(Box::new((x.0.clone(), operands)))
        }
        Stmt::Block(block) => Stmt::Block(Box::new(StmtBlock::empty(block.position()))),
        Stmt::Share(x) => Stmt::Share(x.clone()),
    };
    Some(Node::Stmt(shell))
}
