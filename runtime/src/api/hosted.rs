//! [`Engine`]'s runs of a lowered program's [`AST`] against the native
//! runtime its host bound: a function call, the top level, and a pull from
//! a runtime iterator. Each takes no metadata of the program's, and each
//! runs with an evaluation of its own.

use crate::eval::Caches;
use crate::{host, CallFnOptions, Dynamic, Engine, RawrResult, Scope, Shared, AST};

impl Engine {
    /// Call the script function `name` of `ast` with `arguments`, as
    /// `options` bind its receiver, its host calls reaching `runtime`'s
    /// bindings; with no runtime, each host call reports its missing
    /// binding. A `&mut` parameter the call changes is changed in
    /// `arguments`.
    ///
    /// # Errors
    ///
    /// Returns the error the call stopped at.
    pub fn call_hosted(
        &self,
        options: CallFnOptions,
        ast: &AST,
        name: &str,
        arguments: &mut [Dynamic],
        runtime: Option<Shared<host::runtime::Registry>>,
    ) -> RawrResult {
        let mut global = self.new_global_runtime_state();
        global.host_runtime = runtime;
        self._call_fn(
            options,
            &mut Scope::new(),
            ast,
            name,
            arguments,
            &mut global,
            &mut Caches::new(),
        )
    }

    /// Evaluate `ast`'s top level, its host calls reaching `runtime`'s
    /// bindings, as its functions' calls reach them: a snippet's statements
    /// outside any function call std and the crates through the same
    /// bindings its functions do (#1460).
    ///
    /// # Errors
    ///
    /// Returns the error the evaluation stopped at.
    #[cfg(feature = "rust-import")]
    pub fn eval_hosted(&self, ast: &AST, runtime: Shared<host::runtime::Registry>) -> RawrResult {
        let mut global = self.new_global_runtime_state();
        global.host_runtime = Some(runtime);
        self.eval_ast_with_scope_raw(&mut global, &mut Caches::new(), &mut Scope::new(), ast)
    }

    /// The next item of `value`, a runtime iterator of `ast`'s program
    /// (`std_value::lazy`) native code pulls from: its step runs in `ast`'s
    /// libraries against `runtime`, as the program's own calls do.
    ///
    /// # Errors
    ///
    /// Returns the error the step stopped at.
    #[cfg(feature = "rust-import")]
    pub fn next_hosted(
        &self,
        ast: &AST,
        value: &mut Dynamic,
        runtime: Shared<host::runtime::Registry>,
    ) -> crate::RawrResultOf<Option<Dynamic>> {
        let mut global = self.new_global_runtime_state();
        global.host_runtime = Some(runtime);
        global.source = ast.source_raw().cloned();
        global.lib.push(ast.shared_lib().clone());
        global.lib.push(ast.shared_support().clone());
        let context =
            crate::NativeCallContext::from((self, "next", None, &global, crate::Position::NONE));
        crate::std_value::lazy::next(&context, value)
    }
}
