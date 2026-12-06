//! What a reload's admission of a generation reads of its lowered
//! [`AST`]: the statics it keeps a value of, and its async functions'
//! bodies.

use super::{ASTNode, Expr, AST};
use crate::ImmutableString;
use std::collections::BTreeSet;

impl AST {
    /// The keys of the statics this program keeps a value of, as its reads
    /// name them (#2519): a generation that names a key goes on with the
    /// value an earlier one kept.
    #[must_use]
    pub fn kept_statics(&self) -> BTreeSet<ImmutableString> {
        let mut keys = BTreeSet::new();
        let mut note = |path: &[ASTNode]| {
            if let Some(ASTNode::Expr(Expr::StringConstant(text, _))) = path.last()
                && text.starts_with(crate::place::statics::KEPT)
            {
                keys.insert(text.clone());
            }
            true
        };
        self._walk(&mut note);
        for (.., function) in self.shared_support().iter_script_fn() {
            for statement in function.body.iter() {
                statement.walk(&mut Vec::new(), &mut note);
            }
        }
        keys
    }

    /// The body hash of the script function `name` of `arity` parameters,
    /// lowered into a state machine: `None` for a function that never
    /// awaits, or one this program doesn't have.
    #[must_use]
    pub fn machine_body(&self, name: &str, arity: usize) -> Option<u64> {
        let module: &crate::Module = self.as_ref();
        let function = module.get_script_fn(name, arity)?;
        function.machine.as_ref().map(|machine| machine.body())
    }
}
