//! A script an app loads, and typed handles to its functions (D514).
//!
//! [`Script::load`] and [`Script::new`] compile a script into a
//! [`Script`], which keeps the engine, the compiled program and the typed
//! signature of each of its free functions. [`Script::func`] looks a
//! function up once and checks its signature against the handle's types.
//! [`Script::reload`] rereads the file and swaps every handle to the new
//! program together, or keeps the old one when the new one fails.

use crate::package::{eval, Compiler};
use crate::program::signatures::{self, Signatures, Ty};
use crate::resolve;
use crate::resolve::compile;
use rawr_runtime::ast::ScriptFuncDef;
use rawr_runtime::diagnostic::{self, code, Report};
use rawr_runtime::eval::Caches;
use rawr_runtime::func::{locked_read, locked_write, Locked};
use rawr_runtime::host::export::Value;
use rawr_runtime::{
    host, CallFnOptions, Dynamic, Engine, EvalAltResult, ImmutableString, Position, RawrResult,
    Scope, Shared, AST, ERR,
};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

type Weak<T> = std::sync::Weak<T>;

/// A compiled script, whose functions an app calls through typed handles.
///
/// ```
/// # fn main() -> Result<(), rawr::package::eval::Error> {
/// use rawr::Script;
/// use rawr_runtime::Engine;
///
/// let script = Script::new(Engine::new(), "fn price(subtotal: f64, items: i64) -> f64 {
///     subtotal + 4.99 * items as f64
/// }")?;
/// let price = script.func::<(f64, i64), f64>("price")?;
/// assert_eq!(price.call(100.0, 2)?, 109.98);
/// # Ok(())
/// # }
/// ```
pub struct Script {
    inner: Shared<Inner>,
}

struct Inner {
    engine: Shared<Engine>,
    /// The file [`Script::reload`] rereads, when the script came from one.
    path: Option<PathBuf>,
    /// The generation every handle calls. A reload swaps it whole.
    current: Locked<Shared<Generation>>,
    /// The handles looked up so far, by index. A reload checks the live
    /// ones against the new program. A dropped handle's slot goes to the
    /// next lookup, so the list is as long as the most handles alive at
    /// once.
    wants: Locked<Vec<Weak<Want>>>,
    /// Held through a whole reload, so reloads on two threads read,
    /// compile and publish one after the other. It keeps the last text a
    /// reload refused, so reloading that text again doesn't compile it
    /// again.
    reloading: Mutex<Option<Refused>>,
}

/// A text a reload refused: its compile error, or the program a live
/// handle didn't match.
struct Refused {
    source: diagnostic::Source,
    compiled: Result<Shared<Program>, compile::Error>,
}

/// One compile of the script.
struct Program {
    ast: AST,
    signatures: Signatures,
    source: diagnostic::Source,
}

/// A program and the function each handle calls in it, by handle index.
struct Generation {
    program: Shared<Program>,
    functions: Box<[Option<Shared<ScriptFuncDef>>]>,
}

/// What a handle needs from the script.
struct Want {
    index: usize,
    name: ImmutableString,
    parameters: Box<[Ty]>,
    output: Ty,
}

/// A typed handle to one of a [`Script`]'s functions, which
/// [`Script::func`] returns.
///
/// `A` is a tuple of the parameter types and `R` the return type. The
/// handle was checked against the script's signature when it was looked
/// up, so [`call`](Func::call) takes its arguments as plain Rust values.
pub struct Func<A, R> {
    inner: Shared<Inner>,
    want: Shared<Want>,
    types: PhantomData<fn(A) -> R>,
}

impl<A, R> Clone for Func<A, R> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            want: self.want.clone(),
            types: PhantomData,
        }
    }
}

impl<A, R> std::fmt::Debug for Func<A, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&signatures::function_type(
            &self.want.parameters,
            &self.want.output,
            false,
        ))
    }
}

impl std::fmt::Debug for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Script")
            .field("path", &self.inner.path)
            .finish_non_exhaustive()
    }
}

mod sealed {
    pub trait Sealed {}
}

/// The parameter types of a [`Func`]: a tuple of up to eight
/// [`Value`]s.
pub trait Parameters: sealed::Sealed {
    #[doc(hidden)]
    fn types(registry: &host::Registry) -> Result<Vec<host::type_ref::Type>, host::Error>;
}

macro_rules! arity {
    ($($ty:ident $value:ident),*) => {
        impl<$($ty: Value),*> sealed::Sealed for ($($ty,)*) {}

        impl<$($ty: Value),*> Parameters for ($($ty,)*) {
            // `()` names no types, so it doesn't read the registry.
            #[allow(unused_variables)]
            fn types(registry: &host::Registry) -> Result<Vec<host::type_ref::Type>, host::Error> {
                Ok(vec![$($ty::qualified(registry)?),*])
            }
        }

        impl<$($ty: Value,)* R: Value> Func<($($ty,)*), R> {
            /// Call the script's function. It runs the newest program
            /// [`Script::reload`] published.
            ///
            /// # Errors
            ///
            /// Returns the script's runtime error, such as a panic or a
            /// limit it reached.
            #[allow(clippy::too_many_arguments)]
            pub fn call(&self, $($value: $ty),*) -> Result<R, Box<EvalAltResult>> {
                let arguments: &mut [Dynamic] = &mut [$($value.into_dynamic()),*];
                R::from_dynamic(&self.invoke(arguments)?)
            }
        }
    };
}

arity!();
arity!(A a);
arity!(A a, B b);
arity!(A a, B b, C c);
arity!(A a, B b, C c, D d);
arity!(A a, B b, C c, D d, E e);
arity!(A a, B b, C c, D d, E e, F f);
arity!(A a, B b, C c, D d, E e, F f, G g);
arity!(A a, B b, C c, D d, E e, F f, G g, H h);

impl Program {
    /// Call a function of this program that a handle resolved, on
    /// `engine`, without the program's top-level statements.
    fn call(
        &self,
        engine: &Engine,
        function: &ScriptFuncDef,
        arguments: &mut [Dynamic],
    ) -> RawrResult {
        engine.call_fn_in(
            CallFnOptions::new().eval_ast(false),
            &mut Scope::new(),
            &self.ast,
            &function.name,
            Some(function),
            arguments,
            &mut engine.new_global_runtime_state(),
            &mut Caches::new(),
        )
    }
}

fn read(path: &Path) -> Result<String, eval::Error> {
    std::fs::read_to_string(path).map_err(|error| eval::Error::read(path, error))
}

/// The script's text, named by its path or, without one, `<script>`.
fn source(text: String, path: Option<&Path>) -> Result<diagnostic::Source, eval::Error> {
    let identity = path.map_or_else(|| "<script>".into(), Path::to_string_lossy);
    diagnostic::Source::new(identity.as_ref(), text).map_err(eval::Error::Source)
}

fn compile(
    engine: &Engine,
    source: diagnostic::Source,
    path: Option<&Path>,
) -> Result<Program, compile::Error> {
    let (mut ast, signatures) =
        Compiler::new(engine).compile_script(source.text(), source.identity())?;
    if path.is_some() {
        ast.set_source(source.identity());
    }
    Ok(Program {
        ast,
        signatures,
        source,
    })
}

/// Drop the dead handles at the end of the list.
fn trim(wants: &mut Vec<Weak<Want>>) {
    while wants.last().is_some_and(|want| want.strong_count() == 0) {
        wants.pop();
    }
}

impl Script {
    /// Compile `text` with `engine` into a [`Script`], whose functions the
    /// app calls through typed handles. [`Script::reload`] has no file to
    /// reread for it.
    ///
    /// # Errors
    ///
    /// Returns the script's compile error, printed as rustc prints it.
    pub fn new(engine: Engine, text: impl Into<String>) -> Result<Self, eval::Error> {
        let program = compile(&engine, source(text.into(), None)?, None)?;
        Ok(Self::with_program(engine, None, program))
    }

    /// Compile the script at `path` with `engine` into a [`Script`], whose
    /// functions the app calls through typed handles.
    ///
    /// A path the app names relative to its working directory reads as
    /// rustc names source files in its errors.
    ///
    /// # Errors
    ///
    /// Returns an error when the file can't be read, or the script's
    /// compile error, printed as rustc prints it.
    pub fn load(engine: Engine, path: impl AsRef<Path>) -> Result<Self, eval::Error> {
        let path = path.as_ref();
        let source = source(read(path)?, Some(path))?;
        let program = compile(&engine, source, Some(path))?;
        Ok(Self::with_program(
            engine,
            Some(path.to_path_buf()),
            program,
        ))
    }

    fn with_program(engine: Engine, path: Option<PathBuf>, program: Program) -> Self {
        Self {
            inner: Shared::new(Inner {
                engine: Shared::new(engine),
                path,
                current: Locked::new(Shared::new(Generation {
                    program: Shared::new(program),
                    functions: Box::default(),
                })),
                wants: Locked::new(Vec::new()),
                reloading: Mutex::new(None),
            }),
        }
    }

    /// The engine that compiled this script.
    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.inner.engine
    }

    /// The file this script was loaded from, if any.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// A typed handle to the script's function `name`, which takes the
    /// parameters `A`, a tuple, and returns `R`.
    ///
    /// The handle is checked here, once, against the function's signature
    /// in the script. A parameter the script borrows (`&str`, `&T`,
    /// `&mut T`) takes the handle's owned `String` or `T`.
    ///
    /// # Errors
    ///
    /// Returns rustc's E0425 when the script has no function `name`, and
    /// E0308 when its signature differs from the handle's, both printed as
    /// rustc prints them.
    pub fn func<A: Parameters, R: Value>(&self, name: &str) -> Result<Func<A, R>, eval::Error> {
        let invalid = |error: host::Error| -> Box<EvalAltResult> {
            ERR::ErrorRuntime(error.to_string().into(), Position::NONE).into()
        };
        let registry = self.inner.engine.host_registry();
        let parameters = A::types(registry)
            .map_err(invalid)?
            .iter()
            .map(Ty::from_host)
            .collect();
        let output = Ty::from_host(&R::qualified(registry).map_err(invalid)?);

        let mut wants = locked_write(&self.inner.wants).ok_or_else(busy)?;
        trim(&mut wants);
        // The first dead handle's slot, or a new one.
        let index = wants
            .iter()
            .position(|want| want.strong_count() == 0)
            .unwrap_or(wants.len());
        let want = Shared::new(Want {
            index,
            name: name.into(),
            parameters,
            output,
        });
        let current = self.inner.generation()?;
        let function = check(&self.inner.engine, &current.program, &want)?;

        // The current program, with this handle's function in its slot and
        // none for the dead handles.
        if index == wants.len() {
            wants.push(Shared::downgrade(&want));
        } else {
            wants[index] = Shared::downgrade(&want);
        }
        let functions = wants
            .iter()
            .enumerate()
            .map(|(slot, live)| match slot {
                _ if slot == index => Some(function.clone()),
                _ if live.strong_count() == 0 => None,
                _ => current.functions.get(slot).cloned().flatten(),
            })
            .collect();
        *locked_write(&self.inner.current).ok_or_else(busy)? = Shared::new(Generation {
            program: current.program.clone(),
            functions,
        });

        Ok(Func {
            inner: self.inner.clone(),
            want,
            types: PhantomData,
        })
    }

    /// Reread the script's file. When its text changed, compile it, check
    /// every live handle against it, and publish it, so every handle runs
    /// the new code at its next call. Unchanged text costs nothing, and a
    /// text a reload refused isn't compiled again until the file changes.
    /// Reloads on two threads take turns, so an older text never replaces
    /// a newer one.
    ///
    /// Returns whether a new program was published. A script made by
    /// [`Script::new`] has no file, and reloading it does nothing.
    ///
    /// # Errors
    ///
    /// Returns the new text's compile error, or the E0308 or E0425 of a
    /// handle it no longer satisfies, printed as rustc prints them. The old
    /// program keeps running: a reload publishes all of the new program or
    /// none of it.
    pub fn reload(&self) -> Result<bool, eval::Error> {
        let Some(path) = &self.inner.path else {
            return Ok(false);
        };
        let mut refused = self
            .inner
            .reloading
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let text = read(path)?;
        if self.inner.generation()?.program.source.text() == text {
            *refused = None;
            return Ok(false);
        }
        let (source, compiled) = match refused.take() {
            Some(last) if last.source.text() == text => (last.source, last.compiled),
            _ => {
                let source = source(text, Some(path))?;
                let compiled = compile(&self.inner.engine, source.clone(), Some(path));
                (source, compiled.map(Shared::new))
            }
        };
        let published = match &compiled {
            Ok(program) => self.inner.publish(program.clone()),
            Err(error) => Err(error.clone().into()),
        };
        if published.is_err() {
            *refused = Some(Refused { source, compiled });
        }
        published.map(|()| true)
    }
}

impl Inner {
    /// Check every live handle against `program`, and make it the current
    /// generation when all of them match.
    fn publish(&self, program: Shared<Program>) -> Result<(), eval::Error> {
        let mut wants = locked_write(&self.wants).ok_or_else(busy)?;
        trim(&mut wants);
        let functions = wants
            .iter()
            .map(|want| {
                want.upgrade()
                    .map(|want| check(&self.engine, &program, &want))
                    .transpose()
            })
            .collect::<Result<Box<[_]>, _>>()?;
        *locked_write(&self.current).ok_or_else(busy)? =
            Shared::new(Generation { program, functions });
        Ok(())
    }

    fn generation(&self) -> Result<Shared<Generation>, Box<EvalAltResult>> {
        locked_read(&self.current)
            .map(|current| current.clone())
            .ok_or_else(busy)
    }
}

impl<A, R> Func<A, R> {
    fn invoke(&self, arguments: &mut [Dynamic]) -> RawrResult {
        let generation = self.inner.generation()?;
        let function = generation.functions[self.want.index]
            .as_ref()
            .expect("a live handle has a function in every generation");
        generation
            .program
            .call(&self.inner.engine, function, arguments)
    }
}

fn busy() -> Box<EvalAltResult> {
    ERR::ErrorRuntime(
        "the script is being reloaded on another thread".into(),
        Position::NONE,
    )
    .into()
}

/// The function `want` names in `program`, when its signature takes the
/// handle's types.
fn check(
    engine: &Engine,
    program: &Program,
    want: &Want,
) -> Result<Shared<ScriptFuncDef>, eval::Error> {
    let expected = signatures::function_type(&want.parameters, &want.output, false);
    let Some(signature) = program.signatures.get(&want.name) else {
        let report = Report::error(
            code::SCRIPT_NO_FUNCTION,
            format!("cannot find function `{}` in this script", want.name),
        )
        .source(program.source.clone())
        .help(format!("the app calls `{}` as `{expected}`", want.name))
        .finish();
        return Err(failure(
            report,
            resolve::Error::UnknownFunction {
                name: want.name.clone(),
                imports: Box::default(),
                reference: rawr_runtime::Span::NONE,
            },
            Position::NONE,
        ));
    };
    if !signature.accepts(&want.parameters, &want.output, engine.host_registry()) {
        let (expected, found) = match signature.display(false) {
            // Two exports of one name: name each by its root, as rustc does.
            found if found == expected => (
                signatures::function_type(&want.parameters, &want.output, true),
                signature.display(true),
            ),
            found => (expected, found),
        };
        let label = format!("expected `{expected}`, found `{found}`");
        let report = Report::error(code::SCRIPT_SIGNATURE, "mismatched types").primary(
            program.source.clone(),
            signature.span(),
            Some(label.into()),
        );
        let report = match report {
            Ok(report) => report,
            // No span to point at: name the file.
            Err(_) => Report::error(
                code::SCRIPT_SIGNATURE,
                format!("mismatched types: expected `{expected}`, found `{found}`"),
            )
            .source(program.source.clone()),
        };
        return Err(failure(
            report.finish(),
            resolve::Error::TypeMismatch {
                expected: expected.into(),
                actual: found.into(),
                expression: signature.span(),
            },
            signature.span().start(),
        ));
    }
    program
        .ast
        .shared_lib()
        .get_written_script_fn(signature.name(), signature.arity())
        .cloned()
        .ok_or_else(|| {
            let error: Box<EvalAltResult> =
                ERR::ErrorFunctionNotFound(want.name.to_string(), Position::NONE).into();
            error.into()
        })
}

/// A handle's E0425 or E0308, `error` at `position`, printed as `report`.
fn failure(report: Report, error: resolve::Error, position: Position) -> eval::Error {
    compile::Error::from(error)
        .at(position)
        .with_report(report)
        .into()
}

#[cfg(test)]
mod tests {
    use crate::Script;
    use rawr_runtime::Engine;

    fn script(text: &str) -> Script {
        Script::new(Engine::new(), text).unwrap_or_else(|error| panic!("{error}"))
    }

    fn error<T>(result: Result<T, crate::package::eval::Error>) -> String {
        match result {
            Ok(_) => panic!("the lookup succeeded"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn the_table_keeps_each_free_function_s_signature() {
        let script = script(
            "struct Point { x: i64 }
             impl Point { fn get(&self) -> i64 { self.x } }
             fn price(subtotal: f64, items: i64) -> f64 { subtotal * items as f64 }
             fn greet(name: &str) {}
             fn label(note: Option<String>) -> Option<String> { note }",
        );
        let current = script.inner.generation().unwrap();
        let table = &current.program.signatures;
        let shown = |name: &str| table.get(name).map(|signature| signature.display(false));
        assert_eq!(shown("price").as_deref(), Some("fn(f64, i64) -> f64"));
        assert_eq!(shown("greet").as_deref(), Some("fn(&str)"));
        assert_eq!(
            shown("label").as_deref(),
            Some("fn(Option<String>) -> Option<String>")
        );
        // A method isn't a free function.
        assert_eq!(shown("get"), None);
        let span = table.get("price").unwrap().span();
        assert_eq!(
            (span.start().line(), span.start().position()),
            (Some(3), Some(14))
        );
        assert_eq!(span.end().position(), Some(56));
    }

    #[test]
    fn a_missing_function_is_e0425() {
        let script = script("fn price(subtotal: f64) -> f64 { subtotal }");
        assert_eq!(
            error(script.func::<(f64,), f64>("cost")),
            "error[E0425]: cannot find function `cost` in this script\n \
             --> <script>\n  \
             = help: the app calls `cost` as `fn(f64) -> f64`"
        );
    }

    #[test]
    fn a_mismatched_signature_is_e0308_at_the_script_s_signature() {
        let script = script("fn price(subtotal: f64, items: i64) -> f64 {\n    subtotal\n}");
        assert_eq!(
            error(script.func::<(f64, f64), f64>("price")),
            "error[E0308]: mismatched types\n \
             --> <script>:1:1\n  \
             |\n\
             1 | fn price(subtotal: f64, items: i64) -> f64 {\n  \
             | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ \
             expected `fn(f64, f64) -> f64`, found `fn(f64, i64) -> f64`"
        );
        assert!(error(script.func::<(f64, i64), i64>("price"))
            .contains("expected `fn(f64, i64) -> i64`, found `fn(f64, i64) -> f64`"));
        assert!(error(script.func::<(f64,), f64>("price"))
            .contains("expected `fn(f64) -> f64`, found `fn(f64, i64) -> f64`"));
        // Not a type rustc would accept for a function: `-> ()`.
        assert!(error(script.func::<(f64, i64), ()>("price"))
            .contains("expected `fn(f64, i64)`, found `fn(f64, i64) -> f64`"));
    }

    #[test]
    fn a_generic_function_takes_no_handle() {
        let script = script("fn same<T>(x: T) -> T { x }");
        assert!(error(script.func::<(i64,), i64>("same")).contains("found `fn(T) -> T (generic)`"));
    }

    #[test]
    fn handles_call_functions_of_each_arity_with_plain_literals() {
        let script = script(
            "fn zero() -> i64 { 0 }
             fn one(a: i64) -> i64 { a }
             fn two(a: i64, b: f64) -> f64 { a as f64 + b }
             fn three(a: i64, b: i64, c: i64) -> i64 { a + b + c }
             fn four(a: i64, b: i64, c: i64, d: i64) -> i64 { a + b + c + d }
             fn five(a: i64, b: i64, c: i64, d: i64, e: i64) -> i64 { a + b + c + d + e }
             fn six(a: i64, b: i64, c: i64, d: i64, e: i64, f: i64) -> i64 { a + b + c + d + e + f }
             fn seven(a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64) -> i64 {
                 a + b + c + d + e + f + g
             }
             fn eight(a: String, b: &str, c: bool, d: char, e: Option<i64>, f: f64, g: i64, h: i64) -> String {
                 format!(\"{a}{b}{c}{d}{}{f}{}\", e.unwrap_or(0), g + h)
             }
             fn nothing(a: i64) {}",
        );
        assert_eq!(script.func::<(), i64>("zero").unwrap().call().unwrap(), 0);
        assert_eq!(
            script.func::<(i64,), i64>("one").unwrap().call(1).unwrap(),
            1
        );
        assert_eq!(
            script
                .func::<(i64, f64), f64>("two")
                .unwrap()
                .call(1, 0.5)
                .unwrap(),
            1.5
        );
        let three = script.func::<(i64, i64, i64), i64>("three").unwrap();
        assert_eq!(three.call(1, 2, 3).unwrap(), 6);
        let four = script.func::<(i64, i64, i64, i64), i64>("four").unwrap();
        assert_eq!(four.call(1, 2, 3, 4).unwrap(), 10);
        let five = script
            .func::<(i64, i64, i64, i64, i64), i64>("five")
            .unwrap();
        assert_eq!(five.call(1, 2, 3, 4, 5).unwrap(), 15);
        let six = script
            .func::<(i64, i64, i64, i64, i64, i64), i64>("six")
            .unwrap();
        assert_eq!(six.call(1, 2, 3, 4, 5, 6).unwrap(), 21);
        let seven = script
            .func::<(i64, i64, i64, i64, i64, i64, i64), i64>("seven")
            .unwrap();
        assert_eq!(seven.call(1, 2, 3, 4, 5, 6, 7).unwrap(), 28);
        let eight = script
            .func::<(String, String, bool, char, Option<i64>, f64, i64, i64), String>("eight")
            .unwrap();
        assert_eq!(
            eight
                .call("a".into(), "b".into(), true, 'c', Some(4), 0.5, 6, 7)
                .unwrap(),
            "abtruec40.513"
        );
        script
            .func::<(i64,), ()>("nothing")
            .unwrap()
            .call(1)
            .unwrap();
        // The first handle still calls its own function.
        assert_eq!(three.call(4, 5, 6).unwrap(), 15);
    }

    #[test]
    fn a_handle_skips_the_script_s_top_level_statements() {
        let script = script(
            "fn double(x: i64) -> i64 { x * 2 }
             panic!(\"top level\");",
        );
        let double = script.func::<(i64,), i64>("double").unwrap();
        assert_eq!(double.call(21).unwrap(), 42);
    }

    /// A file of its own for a test, removed when the test ends.
    struct File(std::path::PathBuf);

    impl File {
        fn new(name: &str, text: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rawr-script-{name}-{}.rs", std::process::id()));
            std::fs::write(&path, text).unwrap();
            Self(path)
        }

        fn write(&self, text: &str) {
            std::fs::write(&self.0, text).unwrap();
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn dropped_handles_give_their_slots_to_new_lookups() {
        let file = File::new("slots", "fn double(x: i64) -> i64 { x * 2 }");
        let script = Script::load(Engine::new(), &file.0).unwrap();
        let kept = script.func::<(i64,), i64>("double").unwrap();
        for _ in 0..1000 {
            let double = script.func::<(i64,), i64>("double").unwrap();
            assert_eq!(double.call(2).unwrap(), 4);
        }
        let lengths = |script: &Script| {
            (
                super::locked_read(&script.inner.wants).unwrap().len(),
                script.inner.generation().unwrap().functions.len(),
            )
        };
        assert_eq!(lengths(&script), (2, 2));

        // A reload drops the dead handles at the end of the list.
        file.write("fn double(x: i64) -> i64 { x + x }");
        assert!(script.reload().unwrap());
        assert_eq!(lengths(&script), (1, 1));
        assert_eq!(kept.call(3).unwrap(), 6);
    }

    #[test]
    fn an_edit_to_a_macro_reexpands_its_uses_at_the_reload() {
        let program = |body: &str| {
            format!("macro_rules! scale {{ ($x:expr) => {{ $x {body} }}; }}\nfn scaled(x: i64) -> i64 {{ scale!(x + 1) }}")
        };
        let file = File::new("macro", &program("* 2"));
        let script = Script::load(Engine::new(), &file.0).unwrap();
        let scaled = script.func::<(i64,), i64>("scaled").unwrap();
        assert_eq!(scaled.call(3).unwrap(), 8);

        file.write(&program("* 10"));
        assert!(script.reload().unwrap());
        assert_eq!(scaled.call(3).unwrap(), 40);
    }

    #[test]
    fn reloading_a_refused_text_again_does_not_compile_it_again() {
        let file = File::new("refused", "fn double(x: i64) -> i64 { x * 2 }");
        let script = Script::load(Engine::new(), &file.0).unwrap();
        let double = script.func::<(i64,), i64>("double").unwrap();
        let refused = |script: &Script| {
            let refused = script.inner.reloading.lock().unwrap();
            refused.as_ref().map(|refused| refused.source.clone())
        };

        file.write("fn double(x: i64) -> i64 { x * }");
        let first = error(script.reload());
        let source = refused(&script).unwrap();
        assert_eq!(error(script.reload()), first);
        // The same text, not a second read and compile of it.
        let again = refused(&script).unwrap();
        assert!(std::ptr::eq(again.text(), source.text()));

        // A program a live handle didn't match is kept too, and published
        // once the handle is dropped.
        file.write("fn double(x: f64) -> f64 { x * 2.0 }");
        let mismatch = error(script.reload());
        assert!(mismatch.contains("found `fn(f64) -> f64`"), "{mismatch}");
        let source = refused(&script).unwrap();
        assert_eq!(error(script.reload()), mismatch);
        assert!(std::ptr::eq(
            refused(&script).unwrap().text(),
            source.text()
        ));
        drop(double);
        assert!(script.reload().unwrap());
        assert!(refused(&script).is_none());
        let double = script.func::<(f64,), f64>("double").unwrap();
        assert_eq!(double.call(1.5).unwrap(), 3.0);
    }

    #[test]
    fn a_reload_reads_the_file_only_once_it_holds_the_reload_lock() {
        let file = File::new("threads", "fn version() -> i64 { 1 }");
        let script = std::sync::Arc::new(Script::load(Engine::new(), &file.0).unwrap());
        let version = script.func::<(), i64>("version").unwrap();

        let held = script.inner.reloading.lock().unwrap();
        file.write("fn version() -> i64 { 2 }");
        let other = {
            let script = script.clone();
            std::thread::spawn(move || script.reload().map_err(|error| error.to_string()))
        };
        // The other thread's reload waits for the lock before it reads, so
        // it reads this newer text, never the one written before it began.
        file.write("fn version() -> i64 { 3 }");
        drop(held);
        assert_eq!(other.join().unwrap(), Ok(true));
        assert_eq!(version.call().unwrap(), 3);
        assert!(!script.reload().unwrap());
    }
}
