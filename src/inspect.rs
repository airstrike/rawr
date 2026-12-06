//! Reading a running program's values (D557, #488). A tool connects to a
//! socket the program serves and asks for the bindings in scope where the
//! program is, or for one binding by name, optionally in one file. The
//! program answers at its next step in its own code, where the debugger
//! callback runs: each value as Rust's `{:?}` prints it, through the
//! program's own `Debug` impls and derives and a crate type's `Debug`.
//!
//! The protocol is one JSON line each way:
//! - the request: `{"name": "count", "file": "/abs/src/main.rs", "frame": 1}`,
//!   each field optional. `frame` picks a call: 0
//!   (the default) for the function the program is in, 1 for its caller,
//!   and on (#511); `name` and `file` apply to that call;
//! - the answer: `{"reached": true, "frame": .., "file": .., "line": ..,
//!   "function": .., "bindings": [{"name": .., "value": ..} or {"name": ..,
//!   "error": ..}], "unread": .., "frames": [{"function": .., "file": ..,
//!   "line": ..}]}`, the frames innermost first, a caller's line the line
//!   of its call, and `unread` why the frame's bindings can't be read, or
//!   null (#575); or
//!   `{"reached": false, "paused": .., "depth": ..}` when the program is
//!   paused where the request doesn't match. A request waits for its step
//!   as long as that takes; the tool closing the socket gives it up.
//!   With `"children": true`, each value also lists its parts, as its
//!   `{:?}` text writes them (see [`parts`]); so does an `eval` answer.
//!
//! A `&mut` parameter or `self`, which the compiled function holds as its
//! receiver, reads under the name the program gave it (#534). A caller's
//! bindings are read where its call keeps them, while it runs: the
//! debugger's call stack records where, and only while a debugger is
//! registered (D675.5).
//!
//! Nothing runs while no request waits: the engine checks one flag at each
//! step.
//!
//! A program can serve the socket before any engine of its has a debugger:
//! the first request that reads or controls it then asks the program to
//! register one ([`Inspector::register_on_request`]), and waits until an
//! engine attached to the inspector runs (#2266).
//!
//! The same socket sets breakpoints and resumes a paused program (#489),
//! with an `op`:
//! - `{"op": "break", "file": .., "line": ..}` or `{"op": "break",
//!   "function": "tick"}`: `{"set": .., "lines": [{"file": .., "line": ..}],
//!   "compiled": .., "paused": {"file": .., "line": .., "function": ..,
//!   "reason": ..} or null, "revision": .., "breakpoints": [..]}`, the
//!   pause the program is in if any, or `{"error": ..}`;
//! - `{"op": "clear"}`, with `file`, `line` or `function` to take fewer:
//!   `{"cleared": n, "left": [..], "paused": .., "revision": ..}`, `left`
//!   the breakpoints there are now;
//! - `{"op": "step", "kind": "over" | "into" | "out"}` on a paused program,
//!   answered where the step pauses: `{"paused": ..}`, or `{"paused": null,
//!   "native": true}` once it went on into the native code that called the
//!   program, its pause told as an event at the next statement the program
//!   runs; `{"op": "continue"}`,
//!   answered once it runs on: `{"paused": null}`. A continue while a step
//!   or a pause is under way ends it: the program runs on, and the step
//!   waiting for its pause is answered `{"paused": null}`. Either is
//!   `{"error": "not paused"}` on a program that is neither paused nor
//!   stepping.
//! - `{"op": "pause"}` on a running program: answered at once, `{"paused":
//!   null}`, and it pauses at the next statement it runs, with the reason
//!   `pause`; on a paused one, `{"paused": ..}` where it is.
//! - `{"op": "release"}` on a program held at its start ([`HOLD`]): it
//!   runs on from its first statement, which pauses there if a breakpoint
//!   is on it now. Answered at once, `{"released": true}`, or `{"released":
//!   false}` when nothing held it.
//!
//! It also sends the program's window input (#989), with `{"op": "input",
//! "action": ..}`: a pointer move, a click, a drag, a scroll, a key press or
//! typed text, answered once the window drew it; `{"error": "paused",
//! "paused": ..}` while it is paused, with `"taken": true` when the input
//! made it pause.
//!
//! It captures the program's window too (#1989), with `{"op":
//! "screenshot", "title": .., "file": .., "region": .., "scale": ..}`: the
//! window draws a frame through its own renderer, cut to `region` and
//! resampled to `scale` (see [`framing`]), written as a PNG to `file` (see
//! [`screenshot`]); `{"error": "paused", ..}` while it is paused.
//!
//! And it reads the program's menu bar, or chooses one of rawr's own
//! items in it, with `{"op": "menu"}` (#1990, see [`menu`]).
//!
//! A paused program evaluates Rust where it is paused, with `{"op":
//! "eval", "code": .., "frame": ..}`: `{"value": ..}` or `{"error": ..}`
//! (#490, see [`evaluate`]); `{"error": "not paused"}` on a program that
//! isn't. `frame` picks the call it runs in, as a read's does (#2309).
//!
//! A paused program reads the expression under a hover without running
//! the program's code, with `{"op": "hover", ..}` (see [`hover`]).
//!
//! A request asked while the program is paused belongs to that pause. A
//! resume that ends the pause before the pause answered it answers it at
//! once, with `"resumed": true`: an eval as `{"error": .., "resumed":
//! true, "paused": null, "pauses": n}` and a read as `{"reached": false,
//! "resumed": true, "paused": null, "pauses": n}`, `n` the pause it was
//! asked in. It never runs at a later pause.
//!
//! Each pause is counted. A pause that an answer names, `{"file", "line",
//! "function", "reason", "pauses"}`, carries its count, so a shell orders
//! an answer against the events it heard (D1097.4).
//!
//! A pause and its end are also told as `paused` (with the file, line,
//! function, reason and count) and `resumed` (with the count of the pause
//! it ended) events where [`EVENTS`] says, so every shell attached to the
//! run hears them (#535): the run's session
//! socket, which first hears where this socket is (`serve`) and holds that
//! while the connection stays open, or a file, a line each.
//!
//! The breakpoints live in [`BREAKPOINTS`] beside the socket, as
//! `{"revision": n, "breakpoints": [{"id", "file", "line", "text"} or
//! {"id", "function"}]}`, so a program started again there has them. A
//! breakpoint's `id` is the revision that set it, and it keeps it while a
//! compile moves its line, so a shell tells a moved one from a new one.
//! Each change
//! to them, a set, a clear that took one or a compile that moved one,
//! writes that file and tells it as a `breakpoints` event with the same
//! fields (#2278). The revision counts the changes, across restarts, so a
//! shell orders what it heard against the answers it got.
//!
//! A request waits for its answer without looking at a clock: the tool
//! closing its connection wakes the wait, and so does a pause, for a
//! request the program's event loop answers.
//!
//! A host with no socket, as a browser page, makes an inspector with
//! [`Inspector::hosted`] and hands it each request with [`Inspector::ask`],
//! which never waits: the answer goes to a callback when the program gives
//! it. Its pause waits through the host, which suspends the program's
//! stack until the next request, and its breakpoints read their lines from
//! the files the program compiled from (see [`host`], D1057.2).
//!
//! A pause holds the thread that runs the program's code inside the
//! debugger callback. Native code that called into the program, such as a
//! window's event loop, waits in that call until the program goes on. A
//! step pauses at the next statement the program wrote. It can't stop in
//! a crate's native code, so a step out of a function that native code
//! called pauses at the next statement the program runs, in any call into
//! it, and the step's tool hears it went on before that pause comes.
#![cfg(feature = "debugging")]

// What it compiles code with is shared between threads.
mod evaluate;
mod framing;
mod host;
mod hover;
mod input;
mod interrupt;
pub mod menu;
mod parts;
mod screenshot;
mod stops;

use std::cell::Cell;
use std::collections::HashSet;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};

use serde_json::{json, Value};

use host::{Files, Reply, Waits};
use interrupt::Interrupt;
use rawr_runtime::debugger::{BreakPositions, DebuggerCommand, DebuggerEvent, Unreadable};
use rawr_runtime::eval::debugger::UNDEBUGGABLE;
use rawr_runtime::types::dynamic::Union;
use rawr_runtime::{Dynamic, Engine, EvalAltResult, EvalContext, Position};

/// The variable naming where the program says it paused and went on: the
/// run's session socket, or a file it appends one JSON object per line
/// to. The process that runs the program has it, a runner or the
/// program's own.
pub const EVENTS: &str = "RAWR_MCP_DEBUG_EVENTS";

/// Set in the environment of a program whose shell sets its breakpoints
/// before it runs (#2274): the program waits at the first statement it
/// wrote until a `release` request, which the shell sends once they are
/// in. Breakpoints are set meanwhile; a read waits for the release.
pub const HOLD: &str = "RAWR_DEBUG_HOLD";

/// The file beside the inspector's socket that keeps its breakpoints.
pub const BREAKPOINTS: &str = "breakpoints.json";

pub use evaluate::Program;
pub use host::Host;

/// One binding as a tool reads it: its name and its `Debug` text, or why it
/// has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// The binding's name.
    pub name: String,
    /// Its value as `{:?}` prints it, or Rust's reason it can't.
    pub value: Result<String, String>,
}

/// Whether an answer splits each value into its parts, for a tool that
/// shows values as trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Text,
    Parts,
}

impl Shape {
    fn of(request: &Value) -> Self {
        if request.get("children").and_then(Value::as_bool) == Some(true) {
            Self::Parts
        } else {
            Self::Text
        }
    }

    /// `answer` with `children` beside its `value`, when this shape asks
    /// for parts and the value has them.
    fn add(self, mut answer: Value) -> Value {
        if self == Self::Parts
            && let Some(children) = answer["value"].as_str().and_then(parts::of)
        {
            answer["children"] = Value::from(children);
        }
        answer
    }
}

impl Binding {
    fn to_json(&self, shape: Shape) -> Value {
        match &self.value {
            Ok(text) => shape.add(json!({ "name": self.name, "value": text })),
            Err(reason) => json!({ "name": self.name, "error": reason }),
        }
    }
}

/// Whether a scope entry is one the program wrote, not one the compiler
/// added.
fn is_written(name: &str) -> bool {
    !name.is_empty() && !name.starts_with("__rawr") && !name.contains('\0') && !name.contains('$')
}

/// The program's own function calls where `context` is: their indices in
/// the debugger's call stack, the innermost first. A crate's native calls
/// between them are left out, and so are the functions the compiler wrote
/// around the program's, as a value's drop glue.
fn script_frames(context: &EvalContext) -> Vec<usize> {
    let stack = context.global_runtime_state().debugger().call_stack();
    (0..stack.len())
        .rev()
        .filter(|&index| {
            stack[index].bindings.is_some() && !stack[index].fn_name.starts_with("__rawr")
        })
        .collect()
}

/// How many frames the program has where `context` is: its function calls,
/// or one for code outside any function.
fn depth_of(context: &EvalContext) -> usize {
    script_frames(context).len().max(1)
}

/// One binding of a frame: its name, and its value or why it can't be read
/// there.
type Entry<'c> = (&'c str, Result<&'c Dynamic, String>);

/// The scope frame `frame` keeps its bindings in, where the innermost
/// frame's is `base`, and where its own entries end in it. `None` when it
/// can't be reached there. A caller's is the pointer its call was lent
/// (`Lent`), so a reader takes a shared reference through it and code
/// evaluated in the frame a unique one, each only inside one step's
/// callback.
fn scope_of(
    base: NonNull<rawr_runtime::Scope<'static>>,
    stack: &[rawr_runtime::debugger::CallStackFrame],
    frames: &[usize],
    frame: usize,
) -> Option<(NonNull<rawr_runtime::Scope<'static>>, usize)> {
    if frame == 0 {
        return Some((base, usize::MAX));
    }
    let index = *frames.get(frame)?;
    let call = stack.get(index + 1)?;
    match call.caller.as_ref()?.scope() {
        Some(scope) => Some((scope, usize::MAX)),
        // The call extended this frame's scope: it is the next frame in,
        // whose entries start where this frame's end.
        None if frames.get(frame - 1) == Some(&(index + 1)) => {
            let end = call.bindings.as_ref()?.start();
            scope_of(base, stack, frames, frame - 1).map(|(scope, _)| (scope, end))
        }
        None => None,
    }
}

/// The entries of frame `frame` where `context` is (0 is the function the
/// program is in, 1 its caller, and on), the newest first: its scope's
/// entries, then its receiver under the name the program gave it (#534).
/// A caller's bindings are read where the call it made was lent them
/// (#540); one that call holds by reference reads as borrowed, as Rust
/// would have it. `Err` says why a caller's bindings can't be read: the
/// call it made lent nothing (#575). `None` when the program isn't that
/// deep.
fn entries<'c>(context: &'c EvalContext, frame: usize) -> Option<Result<Vec<Entry<'c>>, String>> {
    let frames = script_frames(context);
    let stack = context.global_runtime_state().debugger().call_stack();
    let own = |index: usize| stack.get(*frames.get(index)?)?.bindings.as_ref();
    let mut found: Vec<Entry<'c>> = Vec::new();
    if frame == 0 {
        // A step inside an expression that reaches into a local or the
        // receiver, as `o.v[0]` or `self.items[0] += 1` does, isn't lent
        // the frame's scope or its receiver (#541): the chain holds them,
        // and shows them where its start found them (#2256, #2257).
        let chained = context.global_runtime_state().debugger().chained();
        let (scope, this) = match chained {
            Some(rawr_runtime::eval::Chained::Scope { scope, .. }) => {
                // SAFETY: the scope the chain the frame at the top of the
                // call stack runs searched, read inside this step's
                // callback, before the chain writes (`Chained`).
                (
                    unsafe { scope.cast::<rawr_runtime::Scope<'c>>().as_ref() },
                    None,
                )
            }
            Some(rawr_runtime::eval::Chained::This { this, .. }) => {
                // SAFETY: as for the scope, the chain's root receiver.
                (context.scope(), Some(unsafe { this.as_ref() }))
            }
            None => (context.scope(), None),
        };
        found.extend(
            scope
                .iter_rev_inner()
                .map(|(name, _, value)| (name.as_str(), Ok(value))),
        );
        if let Some(name) = own(0).and_then(|bindings| bindings.this_name()) {
            found.push((
                name.as_str(),
                context.this_ptr().or(this).ok_or_else(|| {
                    format!("`{name}` is borrowed by the expression being evaluated")
                }),
            ));
        }
        return Some(Ok(found));
    }
    let bindings = own(frame)?;
    let index = frames[frame];
    let call = stack.get(index + 1)?;
    let callee = rawr_runtime::naming::function_display_name(&call.fn_name);
    let base = NonNull::from(context.scope()).cast::<rawr_runtime::Scope<'static>>();
    let (Some(lent), Some((scope, end))) =
        (call.caller.as_ref(), scope_of(base, stack, &frames, frame))
    else {
        return Some(Err(format!(
            "its bindings can't be read while it calls `{callee}`: rawr doesn't keep them for \
             this call"
        )));
    };
    // SAFETY: the scope is the innermost frame's own, or a caller's whose
    // call is on the call stack, so it runs on this thread below the step
    // `context` is at. That caller lent it after its last use of its scope
    // before the call, and uses it again only when the call returns
    // (`Lent`), so no live `&mut` aliases it. The reference ends with
    // `context`'s borrow, inside this step's callback.
    let scope: &'c rawr_runtime::Scope<'c> = unsafe { scope.cast().as_ref() };
    let borrowed = |name: &str| format!("`{name}` is borrowed by the call to `{callee}`");
    let places: Vec<(&'c str, *const Dynamic)> = scope
        .places()
        .enumerate()
        .filter(|(index, _)| (bindings.start()..end).contains(index))
        .map(|(_, (name, place))| (name.as_str(), place))
        .collect();
    let held = match lent.held() {
        Some(rawr_runtime::eval::Held::Local(place)) => Some(place),
        _ => None,
    };
    // A place inside one of the frame's values, or inside its receiver:
    // which one isn't known, so the whole frame reads as borrowed.
    let all_held = held.is_some_and(|held| places.iter().all(|&(_, place)| place != held));
    for &(name, place) in places.iter().rev() {
        if all_held || held == Some(place) {
            found.push((name, Err(borrowed(name))));
        } else {
            // SAFETY: as for the scope in `scope_of`; the one place the
            // call holds by reference is not read.
            found.push((name, Ok(unsafe { &*place })));
        }
    }
    if let Some(name) = bindings.this_name().as_ref() {
        if all_held || lent.held() == Some(rawr_runtime::eval::Held::This) {
            found.push((name.as_str(), Err(borrowed(name))));
        } else if let Some(this) = lent.this() {
            // SAFETY: as for the scope in `scope_of`.
            found.push((name.as_str(), Ok(unsafe { this.as_ref() })));
        } else {
            found.push((
                name.as_str(),
                Err(format!(
                    "`{name}` can't be read while `{callee}` runs: rawr doesn't keep it for this \
                     call"
                )),
            ));
        }
    }
    Some(Ok(found))
}

/// The bindings of frame `frame` where `context` is, the last of each name,
/// in the order they were made; or one binding, `name`. Each prints by the
/// type `function`, the frame's by the name the program runs it under,
/// declares it with (#512), the frame at `line` of its file when that is
/// known (0 when not). `Err` says why the frame's bindings can't be read.
/// `None` when the program isn't that deep.
fn read(
    context: &mut EvalContext,
    function: Option<&rawr_runtime::ImmutableString>,
    frame: usize,
    line: usize,
    name: Option<&str>,
) -> Option<Result<Vec<Binding>, String>> {
    let mut seen = HashSet::new();
    let entries = match entries(context, frame)? {
        Ok(entries) => entries,
        Err(why) => return Some(Err(why)),
    };
    let mut found: Vec<(String, Result<Dynamic, String>)> = entries
        .into_iter()
        .filter(|(entry, _)| {
            name.map_or_else(|| is_written(entry), |name| *entry == name)
                && seen.insert(entry.to_string())
        })
        .map(|(entry, value)| (entry.to_owned(), value.map(Dynamic::flatten_clone)))
        .collect();
    found.reverse();
    Some(Ok(found
        .into_iter()
        .map(|(name, value)| Binding {
            value: value.and_then(|value| {
                let declared = function.map(|function| Declared {
                    function,
                    name: &name,
                    line,
                });
                binding_text(context, &value, declared)
            }),
            name,
        })
        .collect()))
}

/// The bindings in scope where `context` is, the last of each name, in the
/// order they were made.
pub fn bindings(context: &mut EvalContext) -> Vec<Binding> {
    let function = frame_symbol(context, 0);
    read(context, function.as_ref(), 0, 0, None)
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// The binding `name` in scope where `context` is.
pub fn binding(context: &mut EvalContext, name: &str) -> Option<Binding> {
    let function = frame_symbol(context, 0);
    read(context, function.as_ref(), 0, 0, Some(name))?
        .ok()?
        .pop()
}

/// The name frame `frame`'s function runs under where `context` is, when
/// its call is on the debugger's call stack.
fn frame_symbol(context: &EvalContext, frame: usize) -> Option<rawr_runtime::ImmutableString> {
    let index = *script_frames(context).get(frame)?;
    let stack = context.global_runtime_state().debugger().call_stack();
    Some(stack[index].fn_name.clone())
}

/// Where a binding is declared, for its type: its function's name as the
/// program runs it, its own name, and the line the function is at (0 when
/// not known).
struct Declared<'a> {
    function: &'a rawr_runtime::ImmutableString,
    name: &'a str,
    line: usize,
}

/// `value`, a binding's, as the program's `{:?}` prints it: by the type
/// `declared` gives it when that type prints otherwise than the value
/// alone (#512).
fn binding_text(
    context: &mut EvalContext,
    value: &Dynamic,
    declared: Option<Declared<'_>>,
) -> Result<String, String> {
    if undebuggable(value).is_none()
        && let Some(declared) = declared
    {
        let mut arguments = [
            value.clone(),
            Dynamic::from(declared.function.clone()),
            Dynamic::from(rawr_runtime::ImmutableString::from(declared.name)),
            Dynamic::from(rawr_runtime::INT::try_from(declared.line).unwrap_or_default()),
        ];
        let mut arguments: Vec<&mut Dynamic> = arguments.iter_mut().collect();
        if let Ok(text) =
            context.call_fn_raw(rawr_lower::DEBUG_DECLARED, false, false, &mut arguments)
            && let Ok(text) = text.into_immutable_string()
        {
            return Ok(text.to_string());
        }
    }
    debug_text(context, value)
}

/// Whether `name` is in scope in frame `frame` where `context` is.
fn in_scope(context: &EvalContext, frame: usize, name: &str) -> bool {
    entries(context, frame).is_some_and(|entries| {
        entries.is_ok_and(|entries| entries.iter().any(|(entry, _)| *entry == name))
    })
}

/// The function the program is in where `context` is, as Rust names it.
#[must_use]
pub fn function(context: &EvalContext) -> Option<String> {
    frame_function(context, 0)
}

/// The function of frame `frame` where `context` is, as Rust names it.
fn frame_function(context: &EvalContext, frame: usize) -> Option<String> {
    let index = *script_frames(context).get(frame)?;
    let call = &context.global_runtime_state().debugger().call_stack()[index];
    Some(rawr_runtime::naming::function_display_name(&call.fn_name).to_owned())
}

/// Where frame `frame` is when `context` is at `position`: there for the
/// innermost, and for a caller, where it made the call the next frame up
/// came from.
fn frame_position(context: &EvalContext, frame: usize, position: Position) -> Option<Position> {
    if frame == 0 {
        return Some(position);
    }
    let index = *script_frames(context).get(frame)?;
    let stack = context.global_runtime_state().debugger().call_stack();
    Some(stack.get(index + 1)?.pos)
}

/// `value` as the program's `{:?}` prints it: a hand-written `Debug` impl
/// first, then a derive or a builtin's. A crate type without `Debug` gives
/// Rust's reason instead.
pub fn debug_text(context: &mut EvalContext, value: &Dynamic) -> Result<String, String> {
    if let Some(unreadable) = undebuggable(value) {
        return Err(reason(unreadable));
    }
    let mut receiver = value.clone();
    let mut formatter = Dynamic::from(rawr_runtime::ImmutableString::from(""));
    let dispatched = context.call_fn_raw(
        rawr_lower::DEBUG_DISPATCHER,
        true,
        true,
        &mut [&mut receiver, &mut formatter],
    );
    let text = match dispatched {
        Err(error) if matches!(*error, EvalAltResult::ErrorFunctionNotFound(..)) => {
            let mut receiver = value.clone();
            context.call_fn_raw(rawr_lower::DEBUG_GENERIC, true, false, &mut [&mut receiver])
        }
        other => other,
    };
    match text {
        Ok(text) => Ok(text
            .into_immutable_string()
            .map_or_else(|other| other.to_string(), |text| text.to_string())),
        // The program's formatter failed: the value's own text.
        Err(_) => Ok(format!("{value:?}")),
    }
}

/// Why the first value inside `value` that has no `Debug` text has none: a
/// crate value whose type doesn't implement `Debug`, or one the host can't
/// reach here.
fn undebuggable(value: &Dynamic) -> Option<Unreadable> {
    match &value.union() {
        Union::Array(items, ..) => items.iter().find_map(undebuggable),
        Union::Map(map, ..) => map.values().find_map(undebuggable),
        Union::Struct(value, ..) => value.fields().iter().find_map(undebuggable),
        Union::Enum(value, ..) => value.payload().iter().find_map(undebuggable),
        Union::Shared(..) => undebuggable(&value.flatten_clone()),
        Union::Variant(variant, ..) => {
            if let Some(option) = rawr_runtime::option::read(value) {
                return option.as_ref().and_then(undebuggable);
            }
            if let Some(result) = rawr_runtime::result::read(value) {
                return match &result {
                    Ok(inner) | Err(inner) => undebuggable(inner),
                };
            }
            if let Some(reverse) = value.read_lock::<std::cmp::Reverse<Dynamic>>() {
                return undebuggable(&reverse.0);
            }
            if rawr_runtime::place::get(value).is_some() {
                return None;
            }
            // A crate value that borrows lives in its scope's region, or is
            // lent for one call, not in the host's arena: the region or the
            // lend says whether its type has `Debug`.
            if let Some(scoped) = value.read_lock::<rawr_runtime::scope::Scoped>() {
                return lent_unreadable(scoped.debug(), scoped.name());
            }
            if let Some(lent) = value.read_lock::<rawr_runtime::scope::Lent>() {
                return lent_unreadable(lent.debug(), lent.name());
            }
            if let Some(unreadable) = UNDEBUGGABLE.get().and_then(|name| name(value)) {
                return Some(unreadable);
            }
            // Without a `Debug` text, `{:?}` falls back to the type's name.
            let name = (***variant).type_name();
            (format!("{value:?}") == name).then_some(Unreadable::NoDebug(name))
        }
        _ => None,
    }
}

/// Why a scoped or lent value of type `name` has no `Debug` text, from what
/// reading it gave: none when it has one, its type's lack of `Debug`, or
/// where it is when it can't be reached from here.
fn lent_unreadable(
    text: Result<Option<String>, rawr_runtime::scope::Error>,
    name: &'static str,
) -> Option<Unreadable> {
    match text {
        Ok(Some(_)) => None,
        Ok(None) => Some(Unreadable::NoDebug(name)),
        Err(rawr_runtime::scope::Error::Busy) => Some(Unreadable::Held),
        Err(_) => Some(Unreadable::Elsewhere),
    }
}

/// Why `unreadable` has no `Debug` text, as a tool shows it.
fn reason(unreadable: Unreadable) -> String {
    match unreadable {
        Unreadable::NoDebug(name) => {
            format!("`{}` doesn't implement `Debug`", short_type_name(name))
        }
        Unreadable::Held => "the program's crate values can't be read at this step: a native \
                             call it runs inside holds them"
            .to_owned(),
        Unreadable::Elsewhere => "this crate value can't be read from this thread: another \
                                  thread or call holds it"
            .to_owned(),
    }
}

/// A type's name as rustc writes it in a message: each path trimmed to its
/// last segment, `Window<Id>` for `app::Window<app::Id>`.
fn short_type_name(name: &str) -> String {
    let mut output = String::with_capacity(name.len());
    let mut segment = String::new();
    for character in name.chars() {
        if character.is_alphanumeric() || character == '_' || character == ':' {
            segment.push(character);
        } else {
            output.push_str(segment.rsplit("::").next().unwrap_or_default());
            segment.clear();
            output.push(character);
        }
    }
    output.push_str(segment.rsplit("::").next().unwrap_or_default());
    output
}

/// Where a step of the program is: its file and line.
pub type Locate = dyn Fn(Position) -> Option<(String, usize)> + Send + Sync;

/// One generation as the inspector reads it, once it compiled: where its
/// steps are, what code evaluated at a pause compiles into, and the files
/// a hosted inspector's breakpoints read their lines from. A request reads
/// all of them from the same generation.
struct Placed {
    locate: Box<Locate>,
    program: Option<Program>,
    snapshot: Option<crate::package::snapshot::Snapshot>,
}

/// A compiled program's entry source and the compiler's positions, which
/// place a step of the lowered program in its file and line, and a panic
/// at its place.
pub struct Located {
    entry: rawr_runtime::diagnostic::Source,
    positions: Arc<crate::program::Positions>,
    /// The files it was compiled from, when a debugger was registered.
    snapshot: Option<crate::package::snapshot::Snapshot>,
    /// The parses it compiled from, when its compiler kept them and a
    /// debugger was registered: code evaluated in it reads them.
    parses: Option<crate::package::Parses>,
    /// The native metadata the compile that placed it lowered against,
    /// which code evaluated in it compiles against too.
    #[cfg(feature = "rust-import")]
    native: Option<crate::package::import::runner::account::Native>,
}

impl Located {
    // Only a runner's compiler, a rust-import build, keeps one.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn new(
        entry: rawr_runtime::diagnostic::Source,
        positions: crate::program::Positions,
    ) -> Self {
        Self {
            entry,
            positions: Arc::new(positions),
            snapshot: None,
            parses: None,
            #[cfg(feature = "rust-import")]
            native: None,
        }
    }

    /// It compiled against `native`, its compiler's native metadata.
    #[cfg(feature = "rust-import")]
    pub(crate) fn with_native(
        self,
        native: Option<crate::package::import::runner::account::Native>,
    ) -> Self {
        Self { native, ..self }
    }

    /// It compiled from `snapshot`, reading `parses`.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn with_snapshot(
        self,
        snapshot: crate::package::snapshot::Snapshot,
        parses: Option<crate::package::Parses>,
    ) -> Self {
        Self {
            snapshot: Some(snapshot),
            parses,
            ..self
        }
    }

    /// The program's entry source.
    #[must_use]
    pub const fn entry(&self) -> &rawr_runtime::diagnostic::Source {
        &self.entry
    }

    /// The compiler's positions, which place a step of the lowered
    /// program in its files.
    #[must_use]
    pub const fn positions(&self) -> &Arc<crate::program::Positions> {
        &self.positions
    }

    /// The files it was compiled from, when a debugger was registered.
    #[must_use]
    pub const fn snapshot(&self) -> Option<&crate::package::snapshot::Snapshot> {
        self.snapshot.as_ref()
    }

    /// The parses it compiled from, when its compiler kept them and a
    /// debugger was registered.
    #[must_use]
    pub const fn parses(&self) -> Option<&crate::package::Parses> {
        self.parses.as_ref()
    }

    /// The compiler code evaluated in this program compiles with: `engine`,
    /// the engine a pause runs on, lending the native metadata the compile
    /// that placed it lowered against (D1174.2).
    #[must_use]
    pub fn compiler<'engine>(
        &'engine self,
        engine: &'engine rawr_runtime::Engine,
    ) -> crate::package::Compiler<'engine> {
        let compiler = crate::package::Compiler::new(engine);
        #[cfg(feature = "rust-import")]
        let compiler = compiler.lending(self.native.as_ref());
        compiler
    }

    /// The file and line of the program's statement at `position` in the
    /// lowered program, or `None` in code the compiler wrote around or
    /// among the program's statements.
    #[must_use]
    pub fn line(&self, position: Position) -> Option<(String, usize)> {
        let (file, span) = self.positions.locate_statement(&self.entry, position)?;
        Some((file.identity().to_owned(), span.start().line()?))
    }

    /// The report of `error`, a run-time failure of the program, at its
    /// place in the program's files, named by `name`; at the entry's alone
    /// in code the compiler wrote.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn report(
        &self,
        error: &EvalAltResult,
        name: impl Fn(&rawr_runtime::diagnostic::Source) -> rawr_runtime::diagnostic::Source,
    ) -> Option<rawr_runtime::diagnostic::Report> {
        let (file, span) = match self.positions.locate(&self.entry, error) {
            Some((file, span)) => (file, Some(span)),
            None => (&self.entry, None),
        };
        rawr_runtime::diagnostic::Report::from_evaluation_located(name(file), span, error).ok()
    }
}

struct Request {
    // A socket's request gives itself up by its id.
    #[cfg_attr(not(unix), allow(dead_code))]
    id: u64,
    name: Option<String>,
    file: Option<String>,
    /// Which frame: 0 for the function the program is in, 1 for its
    /// caller, and on (#511).
    frame: usize,
    /// Code to evaluate where the program is paused (#490).
    code: Option<String>,
    /// An expression to read where the program is paused, for a hover.
    hover: Option<hover::Ask>,
    /// The pause it was asked in, by its count, when the program was
    /// paused: only that pause answers it, and its end retires it
    /// (D1097.4).
    asked: Option<u64>,
    shape: Shape,
    reply: Reply,
}

impl Request {
    /// The answer to a request whose pause ended before it was answered:
    /// the program went on, and its next pause is at another place. It
    /// names the pause it was asked in by its count (D1097.4).
    fn retired(&self) -> Value {
        if self.code.is_some() || self.hover.is_some() {
            json!({
                "error": "the program went on before this was evaluated",
                "resumed": true,
                "paused": null,
                "pauses": self.asked,
            })
        } else {
            json!({ "reached": false, "resumed": true, "paused": null, "pauses": self.asked })
        }
    }
}

/// How a paused program goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// To the next statement in this function or one it returns to.
    Over,
    /// To the next statement, in a function it calls too.
    Into,
    /// To the next statement in a function it returns to.
    Out,
    /// To the next statement it runs, wherever that is: a tool asked it to
    /// pause.
    Pause,
}

enum Resume {
    Continue,
    Step(Step),
}

/// Where the pauses, departures and step ends stood when a step began:
/// the step's answer waits for one of them to move.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Seen {
    pauses: u64,
    departures: u64,
    ended: u64,
}

impl Seen {
    fn of(state: &State) -> Self {
        Self {
            pauses: state.pauses,
            departures: state.departures,
            ended: state.ended,
        }
    }

    /// The answer to the step that began here, once `state` moved past
    /// it. A step ends at its first pause or its departure, which no later
    /// one follows without a resume: a pause the departure led to is told
    /// as its event.
    fn answer(self, state: &State) -> Option<Value> {
        let now = Self::of(state);
        if now == self {
            return None;
        }
        Some(if now.departures != self.departures {
            json!({ "paused": null, "native": true })
        } else if now.pauses == self.pauses {
            // A continue ended the step before it paused.
            json!({ "paused": null })
        } else {
            json!({ "paused": state.last })
        })
    }
}

/// A step waiting for its answer, which the program gives at a later
/// step: a host's, or a socket's, which its tool gives up by its id.
struct Stepped {
    #[cfg_attr(not(unix), allow(dead_code))]
    id: u64,
    seen: Seen,
    reply: Reply,
}

/// A step that pauses again at the next statement it reaches.
struct Stepping {
    step: Step,
    /// The call depth, position and line it started at.
    depth: usize,
    position: Position,
    file: String,
    line: usize,
    /// The program left the code it stepped from for native code, which
    /// called into the program again: its next statement pauses.
    anywhere: bool,
    /// The evaluation the step started in, while it runs: a call from
    /// native code into the program, which ends by returning to that code.
    home: Option<Home>,
}

/// One evaluation of the program on one thread, by where its runtime state
/// lives while it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Home {
    thread: std::thread::ThreadId,
    global: usize,
}

impl Home {
    fn of(context: &EvalContext) -> Self {
        Self {
            thread: std::thread::current().id(),
            global: std::ptr::from_ref(context.global_runtime_state()).addr(),
        }
    }
}

thread_local! {
    /// The callback is answering on this thread: steps of the `Debug` code
    /// and the code it runs are not answered and don't pause. Evaluations on
    /// other threads go on calling back, so one that reaches a breakpoint or
    /// a step's end meanwhile pauses there.
    static ANSWERING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct State {
    pending: Vec<Request>,
    /// The breakpoints, and the program's statements once it compiled.
    points: Vec<stops::Point>,
    /// How many times the breakpoints changed, kept with them.
    revision: u64,
    stops: Option<Arc<stops::Stops>>,
    /// Where the program is paused, as a tool reads it.
    paused: Option<Value>,
    /// How many times it paused, and the last place.
    pauses: u64,
    last: Value,
    /// How many steps went on into native code before they paused.
    departures: u64,
    /// How many steps a continue ended before they paused.
    ended: u64,
    resume: Option<Resume>,
    stepping: Option<Stepping>,
    /// The requests the program's event loop answers, which a pause gives
    /// up: the pause holds that loop.
    held: Vec<Arc<Interrupt>>,
    /// The steps waiting for their answers, answered once the program
    /// pauses or goes on.
    steps: Vec<Stepped>,
    /// A program thread holds the pause: one pauses at a time.
    holding: bool,
    /// The generation that runs next, once it compiled: its steps' lines
    /// and the program code evaluated at a pause compiles into, beside its
    /// `stops`.
    placed: Option<Arc<Placed>>,
    /// What a request does while no engine answers it.
    wanted: Wanted,
    /// Where the program tells that it paused and went on. Every event is
    /// told under this state's lock, so events go out in the order the
    /// state changed.
    told: Option<Told>,
}

impl State {
    /// Answer each request asked in a pause as resumed: the pause ended,
    /// and a later one is at another place (D1063.2). A request asked of
    /// the running program stays for its next matching step.
    fn retire(&mut self) {
        let (asked, running): (Vec<Request>, Vec<Request>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|request| request.asked.is_some());
        self.pending = running;
        for request in asked {
            let answer = request.retired();
            request.reply.send(answer);
        }
    }

    /// Answer each host's step the program moved past.
    fn settle_steps(&mut self) {
        let (settled, waiting): (Vec<Stepped>, Vec<Stepped>) = std::mem::take(&mut self.steps)
            .into_iter()
            .partition(|stepped| stepped.seen.answer(self).is_some());
        self.steps = waiting;
        for stepped in settled {
            if let Some(answer) = stepped.seen.answer(self) {
                stepped.reply.send(answer);
            }
        }
    }
}

/// What a request that reads or controls the program does while no
/// engine answers it.
#[derive(Default)]
enum Wanted {
    /// It waits for an engine to attach.
    #[default]
    Wait,
    /// The first one registers a debugger: the program started without
    /// one (#2266).
    Register(Deferred),
    /// An engine answers it.
    Attached,
}

/// What registering the debugger does, at the first request that reads or
/// controls the program (#2308): it places the generation that runs next,
/// calls what the host handed over and attaches each engine made
/// meanwhile, in that order, so a breakpoint the request sets is placed on
/// that generation's lines.
#[derive(Default)]
struct Deferred {
    register: Option<Box<dyn FnOnce() + Send>>,
    next: Option<Next>,
    /// Each engine made since, any of which may run the program: one
    /// dropped meanwhile is passed over.
    engines: Vec<Weak<Engine>>,
}

/// A generation compiled before the debugger registered: the functions it
/// compiled, which its breakpoints move to, and what places its steps,
/// made only once the debugger registers.
struct Next {
    functions: rawr_runtime::AST,
    place: Box<dyn FnOnce() -> Placed + Send>,
}

/// A number no other request or step of this process has: what its
/// tool gives it up by.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What a request a tool may give up waits for: a read or an eval in
/// `pending`, or a step among the steps, by its id.
#[cfg_attr(not(unix), allow(dead_code))]
enum Waiting {
    Read(u64),
    Step(u64),
}

/// Where a request goes for its answer.
enum Route {
    /// It has its answer.
    Answered(Value),
    /// The program's window answers it: `input`, `screenshot` or `menu`.
    Window(&'static str),
    /// The program's next matching step answers it, or its pause.
    Read,
    /// It resumes a paused program.
    Resume(Resume),
}

/// Where the program tells that it paused and went on (#535).
enum Told {
    /// The run's session, on a connection that first said where this
    /// program's socket is.
    #[cfg(unix)]
    Session(std::os::unix::net::UnixStream),
    /// A file, one event per line.
    File(std::path::PathBuf),
    /// A host's callback, which takes each event.
    Host(Box<dyn Fn(&Value) + Send + Sync>),
}

struct Shared {
    state: Mutex<State>,
    /// Program threads wait here: a pause for its next request or resume,
    /// a held start for its release, and a thread for the pause another
    /// holds.
    changed: Condvar,
    wake: Arc<AtomicBool>,
    breaks: Arc<BreakPositions>,
    /// A step is under way: each step calls back until it pauses.
    stepping: AtomicBool,
    /// The program waits at its first statement until a `release`.
    entry: AtomicBool,
    /// Where the breakpoints are kept across restarts, when they are.
    saved: Option<std::path::PathBuf>,
    /// How a pause waits.
    waits: Waits,
    /// Where a breakpoint reads its line's text.
    files: Files,
}

/// What tells an inspector's requests and pauses apart from another's: its
/// host seams and where it keeps its breakpoints.
struct Seams {
    saved: Option<std::path::PathBuf>,
    told: Option<Told>,
    waits: Waits,
    files: Files,
}

impl Shared {
    /// An inspector with no engine yet, holding `state`, through `seams`.
    fn new(state: State, seams: Seams) -> Self {
        let Seams {
            saved,
            told,
            waits,
            files,
        } = seams;
        Self {
            state: Mutex::new(State { told, ..state }),
            changed: Condvar::new(),
            wake: Arc::default(),
            breaks: Arc::default(),
            stepping: AtomicBool::new(false),
            entry: AtomicBool::new(false),
            saved,
            waits,
            files,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wake every wait on a change: a program thread paused, held at its
    /// start or waiting to pause, and a pause waiting through its host.
    /// Requests wait on channels of their own, not here.
    fn notify(&self) {
        self.changed.notify_all();
        if let Waits::Host(host) = &self.waits {
            host.wake();
        }
    }

    /// Wait in the program for a change, `state` let go meanwhile: on the
    /// `Condvar`, or suspended by the host. `Err` says why the host
    /// couldn't suspend it, `state` held again.
    fn park<'s>(
        &'s self,
        state: MutexGuard<'s, State>,
    ) -> Result<MutexGuard<'s, State>, (MutexGuard<'s, State>, String)> {
        match &self.waits {
            Waits::Thread => Ok(self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner)),
            Waits::Host(host) => {
                drop(state);
                match host.wait() {
                    Ok(()) => Ok(self.state()),
                    Err(reason) => Err((self.state(), reason)),
                }
            }
        }
    }

    /// A request needs an engine: the first one registers a debugger with
    /// the program, when it started without one. The generation that runs
    /// next is placed under the lock that ends the deferral, so one placed
    /// after it is newer. The engines attach once the lock is let go.
    fn want(self: &Arc<Self>) {
        let mut state = self.state();
        if !matches!(state.wanted, Wanted::Register(_)) {
            return;
        }
        let Wanted::Register(deferred) = std::mem::take(&mut state.wanted) else {
            return;
        };
        let Deferred {
            register,
            next,
            engines,
        } = deferred;
        if let Some(Next { functions, place }) = next {
            let placed = Arc::new(place());
            let stops = Arc::new(stops_of(&functions, Some(&placed)));
            state.placed = Some(placed);
            self.moved(&mut state, stops);
        }
        drop(state);
        if let Some(register) = register {
            register();
        }
        for engine in engines.iter().filter_map(Weak::upgrade) {
            Inspector(Arc::clone(self)).attach_running(&engine);
        }
    }

    /// Have every evaluation call back at its next step while a request
    /// waits for one, or while a step pauses wherever the program goes: an
    /// evaluation native code started before the step, or one that copies
    /// the state of a call that wasn't stepping, calls back at no other
    /// step.
    fn rouse(&self, state: &State) {
        let anywhere = state
            .stepping
            .as_ref()
            .is_some_and(|stepping| stepping.anywhere);
        self.wake.store(
            anywhere || !state.pending.is_empty() || self.entry.load(Ordering::Acquire),
            Ordering::Release,
        );
    }

    /// The generation that runs next, once it compiled.
    fn placed(&self) -> Option<Arc<Placed>> {
        self.state().placed.clone()
    }

    /// The program that runs next has `stops`: its breakpoints move to
    /// where their lines are now, and those whose line is gone are removed.
    fn moved(&self, state: &mut State, stops: Arc<stops::Stops>) {
        let placed = state.placed.clone();
        let read = |file: &str| self.files.read(file, placed.as_deref());
        let points: Vec<stops::Point> = state
            .points
            .iter()
            .filter_map(|point| stops::moved(point, &stops, &read))
            .collect();
        let changed = points.len() != state.points.len()
            || points
                .iter()
                .zip(&state.points)
                .any(|(now, was)| now.spec != was.spec);
        state.points = points;
        state.stops = Some(stops);
        self.armed(state);
        if changed {
            self.save(state);
        }
    }
}

/// The statements of the program `ast` compiled, placed by `placed`.
fn stops_of(ast: &rawr_runtime::AST, placed: Option<&Placed>) -> stops::Stops {
    stops::Stops::of(ast, &|position| {
        placed.and_then(|placed| (placed.locate)(position))
    })
}

/// Where `position` is in the program's files, as `placed` places it.
fn locate(placed: Option<&Placed>, position: Position) -> Option<(String, usize)> {
    placed.and_then(|placed| (placed.locate)(position))
}

/// A socket a tool asks for a running program's values on, and pauses it
/// at breakpoints through. Each engine attached to it answers: a runner
/// compiles each generation of the program on an engine of its own.
#[derive(Clone)]
pub struct Inspector(Arc<Shared>);

impl Inspector {
    /// Serve requests on a Unix socket at `socket`, replacing a stale one
    /// there. Nothing answers them until an engine is attached. The
    /// breakpoints are kept beside the socket, so a program started again
    /// there has them.
    ///
    /// # Errors
    ///
    /// When the socket can't be bound.
    #[cfg(unix)]
    pub fn bind(socket: &std::path::Path) -> std::io::Result<Self> {
        use std::os::unix::net::UnixListener;

        let _ = std::fs::remove_file(socket);
        let listener = UnixListener::bind(socket)?;
        let saved = socket.with_file_name(BREAKPOINTS);
        let kept = std::fs::read(&saved)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or_default();
        let points = kept["breakpoints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(stops::Point::from_json)
            .collect();
        let state = State {
            points,
            revision: kept["revision"].as_u64().unwrap_or(0),
            ..State::default()
        };
        let shared = Arc::new(Shared::new(
            state,
            Seams {
                saved: Some(saved),
                told: std::env::var_os(EVENTS)
                    .filter(|path| !path.is_empty())
                    .and_then(|path| Told::open(std::path::PathBuf::from(path), socket)),
                waits: Waits::Thread,
                files: Files::Disk,
            },
        ));
        let listening = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("rawr-inspect".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let shared = Arc::clone(&listening);
                    let _ = std::thread::Builder::new()
                        .name("rawr-inspect-request".into())
                        .spawn(move || shared.handle(stream));
                }
            })?;
        let inspector = Self(shared);
        if std::env::var_os(HOLD).is_some_and(|value| !value.is_empty()) {
            inspector.hold();
        }
        Ok(inspector)
    }

    /// An inspector with no socket, whose host hands it each request with
    /// [`Inspector::ask`], as a browser page does (D1057.2). A pause waits
    /// through `host`, each event goes to `tell`, and a breakpoint reads
    /// its line from the files the running program compiled from. Its
    /// breakpoints last as long as it does.
    pub fn hosted(
        host: impl Host + 'static,
        tell: impl Fn(&Value) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Shared::new(
            State::default(),
            Seams {
                saved: None,
                told: Some(Told::Host(Box::new(tell))),
                waits: Waits::Host(Box::new(host)),
                files: Files::Compiled,
            },
        )))
    }

    /// Take `request`, one line of the socket's protocol, and hand its
    /// answer to `reply` without waiting: at once when it has one, or at
    /// the program's step that answers it. A host's request is never given
    /// up. Window input, screenshots and menus reach a window this
    /// inspector doesn't serve, and are answered with an error.
    pub fn ask(&self, request: &Value, reply: impl FnOnce(Value) + Send + 'static) {
        let shared = &self.0;
        let _ = shared.take(shared.route(request), request, Reply::new(reply));
    }

    /// The program that runs next is the generation `located` places,
    /// compiled as `ast`: code evaluated at a pause compiles into it, a
    /// hosted inspector reads lines from the files it compiled from, and
    /// its breakpoints move to it. The locator reads `located`'s sources
    /// from the socket's threads.
    pub fn compiled_from(&self, located: &Arc<Located>, ast: &rawr_runtime::AST) {
        let lines = Arc::clone(located);
        self.generation(
            Placed {
                locate: Box::new(move |position| lines.line(position)),
                program: Program::of(located),
                snapshot: located.snapshot().cloned(),
            },
            ast,
        );
    }

    /// The program that runs next is the generation compiled as `ast`,
    /// whose steps `locate` places: code evaluated at a pause compiles into
    /// the program `program` makes, when it makes one (#490), and its
    /// breakpoints move to it. While the debugger waits for the first
    /// request ([`Self::defer`]), the newest generation and the functions
    /// it compiled are kept, and `program` runs once that request
    /// registers it (#2308).
    pub fn next(
        &self,
        ast: &rawr_runtime::AST,
        program: impl FnOnce() -> Option<Program> + Send + 'static,
        locate: impl Fn(Position) -> Option<(String, usize)> + Send + Sync + 'static,
    ) {
        let place = move || Placed {
            locate: Box::new(locate),
            program: program(),
            snapshot: None,
        };
        let mut state = self.0.state();
        if let Wanted::Register(deferred) = &mut state.wanted {
            deferred.next = Some(Next {
                functions: ast.clone_functions_only(),
                place: Box::new(place),
            });
            return;
        }
        drop(state);
        self.generation(place(), ast);
    }

    /// `placed`'s generation, compiled as `ast`, runs next: its lines and
    /// its statements change under one lock, and its breakpoints move.
    fn generation(&self, placed: Placed, ast: &rawr_runtime::AST) {
        let placed = Arc::new(placed);
        let stops = Arc::new(stops_of(ast, Some(&placed)));
        let mut state = self.0.state();
        state.placed = Some(placed);
        self.0.moved(&mut state, stops);
    }

    /// Hold the program at the first statement it wrote until a `release`
    /// request: every evaluation calls back at its next step until then.
    pub fn hold(&self) {
        let shared = &self.0;
        let state = shared.state();
        shared.entry.store(true, Ordering::Release);
        shared.rouse(&state);
    }

    /// Answer requests from the program `engine` runs, and pause it at the
    /// breakpoints, from the first evaluation it starts.
    pub fn attach(&self, engine: &mut Engine) {
        self.prepare(engine);
        self.0.state().wanted = Wanted::Attached;
        let shared = Arc::clone(&self.0);
        #[allow(deprecated)]
        engine.register_debugger(
            |_, debugger| debugger,
            move |mut context, event, node, _source, position| {
                Ok(shared.on_step(&mut context, event, node, position))
            },
        );
    }

    /// Ready `engine` to take this inspector's debugger while it runs
    /// ([`Self::attach_running`]): it reads the wake and the breakpoints
    /// from now on, which cost nothing until a debugger is registered.
    pub fn prepare(&self, engine: &mut Engine) {
        engine.wake_debugger_on(Arc::clone(&self.0.wake));
        engine.break_debugger_at(Arc::clone(&self.0.breaks));
    }

    /// Answer requests from the program `engine` runs from its next step
    /// on, and pause it at the breakpoints: the engine takes the debugger
    /// while it runs (#2297), [`prepared`](Self::prepare) for it when it
    /// was made. `false` when it has a debugger already.
    pub fn attach_running(&self, engine: &Engine) -> bool {
        let shared = Arc::clone(&self.0);
        let attached = engine.attach_debugger(
            |_, debugger| debugger,
            move |mut context, event, node, _source, position| {
                Ok(shared.on_step(&mut context, event, node, position))
            },
        );
        if attached {
            self.0.state().wanted = Wanted::Attached;
        }
        attached
    }

    /// `engine`, [`prepared`](Self::prepare) for this inspector, takes its
    /// debugger: now, or while the debugger waits for the first request
    /// ([`Self::defer`]), once that request registers it. An engine
    /// dropped before then is passed over.
    pub fn adopt(&self, engine: &Arc<Engine>) {
        let mut state = self.0.state();
        if let Wanted::Register(deferred) = &mut state.wanted {
            deferred.engines.retain(|engine| engine.strong_count() > 0);
            deferred.engines.push(Arc::downgrade(engine));
            return;
        }
        drop(state);
        self.attach_running(engine);
    }

    /// Until an engine attaches, register the debugger when the first
    /// request that reads or controls the program arrives, which then
    /// waits for an engine as any request does: a program that started
    /// without a debugger registers one then (#2266). The engines
    /// [`adopted`](Self::adopt) meanwhile attach then, and the generation
    /// [`Self::next`] kept is placed. Window input, screenshots and menus
    /// need no engine, and register nothing.
    pub fn defer(&self) {
        let mut state = self.0.state();
        if matches!(state.wanted, Wanted::Wait) {
            state.wanted = Wanted::Register(Deferred::default());
        }
    }

    /// As [`Self::defer`], and call `register` too when the request
    /// registers the debugger, after the generation kept is placed. A
    /// later `register` replaces this one.
    pub fn register_on_request(&self, register: impl FnOnce() + Send + 'static) {
        self.defer();
        if let Wanted::Register(deferred) = &mut self.0.state().wanted {
            deferred.register = Some(Box::new(register));
        }
    }

    /// Place the program's steps with `locate` from now on: the positions
    /// of the program that runs next, in which no code is evaluated.
    pub fn locate_with(
        &self,
        locate: impl Fn(Position) -> Option<(String, usize)> + Send + Sync + 'static,
    ) {
        self.set_placed(Placed {
            locate: Box::new(locate),
            program: None,
            snapshot: None,
        });
    }

    /// The program that runs next: code evaluated at a pause compiles into
    /// `program`, when there is one (#490), and `locate` places its steps.
    pub fn place(
        &self,
        program: Option<Program>,
        locate: impl Fn(Position) -> Option<(String, usize)> + Send + Sync + 'static,
    ) {
        self.set_placed(Placed {
            locate: Box::new(locate),
            program,
            snapshot: None,
        });
    }

    fn set_placed(&self, placed: Placed) {
        self.0.state().placed = Some(Arc::new(placed));
    }

    /// The program that runs next compiled as `ast`, its steps placed by
    /// [`Self::locate_with`]: its breakpoints move to where their lines are
    /// now, and those whose line is gone are removed. A generation placed
    /// while its statements were found leaves them to its own compile.
    pub fn compiled(&self, ast: &rawr_runtime::AST) {
        let shared = &self.0;
        let placed = shared.placed();
        let stops = Arc::new(stops_of(ast, placed.as_deref()));
        let mut state = shared.state();
        let same = match (&placed, &state.placed) {
            (Some(placed), Some(now)) => Arc::ptr_eq(placed, now),
            (None, None) => true,
            _ => false,
        };
        if same {
            shared.moved(&mut state, stops);
        }
    }
}

/// How deep in calls the program is where `context` is, which steps
/// compare: the evaluation's call level, which counts the calls entered
/// before the debugger was registered too, so a step out of one ends.
fn depth(context: &EvalContext) -> usize {
    context.global_runtime_state().level
}

impl Shared {
    /// Take one request from `stream` and answer it. The tool sends one
    /// line and then only waits, so the end of its stream is its leaving: a
    /// thread blocked reading it gives the request up then.
    #[cfg(unix)]
    fn handle(self: &Arc<Self>, stream: std::os::unix::net::UnixStream) {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        let mut line = String::new();
        let Ok(reading) = stream.try_clone() else {
            return;
        };
        let mut reading = BufReader::new(reading);
        if reading.read_line(&mut line).is_err() {
            return;
        }
        let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let gone = Arc::new(Interrupt::default());
        let watching = Arc::clone(&gone);
        let _ = std::thread::Builder::new()
            .name("rawr-inspect-watch".into())
            .spawn(move || {
                let _ = reading.read(&mut [0_u8; 1]);
                watching.fire();
            });
        // Every request is answered, a panic as its error, so a tool that
        // reads the end before an answer knows the process ended (#1964).
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.respond(&request, &gone)
        }))
        .unwrap_or_else(|_| json!({ "error": "the program panicked answering this request" }));
        let mut stream = stream;
        let _ = writeln!(stream, "{answer}");
        // The watch ends with the stream.
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }

    /// The answer to one request, which `gone` gives up. The window's
    /// requests wait on the window. Every other one goes in as a host's
    /// does, its answer handed to a channel of its own, which the tool's
    /// leaving wakes too: only program threads wait on the state.
    #[cfg(unix)]
    fn respond(self: &Arc<Self>, request: &Value, gone: &Arc<Interrupt>) -> Value {
        let route = match self.route(request) {
            Route::Window("input") => return self.input(request, gone),
            Route::Window("screenshot") => return self.screenshot(request, gone),
            Route::Window(_) => return self.menu(request, gone),
            route => route,
        };
        let (reply, answer) = mpsc::channel();
        // Every answer is an object: null says the tool went away.
        let giving_up = reply.clone();
        gone.on_fire(move || {
            let _ = giving_up.send(Value::Null);
        });
        let replying = Reply::new(move |value| {
            let _ = reply.send(value);
        });
        let waiting = self.take(route, request, replying);
        match answer.recv() {
            Ok(Value::Null) | Err(_) => {}
            Ok(value) => return value,
        }
        let given_up = match waiting {
            Some(waiting) => self.withdraw(waiting),
            None => json!({ "reached": false }),
        };
        // An answer made while the request was being given up.
        answer
            .try_iter()
            .find(|value| !value.is_null())
            .unwrap_or(given_up)
    }

    /// Take `request`, as `route` routes it, and hand its answer to
    /// `reply`: now, or once the program gives it. A window's request is
    /// answered with an error: an inspector that serves the window takes
    /// those itself. What waits for the program, by which its tool gives
    /// it up.
    fn take(&self, route: Route, request: &Value, reply: Reply) -> Option<Waiting> {
        match route {
            Route::Answered(answer) => {
                reply.send(answer);
                None
            }
            Route::Window(op) => {
                reply.send(json!({
                    "error": format!("`{op}` reaches a window this inspector doesn't serve")
                }));
                None
            }
            // A refusal goes back through `reply` too.
            Route::Read => self.queue(request, reply).map(Waiting::Read),
            Route::Resume(resume) => match self.resume(resume) {
                Ok(answer) => {
                    reply.send(answer);
                    None
                }
                Err((mut state, seen)) => {
                    let id = next_id();
                    state.steps.push(Stepped { id, seen, reply });
                    Some(Waiting::Step(id))
                }
            },
        }
    }

    /// Give up what `waiting` waits for, its tool gone: the answer a tool
    /// that went away gets.
    #[cfg(unix)]
    fn withdraw(&self, waiting: Waiting) -> Value {
        let mut state = self.state();
        match waiting {
            Waiting::Read(id) => {
                state.pending.retain(|request| request.id != id);
                self.rouse(&state);
                json!({ "reached": false })
            }
            Waiting::Step(id) => {
                state.steps.retain(|stepped| stepped.id != id);
                json!({ "paused": null })
            }
        }
    }

    /// What `request` asks for: an answer made now, or one the window,
    /// a step of the program or a step's pause gives.
    fn route(self: &Arc<Self>, request: &Value) -> Route {
        let op = request.get("op").and_then(Value::as_str);
        match op {
            Some("input") => return Route::Window("input"),
            Some("screenshot") => return Route::Window("screenshot"),
            Some("menu") => return Route::Window("menu"),
            _ => self.want(),
        }
        match op {
            Some("break") => Route::Answered(self.set(request)),
            Some("clear") => Route::Answered(self.clear(request)),
            Some("continue") => Route::Resume(Resume::Continue),
            Some("pause") => Route::Answered(self.interrupt()),
            Some("release") => Route::Answered(self.let_go()),
            Some("step") => Route::Resume(Resume::Step(
                match request.get("kind").and_then(Value::as_str) {
                    Some("into") => Step::Into,
                    Some("out") => Step::Out,
                    _ => Step::Over,
                },
            )),
            // A read, or code evaluated where the program is paused.
            _ => Route::Read,
        }
    }

    /// Hold `gone` for a pause to give up too, unless the program is
    /// paused: its pause, then.
    fn hold(&self, gone: &Arc<Interrupt>) -> Option<Value> {
        let mut state = self.state();
        if let Some(paused) = state.paused.clone() {
            return Some(paused);
        }
        state.held.push(Arc::clone(gone));
        None
    }

    fn release(&self, gone: &Arc<Interrupt>) {
        self.state().held.retain(|held| !Arc::ptr_eq(held, gone));
    }

    /// Send the program's window an input. A paused program holds its
    /// event loop, so it takes none until it goes on; an input that makes it
    /// pause is answered with the pause.
    fn input(&self, request: &Value, gone: &Arc<Interrupt>) -> Value {
        if let Some(paused) = self.hold(gone) {
            return json!({ "error": "paused", "paused": paused });
        }
        let answer = input::answer(request, gone);
        self.release(gone);
        answer.unwrap_or_else(|| self.taken())
    }

    /// The answer to an input a pause took: it names the pause that took
    /// it, which a continue may have ended since.
    fn taken(&self) -> Value {
        json!({ "error": "paused", "paused": self.state().last.clone(), "taken": true })
    }

    /// Capture the program's window. A paused program holds its event
    /// loop, so its window draws nothing until it goes on.
    fn screenshot(&self, request: &Value, gone: &Arc<Interrupt>) -> Value {
        if let Some(paused) = self.hold(gone) {
            return json!({ "error": "paused", "paused": paused });
        }
        let answer = screenshot::answer(request, gone);
        self.release(gone);
        answer
            .unwrap_or_else(|| json!({ "error": "paused", "paused": self.state().paused.clone() }))
    }

    /// Read the program's menu bar, or choose one of rawr's items. A paused
    /// program holds its event loop, where menus are read and chosen, so
    /// the request waits for neither.
    fn menu(&self, request: &Value, gone: &Arc<Interrupt>) -> Value {
        if let Some(paused) = self.hold(gone) {
            return json!({ "error": "paused", "paused": paused });
        }
        let answer = menu::answer(request, gone);
        self.release(gone);
        answer.unwrap_or_else(|| {
            let paused = self.state().paused.clone();
            match paused {
                Some(paused) => json!({ "error": "paused", "paused": paused }),
                None => json!({ "error": "the tool went away" }),
            }
        })
    }

    /// Queue a read for the program's next matching step, or its pause,
    /// which answers it through `reply`; its id. `None` when it is refused,
    /// the refusal sent through `reply`.
    fn queue(&self, request: &Value, reply: Reply) -> Option<u64> {
        let text = |key: &str| request.get(key).and_then(Value::as_str).map(str::to_owned);
        let id = next_id();
        let mut state = self.state();
        // Code waits only in a pause, which answers every request it finds
        // before it goes on: one asked of a running program would wait for
        // the next.
        let hover = hover::Ask::of(request);
        if (request.get("code").is_some() || hover.is_some()) && state.paused.is_none() {
            drop(state);
            reply.send(json!({ "error": "not paused" }));
            return None;
        }
        let asked = state.paused.is_some().then_some(state.pauses);
        state.pending.push(Request {
            id,
            name: text("name"),
            file: text("file"),
            frame: request
                .get("frame")
                .and_then(Value::as_u64)
                .and_then(|frame| usize::try_from(frame).ok())
                .unwrap_or(0),
            code: text("code").filter(|_| hover.is_none()),
            hover,
            asked,
            shape: Shape::of(request),
            reply,
        });
        drop(state);
        self.wake.store(true, Ordering::Release);
        self.notify();
        Some(id)
    }

    /// Set a breakpoint. The program pauses when it reaches it; the answer
    /// has the pause it is in already, if any.
    fn set(&self, request: &Value) -> Value {
        let spec = match (
            request.get("function").and_then(Value::as_str),
            request.get("file").and_then(Value::as_str),
            request
                .get("line")
                .and_then(Value::as_u64)
                .and_then(|line| usize::try_from(line).ok()),
        ) {
            (Some(name), ..) => stops::Spec::Function {
                name: name.to_owned(),
            },
            (None, Some(file), Some(line)) => stops::Spec::Line {
                file: file.to_owned(),
                line,
                text: String::new(),
            },
            _ => {
                return json!({ "error": "a breakpoint needs a `file` and a `line`, or a `function`" })
            }
        };
        let mut state = self.state();
        // Named by the revision this set makes.
        let placed = state.placed.clone();
        let read = |file: &str| self.files.read(file, placed.as_deref());
        let mut point = match stops::set(state.revision + 1, spec, state.stops.as_deref(), &read) {
            Ok(point) => point,
            Err(error) => return json!({ "error": error }),
        };
        let compiled = state.stops.is_some();
        let lines = lines(&state, &point);
        // A breakpoint set again keeps its id.
        if let Some(held) = state.points.iter().find(|held| held.spec == point.spec) {
            point.id = held.id;
        }
        let spec = point.to_json();
        state.points.retain(|held| held.spec != point.spec);
        state.points.push(point);
        self.armed(&state);
        self.save(&mut state);
        let mut answer = told(&state);
        answer["set"] = spec;
        answer["lines"] = json!(lines);
        answer["compiled"] = json!(compiled);
        answer["paused"] = json!(state.paused);
        answer
    }

    /// Remove the breakpoints a request names: all of them when it names
    /// none.
    fn clear(&self, request: &Value) -> Value {
        let file = request.get("file").and_then(Value::as_str);
        let line = request
            .get("line")
            .and_then(Value::as_u64)
            .and_then(|line| usize::try_from(line).ok());
        let function = request.get("function").and_then(Value::as_str);
        let mut state = self.state();
        let before = state.points.len();
        state
            .points
            .retain(|point| !point.spec.cleared_by(file, line, function));
        let cleared = before - state.points.len();
        if cleared > 0 {
            self.armed(&state);
            self.save(&mut state);
        }
        let told = told(&state);
        json!({
            "cleared": cleared,
            "left": told["breakpoints"],
            "paused": state.paused,
            "revision": told["revision"],
        })
    }

    /// Resume a paused program. A step is answered where it pauses, or
    /// once it went on into the native code that called the program, which
    /// it can't stop in: `{"paused": null, "native": true}`, its pause told
    /// as an event at the next statement the program runs. A continue is
    /// answered once the program runs on. A continue while a step runs
    /// ends the step, whose wait is answered, so a step that never pauses
    /// holds no tool. `Err` is a step under way, with the state held and
    /// where it began, which [`Seen::answer`] answers once it moved.
    fn resume(&self, resume: Resume) -> Result<Value, (MutexGuard<'_, State>, Seen)> {
        let mut state = self.state();
        if state.paused.is_none() {
            // A step the paused program hasn't taken up yet is under way
            // too: the continue takes its place.
            let taken_up = matches!(state.resume, Some(Resume::Step(_)));
            if matches!(resume, Resume::Continue) && (taken_up || state.stepping.take().is_some()) {
                if taken_up {
                    state.resume = Some(Resume::Continue);
                }
                self.stepping.store(false, Ordering::Release);
                state.ended += 1;
                state.settle_steps();
                self.rouse(&state);
                self.notify();
                return Ok(json!({ "paused": null }));
            }
            return Ok(json!({ "error": "not paused" }));
        }
        let seen = Seen::of(&state);
        let step = matches!(resume, Resume::Step(_));
        state.resume = Some(resume);
        // The program runs on from now: a request after this one is the
        // running program's, which the pause no longer answers. One the
        // paused thread hasn't taken yet is answered here, under the lock
        // the pause takes its requests under, so the pause never sees it.
        state.paused = None;
        state.retire();
        self.rouse(&state);
        self.notify();
        if !step {
            return Ok(json!({ "paused": null }));
        }
        Err((state, seen))
    }

    /// Pause the running program at the next statement it runs, answered
    /// at once: the pause it is in already, if any. A program waiting in
    /// native code, as a window's event loop, pauses when that code calls
    /// into it again.
    fn interrupt(&self) -> Value {
        let mut state = self.state();
        if state.paused.is_some() {
            return json!({ "paused": state.paused });
        }
        state.stepping = Some(Stepping {
            step: Step::Pause,
            depth: 0,
            position: Position::NONE,
            file: String::new(),
            line: 0,
            anywhere: true,
            home: None,
        });
        self.stepping.store(true, Ordering::Release);
        // The engine calls back at its next step, which goes on stepping.
        self.rouse(&state);
        json!({ "paused": null })
    }

    /// Let a program held at its start run on: answered at once.
    fn let_go(&self) -> Value {
        let state = self.state();
        let released = self.entry.swap(false, Ordering::AcqRel);
        self.rouse(&state);
        drop(state);
        self.notify();
        json!({ "released": released })
    }

    /// Wait at the program's first statement until a `release`, or until
    /// the host can't wait.
    fn wait_entry(&self) {
        let mut state = self.state();
        while self.entry.load(Ordering::Acquire) {
            state = match self.park(state) {
                Ok(state) => state,
                Err(_) => return,
            };
        }
    }

    /// Break at every breakpoint's steps.
    fn armed(&self, state: &State) {
        self.breaks.set(
            state
                .points
                .iter()
                .flat_map(|point| point.at.iter().copied()),
        );
    }

    /// The breakpoints changed: count the change, keep them for a program
    /// started again, and tell every shell what the file now holds.
    fn save(&self, state: &mut State) {
        state.revision += 1;
        let mut told = told(state);
        if let Some(saved) = &self.saved {
            let _ = std::fs::write(saved, told.to_string());
        }
        told["event"] = json!("breakpoints");
        state.emit(&told);
    }

    /// At a step of the program: answer what waits, and pause at a
    /// breakpoint or where a step ends. The command keeps a step going.
    fn on_step(
        &self,
        context: &mut EvalContext,
        event: DebuggerEvent,
        node: rawr_runtime::ast::ASTNode,
        position: Position,
    ) -> DebuggerCommand {
        if ANSWERING.get() {
            return DebuggerCommand::Continue;
        }
        // A native call's end has no bindings of the program's to read.
        if self.wake.load(Ordering::Acquire)
            && !matches!(
                event,
                DebuggerEvent::FunctionExitWithValue(_) | DebuggerEvent::FunctionExitWithError(_)
            )
        {
            self.answer(context, position);
        }
        // A program held at its start waits at its first statement; a
        // breakpoint set on it meanwhile pauses it there once released.
        let mut event = event;
        if self.entry.load(Ordering::Acquire) && self.stop(position, &node).is_some() {
            self.wait_entry();
            if self.breaks.contains(position) {
                event = DebuggerEvent::Break;
            }
        }
        // An evaluation's first step is told as its start, not as the
        // breakpoint it may be at: a breakpoint there pauses it.
        if matches!(event, DebuggerEvent::Start)
            && self.breaks.contains(position)
            && self.stop(position, &node).is_some()
        {
            event = DebuggerEvent::Break;
        }
        match event {
            DebuggerEvent::Break => {
                if let Some(stop) = self.stop(position, &node) {
                    self.pause(context, position, stop, "breakpoint");
                }
            }
            DebuggerEvent::Start if self.stepping.load(Ordering::Acquire) => {
                // Native code called into the program again.
                let mut state = self.state();
                if let Some(stepping) = state.stepping.as_mut() {
                    stepping.anywhere = true;
                }
                self.rouse(&state);
            }
            DebuggerEvent::End if self.stepping.load(Ordering::Acquire) => self.depart(context),
            // A step that pauses wherever the program goes ends in an
            // evaluation that wasn't stepping too: one native code started
            // before the step, or one that copies the state of a call that
            // wasn't stepping, which call back only once woken.
            DebuggerEvent::Step | DebuggerEvent::Wake if self.stepping.load(Ordering::Acquire) => {
                let woken = matches!(event, DebuggerEvent::Wake);
                if let Some(stop) = self.stop(position, &node) {
                    let reason = if self.breaks.contains(position) {
                        Some("breakpoint")
                    } else {
                        let depth = depth(context);
                        self.state()
                            .stepping
                            .as_ref()
                            .filter(|stepping| !woken || stepping.anywhere)
                            .filter(|stepping| ends(stepping, depth, position, &stop))
                            .map(|stepping| {
                                if stepping.step == Step::Pause {
                                    "pause"
                                } else {
                                    "step"
                                }
                            })
                    };
                    if let Some(reason) = reason {
                        self.pause(context, position, stop, reason);
                    }
                }
            }
            _ => {}
        }
        if self.stepping.load(Ordering::Acquire) {
            DebuggerCommand::StepInto
        } else {
            DebuggerCommand::Continue
        }
    }

    /// An evaluation ended where `context` is. When it is the one a step
    /// started in, the step went on into the native code that called it,
    /// where it can't stop: it pauses at the next statement the program
    /// runs, wherever that is, and its tool is answered now.
    fn depart(&self, context: &EvalContext) {
        let home = Home::of(context);
        let mut state = self.state();
        let Some(stepping) = state
            .stepping
            .as_mut()
            .filter(|stepping| stepping.home == Some(home))
        else {
            return;
        };
        stepping.home = None;
        stepping.anywhere = true;
        state.departures += 1;
        state.settle_steps();
        self.rouse(&state);
        drop(state);
        self.notify();
    }

    /// The statement a step is at, if it is one the program wrote.
    fn stop(&self, position: Position, node: &rawr_runtime::ast::ASTNode) -> Option<stops::Stop> {
        self.state().stops.as_ref()?.get(position, node).cloned()
    }

    /// Take the pause for this step, the state held: one program thread
    /// pauses at a time, and another waits on `changed` until the pause it
    /// found held ends. A host suspends the program's stack while it is
    /// paused, and runs its own events meanwhile, which may enter the
    /// program on another stack that can't wait, so a step that can't
    /// wait, or finds the pause held, doesn't pause (D1057.7).
    fn take_pause(&self) -> Option<MutexGuard<'_, State>> {
        let mut state = self.state();
        match &self.waits {
            Waits::Thread => {
                while state.holding {
                    state = self
                        .changed
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
            Waits::Host(host) if !host.can_wait() || state.holding => return None,
            Waits::Host(_) => {}
        }
        state.holding = true;
        Some(state)
    }

    /// Hold the program at `stop` until a tool resumes it, answering reads
    /// meanwhile.
    fn pause(
        &self,
        context: &mut EvalContext,
        position: Position,
        stop: stops::Stop,
        reason: &str,
    ) {
        let function = self.frame_name(context, 0, position);
        let Some(mut state) = self.take_pause() else {
            return;
        };
        // Ends the hold however the pause ends, an unwind too.
        let _holding = Holding(self);
        state.pauses += 1;
        // The pause's count goes with it into its event and every answer
        // that names it, so a shell orders an answer against the events
        // (D1097.4).
        let at = json!({
            "file": stop.file,
            "line": stop.line,
            "function": function,
            "reason": reason,
            "pauses": state.pauses,
        });
        state.stepping = None;
        self.stepping.store(false, Ordering::Release);
        self.rouse(&state);
        let mut event = at.clone();
        event["event"] = json!("paused");
        state.emit(&event);
        state.paused = Some(at.clone());
        state.last = at;
        state.resume = None;
        state.settle_steps();
        for held in state.held.drain(..) {
            held.fire();
        }
        self.notify();
        let mut gave_up = None;
        let resume = loop {
            if let Some(resume) = state.resume.take() {
                break resume;
            }
            if !state.pending.is_empty() {
                let pending = std::mem::take(&mut state.pending);
                self.rouse(&state);
                let paused = state.paused.clone();
                let pauses = state.pauses;
                let placed = state.placed.clone();
                drop(state);
                ANSWERING.set(true);
                for request in pending {
                    let answer = if request.asked.is_some_and(|asked| asked != pauses) {
                        request.retired()
                    } else if let Some(code) = &request.code {
                        self.evaluated(context, &request, code, position, placed.as_deref())
                    } else if let Some(ask) = &request.hover {
                        self.hovered(context, &request, ask, position, placed.as_deref())
                    } else if self.matches(context, &request, position, placed.as_deref()) {
                        self.read_at(context, &request, position, placed.as_deref())
                    } else {
                        json!({
                            "reached": false,
                            "paused": paused,
                            "depth": depth_of(context),
                        })
                    };
                    request.reply.send(answer);
                }
                ANSWERING.set(false);
                state = self.state();
                continue;
            }
            match self.park(state) {
                Ok(parked) => state = parked,
                // The host couldn't suspend the program: it goes on.
                Err((parked, reason)) => {
                    state = parked;
                    gave_up = Some(reason);
                    break Resume::Continue;
                }
            }
        };
        state.paused = None;
        // A host that couldn't suspend the program ends the pause without
        // a resume: its requests are retired here.
        state.retire();
        self.rouse(&state);
        let pauses = state.pauses;
        state.emit(&match gave_up {
            Some(reason) => json!({ "event": "resumed", "pauses": pauses, "error": reason }),
            None => json!({ "event": "resumed", "pauses": pauses }),
        });
        if let Resume::Step(step) = resume {
            state.stepping = Some(Stepping {
                step,
                depth: depth(context),
                position,
                file: stop.file,
                line: stop.line,
                anywhere: false,
                home: Some(Home::of(context)),
            });
            self.stepping.store(true, Ordering::Release);
        }
        // The hold ends once the state is let go.
        drop(state);
    }

    /// At a step of the program: answer each waiting request this step
    /// matches.
    fn answer(&self, context: &mut EvalContext, position: Position) {
        if ANSWERING.replace(true) {
            return;
        }
        let mut matched = Vec::new();
        let placed = {
            let mut state = self.state();
            let placed = state.placed.clone();
            let pending = &mut state.pending;
            let mut index = 0;
            while index < pending.len() {
                // A request asked in a pause reads only that pause.
                if pending[index].asked.is_none()
                    && self.matches(context, &pending[index], position, placed.as_deref())
                {
                    matched.push(pending.swap_remove(index));
                } else {
                    index += 1;
                }
            }
            self.rouse(&state);
            placed
        };
        for request in matched {
            let answer = self.read_at(context, &request, position, placed.as_deref());
            request.reply.send(answer);
        }
        ANSWERING.set(false);
    }

    /// Whether `request` reads where `context` is, at `position` of the
    /// generation `placed` places: the program is as deep as its frame,
    /// which is in its file and has its binding.
    fn matches(
        &self,
        context: &EvalContext,
        request: &Request,
        position: Position,
        placed: Option<&Placed>,
    ) -> bool {
        // Code is evaluated, and a hover read, only where the program is
        // paused.
        request.code.is_none()
            && request.hover.is_none()
            && request.frame < depth_of(context)
            && request
                .name
                .as_deref()
                .is_none_or(|name| in_scope(context, request.frame, name))
            && request.file.as_deref().is_none_or(|file| {
                frame_line(context, request.frame, position, placed)
                    .is_some_and(|(at, _)| at == file)
            })
    }

    /// The name frame `frame`'s function runs under where `context` is, at
    /// `position`. A call entered before the debugger attached isn't on its
    /// call stack (D1075), and then the innermost frame's function is the
    /// one whose body holds `position`.
    fn frame_symbol(
        &self,
        context: &EvalContext,
        frame: usize,
        position: Position,
    ) -> Option<rawr_runtime::ImmutableString> {
        if let Some(symbol) = frame_symbol(context, frame) {
            return Some(symbol);
        }
        if frame > 0 {
            return None;
        }
        self.state()
            .stops
            .as_ref()?
            .function_at(position)
            .map(rawr_runtime::ImmutableString::from)
    }

    /// The function of frame `frame` where `context` is, at `position`, as
    /// Rust names it: a closure by the function it is written in
    /// (`Stops::function_name`).
    fn frame_name(
        &self,
        context: &EvalContext,
        frame: usize,
        position: Position,
    ) -> Option<String> {
        let symbol = self.frame_symbol(context, frame, position)?;
        let stops = self.state().stops.clone();
        Some(stops.map_or_else(
            || rawr_runtime::naming::function_display_name(&symbol).to_owned(),
            |stops| stops.function_name(&symbol),
        ))
    }

    /// The answer to `code`, evaluated in the request's frame where
    /// `context` is paused, at `position`, into the program of the
    /// generation `placed` places.
    fn evaluated(
        &self,
        context: &mut EvalContext,
        request: &Request,
        code: &str,
        position: Position,
        placed: Option<&Placed>,
    ) -> Value {
        let program = placed.and_then(|placed| placed.program.as_ref());
        match program {
            Some(program) => request.shape.add(evaluate::answer(
                context,
                program,
                request.frame,
                position,
                code,
            )),
            _ => {
                json!({ "error": "this run kept none of the program's files, which compiling code into it takes" })
            }
        }
    }

    /// The answer to `request`: the values of its frame where `context` is,
    /// at `position` of the generation `placed` places, and where each
    /// frame is.
    fn read_at(
        &self,
        context: &mut EvalContext,
        request: &Request,
        position: Position,
        placed: Option<&Placed>,
    ) -> Value {
        let frame = request.frame;
        let location = frame_line(context, frame, position, placed);
        let frames: Vec<Value> = (0..depth_of(context))
            .map(|index| {
                let at = frame_line(context, index, position, placed);
                json!({
                    "function": self.frame_name(context, index, position),
                    "file": at.as_ref().map(|(file, _)| file),
                    "line": at.as_ref().map(|(_, line)| line),
                })
            })
            .collect();
        let function = self.frame_name(context, frame, position);
        let symbol = self.frame_symbol(context, frame, position);
        let stops = self.state().stops.clone();
        let declaring = symbol.map(|symbol| match &stops {
            Some(stops) => rawr_runtime::ImmutableString::from(stops.declaring(&symbol)),
            None => symbol,
        });
        let line = location.as_ref().map_or(0, |(_, line)| *line);
        let read = read(
            context,
            declaring.as_ref(),
            frame,
            line,
            request.name.as_deref(),
        );
        let (found, unread) = match read {
            Some(Ok(found)) => (found, None),
            Some(Err(why)) => (Vec::new(), Some(why)),
            None => (Vec::new(), None),
        };
        json!({
            "reached": true,
            "frame": frame,
            "file": location.as_ref().map(|(file, _)| file),
            "line": location.as_ref().map(|(_, line)| line),
            "function": function,
            "bindings": found
                .iter()
                .map(|binding| binding.to_json(request.shape))
                .collect::<Vec<_>>(),
            "unread": unread,
            "frames": frames,
        })
    }
}

/// A program thread's hold on the pause: it ends when dropped, waking a
/// thread waiting to take the pause.
struct Holding<'s>(&'s Shared);

impl Drop for Holding<'_> {
    fn drop(&mut self) {
        self.0.state().holding = false;
        self.0.notify();
    }
}

/// The file and line frame `frame` is at where `context` is, at
/// `position` of the generation `placed` places.
fn frame_line(
    context: &EvalContext,
    frame: usize,
    position: Position,
    placed: Option<&Placed>,
) -> Option<(String, usize)> {
    locate(placed, frame_position(context, frame, position)?)
}

impl State {
    /// Tell `event` where [`EVENTS`] says. It takes the state, so events
    /// go out one at a time in the order the state changed.
    fn emit(&self, event: &Value) {
        if let Some(told) = &self.told {
            told.emit(event);
        }
    }
}

impl Told {
    /// Where `path` says to tell events: a session socket, told at once
    /// that this program's inspector listens on `socket`, or a file.
    #[cfg(unix)]
    fn open(path: std::path::PathBuf, socket: &std::path::Path) -> Option<Self> {
        use std::io::Write as _;
        use std::os::unix::fs::FileTypeExt as _;

        let is_socket =
            std::fs::metadata(&path).is_ok_and(|metadata| metadata.file_type().is_socket());
        if !is_socket {
            return Some(Self::File(path));
        }
        let mut session = std::os::unix::net::UnixStream::connect(&path).ok()?;
        let serve = json!({ "jsonrpc": "2.0", "method": "serve", "params": { "socket": socket.to_string_lossy() } });
        writeln!(session, "{serve}").ok()?;
        Some(Self::Session(session))
    }

    fn emit(&self, event: &Value) {
        use std::io::Write as _;
        match self {
            #[cfg(unix)]
            Self::Session(session) => {
                let told = json!({ "jsonrpc": "2.0", "method": "emit", "params": event });
                let mut session = session;
                let _ = writeln!(session, "{told}");
            }
            Self::Host(tell) => tell(event),
            Self::File(path) => {
                if let Ok(mut file) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                {
                    let _ = file.write_all(format!("{event}\n").as_bytes());
                }
            }
        }
    }
}

/// The breakpoints as [`BREAKPOINTS`] keeps them: `{"revision",
/// "breakpoints"}`.
fn told(state: &State) -> Value {
    let specs: Vec<Value> = state.points.iter().map(stops::Point::to_json).collect();
    json!({ "revision": state.revision, "breakpoints": specs })
}

/// The lines a breakpoint pauses on.
fn lines(state: &State, point: &stops::Point) -> Vec<Value> {
    let Some(stops) = &state.stops else {
        return Vec::new();
    };
    let mut lines: Vec<Value> = point
        .at
        .iter()
        .filter_map(|position| stops.located(*position))
        .map(|(file, line)| json!({ "file": file, "line": line }))
        .collect();
    lines.dedup();
    lines
}

/// Whether `stepping` ends at a statement at `depth` and `position`.
fn ends(stepping: &Stepping, depth: usize, position: Position, stop: &stops::Stop) -> bool {
    if stepping.anywhere {
        return true;
    }
    // Another line, or this one again as a loop runs it.
    let moved =
        stop.file != stepping.file || stop.line != stepping.line || position <= stepping.position;
    match stepping.step {
        Step::Into => depth != stepping.depth || moved,
        Step::Over => depth < stepping.depth || depth == stepping.depth && moved,
        Step::Out => depth < stepping.depth,
        Step::Pause => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{depth_of, frame_function, frame_symbol, read, short_type_name, undebuggable};
    use rawr_runtime::Dynamic;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// What `look` saw at each step of `source`'s function `function`,
    /// with a debugger registered before it compiled.
    fn at_steps(
        source: &str,
        function: &'static str,
        look: impl Fn(&mut rawr_runtime::EvalContext) -> String + Send + Sync + 'static,
    ) -> Vec<String> {
        let mut engine = rawr_runtime::Engine::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seeing = Arc::clone(&seen);
        let looking = AtomicBool::new(false);
        #[allow(deprecated)]
        engine.register_debugger(
            |_, mut debugger| {
                debugger.set_status(rawr_runtime::eval::DebuggerStatus::STEP);
                debugger
            },
            move |mut context, event, _, _, _| {
                // The `Debug` code a read runs steps too.
                if matches!(event, rawr_runtime::debugger::DebuggerEvent::Step)
                    && super::function(&context).is_some_and(|name| name.ends_with(function))
                    && !looking.swap(true, Ordering::AcqRel)
                {
                    let saw = look(&mut context);
                    seeing.lock().unwrap().push(saw);
                    looking.store(false, Ordering::Release);
                }
                Ok(rawr_runtime::debugger::DebuggerCommand::StepInto)
            },
        );
        crate::package::Compiler::new(&engine)
            .eval::<i64>(source)
            .unwrap_or_else(|error| panic!("{error}"));
        seen.lock().unwrap().clone()
    }

    fn shown(context: &mut rawr_runtime::EvalContext, frame: usize) -> String {
        let function = frame_symbol(context, frame);
        read(context, function.as_ref(), frame, 0, None).map_or_else(
            || "none".to_owned(),
            |found| {
                let found = match found {
                    Ok(found) => found,
                    Err(why) => return format!("unread <{why}>"),
                };
                found
                    .iter()
                    .map(|binding| {
                        format!(
                            "{}={}",
                            binding.name,
                            binding
                                .value
                                .clone()
                                .unwrap_or_else(|error| format!("<{error}>"))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            },
        )
    }

    #[test]
    fn a_mut_parameter_and_self_read_under_the_names_the_program_gave_them() {
        let seen = at_steps(
            "fn tick(count: &mut u64, step: u64) { *count += step; }\n\
             pub fn run() -> i64 { let mut n: u64 = 3; tick(&mut n, 2); n as i64 }\n\
             run()",
            "tick",
            |context| shown(context, 0),
        );
        assert!(seen.iter().any(|saw| saw == "count=3 step=2"), "{seen:?}");
        let seen = at_steps(
            "struct Counter { count: i64 }\n\
             impl Counter { fn bump(&mut self, by: i64) { self.count += by; } }\n\
             pub fn run() -> i64 { let mut c = Counter { count: 1 }; c.bump(4); c.count }\n\
             run()",
            "bump",
            |context| shown(context, 0),
        );
        assert!(
            seen.iter()
                .any(|saw| saw == "self=Counter { count: 1 } by=4"),
            "{seen:?}"
        );
    }

    #[test]
    fn each_caller_frame_reads_its_own_bindings_while_its_call_runs() {
        let seen = at_steps(
            "fn inner(x: i64) -> i64 { x * 2 }\n\
             fn outer(a: i64) -> i64 { let b = a + 1; inner(b) }\n\
             pub fn run() -> i64 { let n = 5; let m = outer(n); m }\n\
             run()",
            "inner",
            |context| {
                let frames = (0..=depth_of(context))
                    .map(|frame| {
                        format!(
                            "{}: {}",
                            frame_function(context, frame).unwrap_or_default(),
                            shown(context, frame)
                        )
                    })
                    .collect::<Vec<_>>();
                frames.join(" | ")
            },
        );
        assert!(
            seen.iter()
                .any(|saw| saw
                    == "main::inner: x=6 | main::outer: a=5 b=6 | main::run: n=5 | : none"),
            "{seen:?}"
        );
    }

    /// Each frame's function and bindings where `context` is.
    fn every_frame(context: &mut rawr_runtime::EvalContext) -> String {
        (0..depth_of(context))
            .map(|frame| {
                format!(
                    "{}: {}",
                    frame_function(context, frame).unwrap_or_default(),
                    shown(context, frame)
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn a_caller_binding_a_running_call_holds_reads_as_borrowed() {
        let seen = at_steps(
            "struct Counter { count: i64 }\n\
             impl Counter { fn bump(&mut self, by: i64) { self.count += by; } }\n\
             pub fn run() -> i64 { let k = 7; let mut c = Counter { count: 1 }; c.bump(4); c.count + k }\n\
             run()",
            "bump",
            every_frame,
        );
        // A method's frame is named by its path, as Rust names it (#573).
        assert!(
            seen.iter().any(|saw| saw
                == "main::Counter::bump: self=Counter { count: 1 } by=4 | main::run: k=7 \
                    c=<`c` is borrowed by the call to `main::Counter::bump`>"),
            "{seen:?}"
        );
        let seen = at_steps(
            "fn tick(count: &mut u64, step: u64) { *count += step; }\n\
             pub fn run() -> i64 { let k = 7; let mut n: u64 = 3; tick(&mut n, 2); n as i64 + k }\n\
             run()",
            "tick",
            every_frame,
        );
        assert!(
            seen.iter().any(|saw| saw
                == "main::tick: count=3 step=2 | main::run: k=7 n=<`n` is borrowed by the call \
                    to `main::tick`>"),
            "{seen:?}"
        );
    }

    #[test]
    fn bindings_print_by_their_declared_type() {
        let seen = at_steps(
            "fn look(p: (i64, bool), o: std::cmp::Ordering) -> i64 {\n\
                 let pair = (1, \"a\");\n\
                 let ord = 3.cmp(&4);\n\
                 let big: u64 = u64::MAX;\n\
                 let half: f32 = 0.1;\n\
                 let pairs = vec![(1, 2)];\n\
                 let maybe = Some(ord);\n\
                 p.0\n\
             }\n\
             pub fn run() -> i64 { look((7, true), std::cmp::Ordering::Greater) }\n\
             run()",
            "look",
            |context| shown(context, 0),
        );
        assert!(
            seen.iter().any(|saw| saw
                == "p=(7, true) o=Greater pair=(1, \"a\") ord=Less big=18446744073709551615 \
                    half=0.1 pairs=[(1, 2)] maybe=Some(Less)"),
            "{seen:?}"
        );
    }

    /// A program whose std containers hold its own derived struct.
    const PLAYERS: &str = "use std::collections::{BTreeMap, HashMap};\n\
         #[derive(Debug, Clone)]\n\
         struct Player { score: u32, level: u8, tags: Vec<&'static str> }\n\
         fn look() -> i64 {\n\
             let mut players: HashMap<&str, Player> = HashMap::new();\n\
             players.insert(\"ann\", Player { score: 3, level: 1, tags: vec![\"new\"] });\n\
             let mut ranks: BTreeMap<u8, Player> = BTreeMap::new();\n\
             ranks.insert(2, Player { score: 4, level: 2, tags: vec![] });\n\
             ranks.insert(1, Player { score: 9, level: 5, tags: vec![\"top\"] });\n\
             let list = vec![Player { score: 5, level: 3, tags: vec![\"a\"] }];\n\
             println!(\"{players:?} {ranks:?} {list:?}\");\n\
             0\n\
         }\n\
         pub fn run() -> i64 { look() }\n\
         run()";

    #[test]
    fn a_container_of_program_structs_reads_as_its_debug_prints_it() {
        let printed = Arc::new(Mutex::new(String::new()));
        let printing = Arc::clone(&printed);
        let mut engine = rawr_runtime::Engine::new();
        engine.on_output(move |_, text| printing.lock().unwrap().push_str(text));
        crate::package::Compiler::new(&engine)
            .eval::<i64>(PLAYERS)
            .unwrap_or_else(|error| panic!("{error}"));
        let players = "{\"ann\": Player { score: 3, level: 1, tags: [\"new\"] }}";
        let ranks = "{1: Player { score: 9, level: 5, tags: [\"top\"] }, \
                     2: Player { score: 4, level: 2, tags: [] }}";
        let list = "[Player { score: 5, level: 3, tags: [\"a\"] }]";
        assert_eq!(
            *printed.lock().unwrap(),
            format!("{players} {ranks} {list}\n")
        );
        let seen = at_steps(PLAYERS, "look", |context| shown(context, 0));
        assert_eq!(
            seen.last().map(String::as_str),
            Some(format!("players={players} ranks={ranks} list={list}").as_str())
        );
    }

    #[test]
    fn a_map_of_program_structs_reads_as_one_child_per_key_with_its_fields() {
        let seen = at_steps(PLAYERS, "look", |context| {
            let function = frame_symbol(context, 0);
            let found = read(context, function.as_ref(), 0, 0, Some("ranks")).and_then(Result::ok);
            found
                .as_deref()
                .and_then(<[super::Binding]>::first)
                .map(|ranks| ranks.to_json(super::Shape::Parts).to_string())
                .unwrap_or_default()
        });
        let player = |score: u32, level: u8, tag: Option<&str>| {
            let tags = match tag {
                Some(tag) => serde_json::json!({
                    "name": "tags",
                    "value": format!("[{tag:?}]"),
                    "children": [{ "name": "[0]", "value": format!("{tag:?}") }],
                }),
                None => serde_json::json!({ "name": "tags", "value": "[]", "children": [] }),
            };
            serde_json::json!([
                { "name": "score", "value": score.to_string() },
                { "name": "level", "value": level.to_string() },
                tags,
            ])
        };
        let ranks = serde_json::json!({
            "name": "ranks",
            "value": "{1: Player { score: 9, level: 5, tags: [\"top\"] }, \
                      2: Player { score: 4, level: 2, tags: [] }}",
            "children": [
                {
                    "name": "1",
                    "value": "Player { score: 9, level: 5, tags: [\"top\"] }",
                    "children": player(9, 5, Some("top")),
                },
                {
                    "name": "2",
                    "value": "Player { score: 4, level: 2, tags: [] }",
                    "children": player(4, 2, None),
                },
            ],
        });
        assert_eq!(seen.last(), Some(&ranks.to_string()));
    }

    #[test]
    fn a_receiver_reads_at_every_step_of_an_expression_on_it() {
        let seen = at_steps(
            "struct Counter { count: i64, items: Vec<i64> }\n\
             impl Counter {\n\
                 fn bump(&mut self, by: i64) -> i64 {\n\
                     self.count += by; self.items[0] += 1; let first = &self.items[0]; *first\n\
                 }\n\
             }\n\
             pub fn run() -> i64 { let mut c = Counter { count: 1, items: vec![7] }; c.bump(4) }\n\
             run()",
            "bump",
            |context| shown(context, 0),
        );
        // Every step reads `self`, the ones further into it too (#2256).
        assert!(
            seen.iter().all(|saw| saw.starts_with("self=Counter {")),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|saw| saw == "self=Counter { count: 5, items: [7] } by=4"),
            "{seen:?}"
        );
    }

    #[test]
    fn a_frame_lists_its_parameters_and_never_a_binding_the_compiler_made() {
        let seen = at_steps(
            "#[derive(Debug)] struct P { v: Vec<i64> }\n\
             impl std::ops::Add for P {\n\
                 type Output = P;\n\
                 fn add(self, o: P) -> P { P { v: vec![self.v[0] + o.v[0]] } }\n\
             }\n\
             pub fn run() -> i64 { (P { v: vec![1] } + P { v: vec![2] }).v[0] }\n\
             run()",
            "add",
            |context| shown(context, 0),
        );
        // Every step lists the parameters, the ones inside a chain on a
        // local too, and never the index the compiler binds (#2257).
        assert!(!seen.is_empty());
        assert!(
            seen.iter()
                .all(|saw| saw == "self=P { v: [1] } o=P { v: [2] }"),
            "{seen:?}"
        );
    }

    #[test]
    fn a_caller_frame_reads_its_receiver_under_a_chain_on_a_value() {
        let seen = at_steps(
            "struct C { k: i64 }\n\
             impl C {\n\
                 fn get(&self) -> i64 { self.k }\n\
                 fn g(&self) -> i64 { let z = 1; C { k: self.k + z }.get() }\n\
             }\n\
             pub fn run() -> i64 { let c = C { k: 2 }; c.g() }\n\
             run()",
            "get",
            every_frame,
        );
        assert!(
            seen.iter().any(|saw| saw
                == "main::C::get: self=C { k: 3 } | main::C::g: self=C { k: 2 } z=1 | main::run: \
                    c=<`c` is borrowed by the call to `main::C::g`>"),
            "{seen:?}"
        );
    }

    #[test]
    fn frames_the_compiler_wrote_are_left_out() {
        let seen = at_steps(
            "struct D { n: i64 }\n\
             impl Drop for D { fn drop(&mut self) { let m = self.n; } }\n\
             pub fn run() -> i64 { let k = 1; { let d = D { n: 9 }; } k }\n\
             run()",
            "drop",
            every_frame,
        );
        assert!(
            seen.iter()
                .any(|saw| saw
                    == "main::D::Drop::drop: self=D { n: 9 } | main::run: k=1 d=D { n: 9 }"),
            "{seen:?}"
        );
    }

    /// A crate value a test host keeps where a native call holds it.
    #[derive(Clone)]
    struct HeldHandle;

    #[test]
    fn a_crate_value_a_native_call_holds_says_why_it_cant_be_read() {
        rawr_runtime::debugger::name_undebuggable_with(|value| {
            value
                .read_lock::<HeldHandle>()
                .map(|_| super::Unreadable::Held)
        });
        let held = Dynamic::from_array(vec![Dynamic::from(1_i64), Dynamic::from(HeldHandle)]);
        assert_eq!(
            undebuggable(&held).map(super::reason),
            Some(
                "the program's crate values can't be read at this step: a native call it runs \
                 inside holds them"
                    .to_owned()
            )
        );
        assert_eq!(undebuggable(&Dynamic::from(1_i64)), None);
    }

    /// A value whose copies are counted.
    struct Counted;

    static COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    impl Clone for Counted {
        fn clone(&self) -> Self {
            COPIES.fetch_add(1, Ordering::Relaxed);
            Self
        }
    }

    #[test]
    fn a_native_call_frame_copies_no_argument() {
        let copies = |debugged: bool| {
            let mut engine = rawr_runtime::Engine::new();
            engine
                .register_type_with_name::<Counted>("Counted")
                .register_fn("counted", || Counted)
                .register_fn("touch", |_: Counted| ());
            if debugged {
                #[allow(deprecated)]
                engine.register_debugger(
                    |_, debugger| debugger,
                    |_, _, _, _, _| Ok(rawr_runtime::debugger::DebuggerCommand::Continue),
                );
            }
            let before = COPIES.load(Ordering::Relaxed);
            crate::package::Compiler::new(&engine)
                .run("pub fn run() { let c = counted(); touch(c); touch(counted()); } run()")
                .unwrap_or_else(|error| panic!("{error}"));
            COPIES.load(Ordering::Relaxed) - before
        };
        assert_eq!(copies(true), copies(false));
    }

    #[derive(Clone)]
    struct Opaque;

    #[test]
    fn a_crate_value_without_debug_is_named_inside_what_holds_it() {
        let named = |value: &Dynamic| match undebuggable(value) {
            Some(super::Unreadable::NoDebug(name)) => Some(short_type_name(name)),
            _ => None,
        };
        assert_eq!(named(&Dynamic::from(Opaque)), Some("Opaque".to_owned()));
        let held = Dynamic::from_array(vec![Dynamic::from(1_i64), Dynamic::from(Opaque)]);
        assert_eq!(named(&held), Some("Opaque".to_owned()));
        let some = rawr_runtime::option::some(Dynamic::from(Opaque));
        assert_eq!(named(&some), Some("Opaque".to_owned()));
        assert_eq!(named(&Dynamic::from(1_u8)), None);
        assert_eq!(named(&rawr_runtime::option::none()), None);
    }

    /// One request on the inspector at `socket`, and its answer.
    #[cfg(unix)]
    fn ask(socket: &std::path::Path, request: &serde_json::Value) -> serde_json::Value {
        use std::io::{BufRead as _, Write as _};
        let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
        writeln!(stream, "{request}").unwrap();
        let mut line = String::new();
        std::io::BufReader::new(stream)
            .read_line(&mut line)
            .unwrap();
        serde_json::from_str(&line).unwrap_or(serde_json::Value::Null)
    }

    /// A program whose `update` and `view` native code calls, and whose
    /// `spin` runs while `going()` says so.
    const CALLED: &str = "struct Counter { value: i64 }\n\
        fn update(counter: &mut Counter, message: i64) {\n\
        \x20   match message {\n\
        \x20       0 => counter.value += 1,\n\
        \x20       _ => counter.value -= 1,\n\
        \x20   }\n\
        }\n\
        fn view(counter: &Counter) -> i64 {\n\
        \x20   vec![counter.value, 1]\n\
        \x20       .iter()\n\
        \x20       .sum::<i64>()\n\
        }\n\
        fn spin() -> i64 {\n\
        \x20   let mut turns = 0;\n\
        \x20   while going() {\n\
        \x20       turns += 1;\n\
        \x20   }\n\
        \x20   turns\n\
        }\n\
        fn make() -> Counter { Counter { value: 0 } }\n";

    /// [`CALLED`] compiled on an engine its inspector answers for, on a
    /// socket of its own; `going()` reads `going`.
    #[cfg(unix)]
    struct Called {
        directory: std::path::PathBuf,
        socket: std::path::PathBuf,
        _inspector: super::Inspector,
        engine: rawr_runtime::Engine,
        ast: rawr_runtime::AST,
    }

    #[cfg(unix)]
    impl Called {
        fn new(name: &str, going: &Arc<AtomicBool>) -> Self {
            let directory =
                std::env::temp_dir().join(format!("rawr-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&directory).unwrap();
            let socket = directory.join("s");
            let inspector = super::Inspector::bind(&socket).unwrap();
            let mut engine = rawr_runtime::Engine::new();
            let going = Arc::clone(going);
            engine.register_fn("going", move || going.load(Ordering::Acquire));
            inspector.attach(&mut engine);
            let ast = crate::package::Compiler::new(&engine)
                .compile(CALLED)
                .unwrap_or_else(|error| panic!("{error}"));
            inspector.locate_with(|position| Some(("main.rs".to_owned(), position.line()?)));
            inspector.compiled(&ast);
            let set = ask(
                &socket,
                &serde_json::json!({ "op": "break", "function": "update" }),
            );
            assert!(set.get("error").is_none(), "{set}");
            Self {
                directory,
                socket,
                _inspector: inspector,
                engine,
                ast,
            }
        }

        /// A counter, as native code holds one.
        fn make(&self) -> Dynamic {
            self.engine
                .call_fn::<Dynamic>(&mut rawr_runtime::Scope::new(), &self.ast, "make", ())
                .unwrap_or_else(|error| panic!("{error}"))
        }

        /// Call `update` as native code does: an evaluation of its own.
        fn update(&self, counter: &mut Dynamic) {
            self.engine
                .call_fn_with_options::<()>(
                    rawr_runtime::CallFnOptions::new().bind_this_ptr(counter),
                    &mut rawr_runtime::Scope::new(),
                    &self.ast,
                    "update",
                    (0_i64,),
                )
                .unwrap_or_else(|error| panic!("{error}"));
        }

        fn view(&self, counter: &Dynamic) {
            let _ = self
                .engine
                .call_fn::<i64>(
                    &mut rawr_runtime::Scope::new(),
                    &self.ast,
                    "view",
                    (counter.clone(),),
                )
                .unwrap_or_else(|error| panic!("{error}"));
        }
    }

    #[cfg(unix)]
    impl Drop for Called {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    /// What a tool sees stepping over from the breakpoint in `update` at
    /// `socket` until a step goes on into native code: each step's answer,
    /// then where the program pauses next, read by a name it never binds,
    /// which only a pause answers.
    #[cfg(unix)]
    fn step_out_of_update(socket: &std::path::Path) -> (Vec<serde_json::Value>, serde_json::Value) {
        use serde_json::json;
        /// Lets a program the tool left paused go on when one of its checks
        /// fails, so the native code that called it ends too.
        struct Release<'a>(&'a std::path::Path);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    let _ = ask(self.0, &json!({ "op": "clear" }));
                    let _ = ask(self.0, &json!({ "op": "continue" }));
                }
            }
        }
        let _release = Release(socket);
        let paused = ask(socket, &json!({ "name": "nothing" }));
        assert_eq!(paused["paused"]["function"], "update", "{paused}");
        let cleared = ask(socket, &json!({ "op": "clear" }));
        assert_eq!(cleared["cleared"], 1, "{cleared}");
        let mut steps = Vec::new();
        while steps
            .last()
            .is_none_or(|step: &serde_json::Value| step["native"] != true)
        {
            let step = ask(socket, &json!({ "op": "step", "kind": "over" }));
            assert!(steps.len() < 4, "{steps:?} then {step}");
            steps.push(step);
        }
        let next = ask(socket, &json!({ "name": "nothing" }));
        let continued = ask(socket, &json!({ "op": "continue" }));
        assert!(continued["paused"].is_null(), "{continued}");
        (steps, next)
    }

    #[cfg(unix)]
    #[test]
    fn a_step_out_of_a_call_from_native_code_is_answered_and_pauses_at_the_next_call() {
        let going = Arc::new(AtomicBool::new(true));
        let called = Called::new("step-next", &going);
        let mut counter = called.make();
        let socket = called.socket.clone();
        let tool = std::thread::spawn(move || step_out_of_update(&socket));
        while !tool.is_finished() {
            called.update(&mut counter);
            called.view(&counter);
        }
        let (steps, next) = tool.join().unwrap();
        let (last, within) = steps.split_last().unwrap();
        assert_eq!(*last, serde_json::json!({ "paused": null, "native": true }));
        assert!(
            within
                .iter()
                .all(|step| step["paused"]["function"] == "update"),
            "{steps:?}"
        );
        assert_eq!(next["paused"]["function"], "view", "{next}");
        assert_eq!(next["paused"]["reason"], "step", "{next}");
    }

    #[cfg(unix)]
    #[test]
    fn a_step_out_of_a_call_from_native_code_pauses_in_an_evaluation_already_running() {
        let going = Arc::new(AtomicBool::new(true));
        let called = Called::new("step-running", &going);
        let mut counter = called.make();
        let socket = called.socket.clone();
        std::thread::scope(|scope| {
            let (engine, ast) = (&called.engine, &called.ast);
            // Started before the step, it calls back only once woken.
            let spinning = scope.spawn(move || {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), ast, "spin", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            let tool = scope.spawn(move || step_out_of_update(&socket));
            // Native code calls the program once, then waits.
            called.update(&mut counter);
            let seen = tool.join();
            going.store(false, Ordering::Release);
            assert!(spinning.join().unwrap() > 0);
            let (steps, next) = seen.unwrap();
            assert_eq!(steps.last().unwrap()["native"], true, "{steps:?}");
            assert_eq!(next["paused"]["function"], "spin", "{next}");
            assert_eq!(next["paused"]["reason"], "step", "{next}");
        });
    }

    /// `outer` counts while `going()` says so, called from `run`.
    const RUNNING: &str = "fn outer() -> i64 {\n\
        \x20   let mut count = 0;\n\
        \x20   while going() {\n\
        \x20       count += 1;\n\
        \x20   }\n\
        \x20   count\n\
        }\n\
        pub fn run() -> i64 {\n\
        \x20   let counted = outer();\n\
        \x20   counted\n\
        }\n";

    /// An engine already running a program takes the debugger at the
    /// first request that needs one (#2297): a read answers in a call
    /// entered before it, and a step out of that call ends where its
    /// caller goes on, though neither call is on the debugger's call stack.
    #[cfg(unix)]
    #[test]
    fn a_running_engine_takes_the_debugger_and_a_step_out_of_a_call_begun_before_ends() {
        use serde_json::json;
        let directory = std::env::temp_dir().join(format!("rawr-running-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let socket = directory.join("s");
        let inspector = super::Inspector::bind(&socket).unwrap();
        let going = Arc::new(AtomicBool::new(true));
        let mut engine = rawr_runtime::Engine::new();
        let reading = Arc::clone(&going);
        engine.register_fn("going", move || reading.load(Ordering::Acquire));
        inspector.prepare(&mut engine);
        let engine: &'static rawr_runtime::Engine = Box::leak(Box::new(engine));
        let ast: &'static rawr_runtime::AST = Box::leak(Box::new(
            crate::package::Compiler::new(engine)
                .compile(RUNNING)
                .unwrap_or_else(|error| panic!("{error}")),
        ));
        inspector.locate_with(|position| Some(("main.rs".to_owned(), position.line()?)));
        let registering = inspector.clone();
        inspector.register_on_request(move || {
            registering.compiled(ast);
            assert!(registering.attach_running(engine));
        });
        let running = std::thread::spawn(|| {
            engine
                .call_fn::<i64>(&mut rawr_runtime::Scope::new(), ast, "run", ())
                .unwrap_or_else(|error| panic!("{error}"))
        });
        let read = ask(&socket, &json!({ "name": "count" }));
        assert_eq!(read["reached"], true, "{read}");
        let counted: i64 = read["bindings"][0]["value"]
            .as_str()
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{read}"));
        let paused = ask(&socket, &json!({ "op": "pause" }));
        assert!(paused.get("error").is_none(), "{paused}");
        let at = ask(&socket, &json!({ "name": "nothing" }));
        let line = at["paused"]["line"]
            .as_u64()
            .unwrap_or_else(|| panic!("{at}"));
        assert!((3..=4).contains(&line), "{at}");
        going.store(false, Ordering::Release);
        let out = ask(&socket, &json!({ "op": "step", "kind": "out" }));
        assert_eq!(out["paused"]["line"], 10, "{out}");
        let continued = ask(&socket, &json!({ "op": "continue" }));
        assert!(continued["paused"].is_null(), "{continued}");
        // The program kept counting from where the read found it.
        assert!(running.join().unwrap() >= counted);
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// `main` keeps a map of its own struct while `going()` says so.
    const KEEPING: &str = "use std::collections::HashMap;\n\
        #[derive(Debug)]\n\
        struct Player { score: u32 }\n\
        fn main() {\n\
        \x20   let mut players: HashMap<&str, Player> = HashMap::new();\n\
        \x20   players.insert(\"ann\", Player { score: 3 });\n\
        \x20   let mut count = 0;\n\
        \x20   while going() {\n\
        \x20       count += 1;\n\
        \x20   }\n\
        \x20   players.insert(\"bo\", Player { score: count });\n\
        }\n";

    /// The read of `players` once `KEEPING`'s `main` is paused in its loop,
    /// its debugger attached before `main` is entered when `first`, and
    /// once `main` is in its loop when not.
    #[cfg(unix)]
    fn players_in_main(first: bool) -> serde_json::Value {
        use serde_json::json;
        let directory =
            std::env::temp_dir().join(format!("rawr-entered-{first}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let socket = directory.join("s");
        let inspector = super::Inspector::bind(&socket).unwrap();
        let going = Arc::new(AtomicBool::new(true));
        let mut engine = rawr_runtime::Engine::new();
        let reading = Arc::clone(&going);
        // `main` is in its loop once it asks.
        let (entered, looping) = std::sync::mpsc::sync_channel(1);
        engine.register_fn("going", move || {
            let _ = entered.try_send(());
            reading.load(Ordering::Acquire)
        });
        inspector.prepare(&mut engine);
        let engine: &'static rawr_runtime::Engine = Box::leak(Box::new(engine));
        let ast: &'static rawr_runtime::AST = Box::leak(Box::new(
            crate::package::Compiler::new(engine)
                .compile(KEEPING)
                .unwrap_or_else(|error| panic!("{error}")),
        ));
        inspector.locate_with(|position| Some(("main.rs".to_owned(), position.line()?)));
        let registering = inspector.clone();
        inspector.register_on_request(move || {
            registering.compiled(ast);
            assert!(registering.attach_running(engine));
        });
        if first {
            let cleared = ask(&socket, &json!({ "op": "clear" }));
            assert!(cleared.get("error").is_none(), "{cleared}");
        }
        // Native code calls `main` by its own name, as a runner does.
        let running = std::thread::spawn(|| {
            engine
                .call_fn::<rawr_runtime::Dynamic>(&mut rawr_runtime::Scope::new(), ast, "main", ())
                .unwrap_or_else(|error| panic!("{error}"))
        });
        looping.recv().unwrap();
        let paused = ask(&socket, &json!({ "op": "pause" }));
        assert!(paused.get("error").is_none(), "{paused}");
        let read = ask(&socket, &json!({ "name": "players", "children": true }));
        going.store(false, Ordering::Release);
        let continued = ask(&socket, &json!({ "op": "continue" }));
        assert!(continued["paused"].is_null(), "{continued}");
        let _ = running.join().unwrap();
        let _ = std::fs::remove_dir_all(&directory);
        read
    }

    /// A function entered before the debugger attached is named by where
    /// the program pauses in it, and its locals read by the types it
    /// declares them with, as when it attached first: a map as `{k: v}`,
    /// one child per key, not the sequence of pairs it runs as.
    #[cfg(unix)]
    #[test]
    fn a_function_entered_before_the_attach_is_named_and_reads_by_its_declared_types() {
        use serde_json::json;
        for first in [false, true] {
            let read = players_in_main(first);
            assert_eq!(read["function"], "main", "{read}");
            let frames = read["frames"]
                .as_array()
                .unwrap_or_else(|| panic!("{read}"));
            assert_eq!(frames.len(), 1, "{read}");
            assert_eq!(frames[0]["function"], "main", "{read}");
            assert_eq!(
                read["bindings"],
                json!([{
                    "name": "players",
                    "value": "{\"ann\": Player { score: 3 }}",
                    "children": [{
                        "name": "\"ann\"",
                        "value": "Player { score: 3 }",
                        "children": [{ "name": "score", "value": "3" }],
                    }],
                }]),
                "{read}"
            );
        }
    }

    /// A program held at its start runs nothing until released, and a
    /// breakpoint set on its first statement meanwhile pauses it there
    /// (#2274).
    #[cfg(unix)]
    #[test]
    fn a_held_program_pauses_at_a_breakpoint_set_on_its_first_statement() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let called = Called::new("hold-break", &going);
        called._inspector.hold();
        let socket = called.socket.clone();
        let tool = std::thread::spawn(move || {
            let set = ask(&socket, &json!({ "op": "break", "function": "make" }));
            assert!(set["paused"].is_null(), "{set}");
            let released = ask(&socket, &json!({ "op": "release" }));
            let paused = ask(&socket, &json!({ "name": "nothing" }));
            let continued = ask(&socket, &json!({ "op": "continue" }));
            (released, paused, continued)
        });
        let _ = called.make();
        let (released, paused, continued) = tool.join().unwrap();
        assert_eq!(released, json!({ "released": true }));
        assert_eq!(paused["paused"]["function"], "make", "{paused}");
        assert_eq!(paused["paused"]["reason"], "breakpoint", "{paused}");
        assert!(continued["paused"].is_null(), "{continued}");
    }

    /// Each change to the breakpoints is kept beside the socket with its
    /// revision, which the answer says too; a clear that takes none
    /// changes nothing, and a program started there again has them at the
    /// same revision (#2278).
    #[cfg(unix)]
    #[test]
    fn each_change_to_the_breakpoints_is_kept_with_its_revision() {
        use serde_json::{json, Value};
        let going = Arc::new(AtomicBool::new(true));
        let called = Called::new("kept", &going);
        let file = called.directory.join(super::BREAKPOINTS);
        let kept = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            kept(),
            json!({ "revision": 1, "breakpoints": [{ "function": "update", "id": 1 }] })
        );
        let set = ask(
            &called.socket,
            &json!({ "op": "break", "function": "view" }),
        );
        assert_eq!(set["revision"], 2, "{set}");
        assert_eq!(set["breakpoints"], kept()["breakpoints"], "{set}");
        let none = ask(
            &called.socket,
            &json!({ "op": "clear", "function": "spin" }),
        );
        assert_eq!(
            (&none["cleared"], &none["revision"]),
            (&json!(0), &json!(2))
        );
        assert_eq!(kept()["revision"], 2);
        let cleared = ask(
            &called.socket,
            &json!({ "op": "clear", "function": "update" }),
        );
        assert_eq!(cleared["revision"], 3, "{cleared}");
        assert_eq!(cleared["left"], json!([{ "function": "view", "id": 2 }]));
        assert_eq!(kept()["breakpoints"], cleared["left"]);
        let again = super::Inspector::bind(&called.directory.join("again")).unwrap();
        let state = again.0.state();
        assert_eq!((state.revision, state.points.len()), (3, 1));
    }

    /// A release before the program reaches its first statement lets it
    /// run without a pause; a second finds nothing held.
    #[cfg(unix)]
    #[test]
    fn a_program_released_before_it_starts_runs_without_a_pause() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let called = Called::new("hold-release", &going);
        called._inspector.hold();
        let released = ask(&called.socket, &json!({ "op": "release" }));
        assert_eq!(released, json!({ "released": true }));
        let _ = called.make();
        let again = ask(&called.socket, &json!({ "op": "release" }));
        assert_eq!(again, json!({ "released": false }));
    }

    /// A step that never pauses, out of a loop that runs on, is ended by a
    /// continue: both are answered, and the program runs on.
    #[cfg(unix)]
    #[test]
    fn a_continue_ends_a_step_that_never_pauses_and_answers_both() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let called = Called::new("step-ended", &going);
        let socket = called.socket.clone();
        let cleared = ask(&socket, &json!({ "op": "clear" }));
        assert_eq!(cleared["cleared"], 1, "{cleared}");
        let set = ask(&socket, &json!({ "op": "break", "function": "spin" }));
        assert!(set.get("error").is_none(), "{set}");
        std::thread::scope(|scope| {
            let (engine, ast) = (&called.engine, &called.ast);
            let spinning = scope.spawn(move || {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), ast, "spin", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            let paused = ask(&socket, &json!({ "name": "nothing" }));
            assert_eq!(paused["paused"]["function"], "spin", "{paused}");
            ask(&socket, &json!({ "op": "clear" }));
            // Out of `spin`, which native code called and whose loop runs
            // while `going()` says so: the step pauses nowhere.
            let stepping = {
                let socket = socket.clone();
                scope.spawn(move || ask(&socket, &json!({ "op": "step", "kind": "out" })))
            };
            // The step took the program on once no pause is left.
            while !ask(&socket, &json!({ "op": "clear", "line": 0 }))["paused"].is_null() {
                std::thread::yield_now();
            }
            let continued = ask(&socket, &json!({ "op": "continue" }));
            let stepped = stepping.join().unwrap();
            going.store(false, Ordering::Release);
            assert!(spinning.join().unwrap() > 0);
            assert_eq!(continued, json!({ "paused": null }));
            assert_eq!(stepped, json!({ "paused": null }));
            // Nothing is paused or stepping now: a continue says so.
            let again = ask(&socket, &json!({ "op": "continue" }));
            assert_eq!(again["error"], "not paused", "{again}");
        });
    }

    /// Native code's call into a program that started without a debugger,
    /// on the engine of the generation it runs.
    #[cfg(unix)]
    fn tick(engine: &rawr_runtime::Engine, ast: &rawr_runtime::AST, count: i64) -> i64 {
        engine
            .call_fn::<i64>(&mut rawr_runtime::Scope::new(), ast, "tick", (count,))
            .unwrap_or_else(|error| panic!("{error}"))
    }

    /// A program served its socket without a debugger. The first request
    /// asks it for one, which it registers at its next call from native
    /// code by compiling a generation on an engine attached to the
    /// inspector: the request reads the state native code kept.
    #[cfg(unix)]
    #[test]
    fn a_debugger_registered_at_the_next_call_reads_the_state_native_code_kept() {
        use serde_json::json;
        const TICK: &str = "fn tick(count: i64) -> i64 {\n\
            \x20   let next = count + 1;\n\
            \x20   next\n\
            }\n";
        let directory = std::env::temp_dir().join(format!("rawr-register-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let socket = directory.join("s");
        let inspector = super::Inspector::bind(&socket).unwrap();
        let (register, registered) = std::sync::mpsc::channel();
        inspector.register_on_request(move || {
            let _ = register.send(());
        });
        let compile = |inspector: Option<&super::Inspector>| {
            let mut engine = rawr_runtime::Engine::new();
            if let Some(inspector) = inspector {
                inspector.attach(&mut engine);
            }
            let ast = crate::package::Compiler::new(&engine)
                .compile(TICK)
                .unwrap_or_else(|error| panic!("{error}"));
            (engine, ast)
        };
        let (mut engine, mut ast) = compile(None);
        let mut count = 0;
        for _ in 0..5 {
            count = tick(&engine, &ast, count);
        }
        let asking = socket.clone();
        let tool = std::thread::spawn(move || ask(&asking, &json!({ "name": "count" })));
        while !tool.is_finished() {
            if registered.try_recv().is_ok() {
                (engine, ast) = compile(Some(&inspector));
                inspector.locate_with(|position| Some(("main.rs".to_owned(), position.line()?)));
                inspector.compiled(&ast);
            }
            count = tick(&engine, &ast, count);
        }
        let read = tool.join().unwrap();
        assert_eq!(read["reached"], true, "{read}");
        let value: i64 = read["bindings"][0]["value"]
            .as_str()
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{read}"));
        assert!(value >= 5, "{read}");
        // One request registered it, once.
        inspector.register_on_request(|| panic!("an attached inspector registers nothing"));
        let again = ask(&socket, &json!({ "op": "clear" }));
        assert!(again.get("error").is_none(), "{again}");
        assert!(registered.try_recv().is_err());
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A break set on a program that runs without a debugger registers the
    /// debugger with the engine that runs it before the break is answered
    /// (#2308), so the call native code makes at once after the answer
    /// pauses at the breakpoint (#2296).
    #[cfg(unix)]
    #[test]
    fn a_call_right_after_a_break_on_a_program_without_a_debugger_pauses() {
        use serde_json::json;
        const TICK: &str = "fn tick(count: i64) -> i64 {\n\
            \x20   let next = count + 1;\n\
            \x20   next\n\
            }\n";
        let directory = std::env::temp_dir().join(format!("rawr-break-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let socket = directory.join("s");
        let inspector = super::Inspector::bind(&socket).unwrap();
        let mut engine = rawr_runtime::Engine::new();
        inspector.prepare(&mut engine);
        let engine: &'static rawr_runtime::Engine = Box::leak(Box::new(engine));
        let ast: &'static rawr_runtime::AST = Box::leak(Box::new(
            crate::package::Compiler::new(engine)
                .compile(TICK)
                .unwrap_or_else(|error| panic!("{error}")),
        ));
        let registering = inspector.clone();
        inspector.register_on_request(move || {
            registering.locate_with(|position| Some(("main.rs".to_owned(), position.line()?)));
            registering.compiled(ast);
            assert!(registering.attach_running(engine));
        });
        let returned = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (call, calls) = std::sync::mpsc::channel::<()>();
            let (done, finished) = std::sync::mpsc::channel();
            let native = {
                let (inspector, returned) = (&inspector, &returned);
                scope.spawn(move || {
                    let mut count = 0;
                    for () in calls {
                        count = tick(engine, ast, count);
                        returned.store(true, Ordering::Release);
                        // A wait on `changed` looks at `returned` under
                        // this lock.
                        drop(inspector.0.state());
                        inspector.0.changed.notify_all();
                        done.send(count).unwrap();
                    }
                })
            };
            for _ in 0..3 {
                call.send(()).unwrap();
                finished.recv().unwrap();
            }
            returned.store(false, Ordering::Release);
            let set = ask(&socket, &json!({ "op": "break", "function": "tick" }));
            assert_eq!(set["compiled"], true, "{set}");
            call.send(()).unwrap();
            let paused = {
                let state = inspector.0.state();
                let state = inspector
                    .0
                    .changed
                    .wait_while(state, |state| {
                        state.paused.is_none() && !returned.load(Ordering::Acquire)
                    })
                    .unwrap();
                state.paused.clone()
            };
            assert_eq!(
                paused.as_ref().map(|paused| &paused["function"]),
                Some(&json!("tick")),
                "the call after the break's answer runs with the debugger"
            );
            ask(&socket, &json!({ "op": "clear" }));
            let continued = ask(&socket, &json!({ "op": "continue" }));
            assert_eq!(continued, json!({ "paused": null }));
            assert_eq!(finished.recv().unwrap(), 4);
            drop(call);
            native.join().unwrap();
        });
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A program with a `&mut` parameter and a receiver, written to a file
    /// of its own so a breakpoint can be set on its lines.
    const STEPPED: &str = "struct Counter { value: u64, history: Vec<u64> }\n\
        fn tick(counter: &mut Counter, step: u64) {\n\
        \x20   counter.value += step;\n\
        }\n\
        impl Counter {\n\
        \x20   fn update(&mut self, message: u64) {\n\
        \x20       match message {\n\
        \x20           0 => {\n\
        \x20               self.history.push(self.value);\n\
        \x20               self.value += 1;\n\
        \x20           }\n\
        \x20           _ => self.value -= 1,\n\
        \x20       }\n\
        \x20   }\n\
        }\n\
        pub fn run() -> u64 {\n\
        \x20   let mut c = Counter { value: 0, history: vec![] };\n\
        \x20   tick(&mut c, 2);\n\
        \x20   c.update(0);\n\
        \x20   c.value\n\
        }\n";

    /// Where [`STEPPED`]'s `run` pauses: at a breakpoint on `line`, then
    /// after each step of `steps`.
    #[cfg(unix)]
    fn stepped(name: &str, line: usize, steps: &[&str]) -> Vec<serde_json::Value> {
        stepped_in(STEPPED, name, line, steps)
    }

    /// Where `source`'s `run`, which gives 3, pauses: at a breakpoint on
    /// `line`, then after each step of `steps`.
    #[cfg(unix)]
    fn stepped_in(source: &str, name: &str, line: usize, steps: &[&str]) -> Vec<serde_json::Value> {
        use serde_json::json;
        let directory = std::env::temp_dir().join(format!("rawr-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("main.rs");
        std::fs::write(&file, source).unwrap();
        let socket = directory.join("s");
        let inspector = super::Inspector::bind(&socket).unwrap();
        let mut engine = rawr_runtime::Engine::new();
        inspector.attach(&mut engine);
        // Compiled as a runner compiles: its steps placed by the compiler's
        // positions, in the file written above.
        let executable = crate::package::Compiler::new(&engine)
            .compile_executable(source)
            .unwrap_or_else(|error| panic!("{error}"));
        let located = executable.located().unwrap();
        let (ast, _) = executable.into_ast_with_positions();
        let path = file.to_string_lossy().into_owned();
        let at = path.clone();
        inspector.locate_with(move |position| {
            located.line(position).map(|(_, line)| (at.clone(), line))
        });
        inspector.compiled(&ast);
        let set = ask(
            &socket,
            &json!({ "op": "break", "file": path, "line": line }),
        );
        assert!(set.get("error").is_none(), "{set}");
        let seen = std::thread::scope(|scope| {
            let running = scope.spawn(|| {
                engine
                    .call_fn::<u64>(&mut rawr_runtime::Scope::new(), &ast, "run", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            let mut seen = vec![ask(&socket, &json!({ "name": "nothing" }))["paused"].clone()];
            for kind in steps {
                seen.push(ask(&socket, &json!({ "op": "step", "kind": kind }))["paused"].clone());
            }
            ask(&socket, &json!({ "op": "clear" }));
            ask(&socket, &json!({ "op": "continue" }));
            assert_eq!(running.join().unwrap(), 3);
            seen
        });
        let _ = std::fs::remove_dir_all(&directory);
        seen
    }

    /// A compile that moves a breakpoint's line keeps the breakpoint's id,
    /// so a shell tells it moved, not cleared and set again (#2299).
    #[cfg(unix)]
    #[test]
    fn a_breakpoint_a_compile_moves_keeps_its_id() {
        use serde_json::{json, Value};
        let directory = std::env::temp_dir().join(format!("rawr-moved-id-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("main.rs");
        std::fs::write(&file, STEPPED).unwrap();
        let socket = directory.join("s");
        let inspector = super::Inspector::bind(&socket).unwrap();
        let mut engine = rawr_runtime::Engine::new();
        inspector.attach(&mut engine);
        let path = file.to_string_lossy().into_owned();
        let compile = |source: &str| {
            let executable = crate::package::Compiler::new(&engine)
                .compile_executable(source)
                .unwrap_or_else(|error| panic!("{error}"));
            let located = executable.located().unwrap();
            let (ast, _) = executable.into_ast_with_positions();
            let at = path.clone();
            inspector.locate_with(move |position| {
                located.line(position).map(|(_, line)| (at.clone(), line))
            });
            inspector.compiled(&ast);
        };
        compile(STEPPED);
        let set = ask(&socket, &json!({ "op": "break", "file": path, "line": 18 }));
        assert!(set["set"]["id"].is_u64(), "{set}");
        let moved = format!("\n{STEPPED}");
        std::fs::write(&file, &moved).unwrap();
        compile(&moved);
        let kept: Value =
            serde_json::from_slice(&std::fs::read(directory.join(super::BREAKPOINTS)).unwrap())
                .unwrap();
        assert_eq!(kept["breakpoints"][0]["line"], 19, "{kept}");
        assert_eq!(kept["breakpoints"][0]["id"], set["set"]["id"], "{kept}");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[cfg(unix)]
    #[test]
    fn a_step_into_a_function_with_a_mut_parameter_pauses_at_its_first_line() {
        let seen = stepped("step-into-mut", 18, &["into"]);
        assert_eq!(seen[0]["line"], 18, "{seen:?}");
        assert_eq!(seen[1]["line"], 3, "{seen:?}");
        assert_eq!(seen[1]["reason"], "step", "{seen:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_step_over_a_breakpoint_line_pauses_at_the_next_line() {
        let seen = stepped("step-over-break", 9, &["over", "over"]);
        assert_eq!(seen[0]["line"], 9, "{seen:?}");
        assert_eq!(seen[1]["line"], 10, "{seen:?}");
        assert_eq!(seen[1]["reason"], "step", "{seen:?}");
        // Out of the arm's block, whose value no statement wrote, to the
        // caller's next line.
        assert_eq!(seen[2]["line"], 20, "{seen:?}");
        // A step into the method from its caller passes its signature too.
        let seen = stepped("step-into-method", 19, &["into"]);
        assert_eq!(seen[1]["line"], 7, "{seen:?}");
    }

    /// Parameters the lowering binds again where the body starts: a `mut`
    /// binding of a `&mut`, a pattern that only one variant matches and a
    /// closure's pattern. A `&mut` of a local is stored back after a call.
    const REBOUND: &str = "struct Counter { value: u64 }\n\
        enum Wrapped { Only(u64) }\n\
        fn bump(counter: &mut Counter, mut by: &mut u64) {\n\
        \x20   counter.value += *by;\n\
        }\n\
        fn take(Wrapped::Only(step): Wrapped, counter: &mut Counter) {\n\
        \x20   counter.value += step;\n\
        }\n\
        pub fn run() -> u64 {\n\
        \x20   let mut c = Counter { value: 0 };\n\
        \x20   let mut one = 1;\n\
        \x20   bump(&mut c, &mut one);\n\
        \x20   take(Wrapped::Only(2), &mut c);\n\
        \x20   let f = |(a, b): (u64, u64)| {\n\
        \x20       let sum = a + b;\n\
        \x20       sum\n\
        \x20   };\n\
        \x20   c.value + f((0, 0))\n\
        }\n";

    #[cfg(unix)]
    #[test]
    fn a_step_into_a_function_that_binds_a_parameter_again_pauses_at_its_first_line() {
        let steps = ["into", "over", "into", "over", "over", "into"];
        let seen = stepped_in(REBOUND, "step-into-rebound", 12, &steps);
        assert_eq!(seen[0]["line"], 12, "{seen:?}");
        // `mut by: &mut u64` is `let mut by = ..;` at the parameter, which
        // the lowering wrote.
        assert_eq!(seen[1]["line"], 4, "{seen:?}");
        // Out of the call, past the stores of `&mut one` back into `one`.
        assert_eq!(seen[2]["line"], 13, "{seen:?}");
        // `Wrapped::Only(step)` is matched as a `let` at the parameter.
        assert_eq!(seen[3]["line"], 7, "{seen:?}");
        assert_eq!(seen[4]["line"], 14, "{seen:?}");
        assert_eq!(seen[5]["line"], 18, "{seen:?}");
        // `(a, b)` is bound from the closure's argument at its header.
        assert_eq!(seen[6]["line"], 15, "{seen:?}");
    }

    /// A host whose program runs on a thread of the test's: a wait blocks
    /// that thread until a wake, as a page's suspends `main`'s stack until
    /// its next request. `waits` says whether the step can wait at all.
    struct Suspending {
        waits: bool,
        woken: Mutex<bool>,
        changed: std::sync::Condvar,
    }

    impl Suspending {
        fn new(waits: bool) -> Arc<Self> {
            Arc::new(Self {
                waits,
                woken: Mutex::new(false),
                changed: std::sync::Condvar::new(),
            })
        }
    }

    impl super::Host for Arc<Suspending> {
        fn can_wait(&self) -> bool {
            self.waits
        }

        fn wait(&self) -> Result<(), String> {
            let woken = self.woken.lock().unwrap();
            let mut woken = self.changed.wait_while(woken, |woken| !*woken).unwrap();
            *woken = false;
            Ok(())
        }

        fn wake(&self) {
            *self.woken.lock().unwrap() = true;
            self.changed.notify_all();
        }
    }

    /// A program whose `run` loops while `going()` says so, each turn two
    /// calls deep in `inner`.
    const LOOPING: &str = "fn inner(depth: i64) -> i64 {\n\
        \x20   let deep = depth * 2;\n\
        \x20   deep\n\
        }\n\
        fn outer(turn: i64) -> i64 {\n\
        \x20   let total = inner(turn) + 1;\n\
        \x20   total\n\
        }\n\
        pub fn run() -> i64 {\n\
        \x20   let mut turn = 0;\n\
        \x20   while going() {\n\
        \x20       turn += 1;\n\
        \x20       outer(turn);\n\
        \x20   }\n\
        \x20   turn\n\
        }\n";

    /// [`LOOPING`] compiled on an engine a hosted inspector answers for,
    /// through `host`; what it tells goes to the receiver.
    fn hosted(
        host: impl super::Host + 'static,
        going: &Arc<AtomicBool>,
    ) -> (
        super::Inspector,
        rawr_runtime::Engine,
        rawr_runtime::AST,
        std::sync::mpsc::Receiver<serde_json::Value>,
    ) {
        let (told, events) = std::sync::mpsc::channel();
        let told = Mutex::new(told);
        let inspector = super::Inspector::hosted(host, move |event: &serde_json::Value| {
            let _ = told.lock().unwrap().send(event.clone());
        });
        let mut engine = rawr_runtime::Engine::new();
        let going = Arc::clone(going);
        engine.register_fn("going", move || going.load(Ordering::Acquire));
        inspector.attach(&mut engine);
        let executable = crate::package::Compiler::new(&engine)
            .compile_executable(LOOPING)
            .unwrap_or_else(|error| panic!("{error}"));
        let located = executable.located().unwrap();
        let (ast, _) = executable.into_ast_with_positions();
        inspector.locate_with(move |position| {
            located
                .line(position)
                .map(|(_, line)| ("main.rs".to_owned(), line))
        });
        inspector.compiled(&ast);
        (inspector, engine, ast, events)
    }

    /// Ends a [`LOOPING`] run once its test is done, a failed one too: its
    /// loop stops, and a pause it was left in goes on.
    struct Ending<'a>(&'a super::Inspector, &'a AtomicBool);

    impl Drop for Ending<'_> {
        fn drop(&mut self) {
            self.1.store(false, Ordering::Release);
            self.0.ask(&serde_json::json!({ "op": "clear" }), drop);
            self.0.ask(&serde_json::json!({ "op": "continue" }), drop);
        }
    }

    /// Ask `inspector` `request`: `ask` hands the answer over later, so the
    /// receiver waits for it.
    fn asked(
        inspector: &super::Inspector,
        request: &serde_json::Value,
    ) -> std::sync::mpsc::Receiver<serde_json::Value> {
        let (reply, answer) = std::sync::mpsc::channel();
        inspector.ask(request, move |value| {
            let _ = reply.send(value);
        });
        answer
    }

    /// A hosted pause waits through its host, two calls deep in a loop that
    /// runs on, and answers each request by its callback: a read, a step
    /// and a continue, each handed over without waiting (D1057.2).
    #[test]
    fn a_hosted_pause_waits_through_its_host_and_answers_by_callback() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let host = Suspending::new(true);
        let (inspector, engine, ast, events) = hosted(Arc::clone(&host), &going);
        let set = asked(&inspector, &json!({ "op": "break", "function": "inner" }))
            .recv()
            .unwrap();
        assert!(set.get("error").is_none(), "{set}");
        std::thread::scope(|scope| {
            let _ending = Ending(&inspector, &going);
            let running = scope.spawn(|| {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "run", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            // A name it never binds: only the pause answers it.
            let paused = asked(&inspector, &json!({ "name": "nothing" }))
                .recv()
                .unwrap();
            assert_eq!(paused["paused"]["function"], "main::inner", "{paused}");
            assert_eq!(paused["paused"]["line"], 2, "{paused}");
            assert_eq!(paused["depth"], 3, "{paused}");
            let told = events.recv().unwrap();
            assert_eq!(told["event"], "breakpoints", "{told}");
            let told = events.recv().unwrap();
            assert_eq!(told["event"], "paused", "{told}");
            // The caller's caller, while the pause waits.
            let read = asked(&inspector, &json!({ "frame": 2 })).recv().unwrap();
            assert_eq!(read["reached"], true, "{read}");
            let functions: Vec<&serde_json::Value> = read["frames"]
                .as_array()
                .unwrap()
                .iter()
                .map(|frame| &frame["function"])
                .collect();
            assert_eq!(functions, ["main::inner", "main::outer", "run"], "{read}");
            let turn = read["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|binding| binding["name"] == "turn");
            assert_eq!(turn.map(|turn| &turn["value"]), Some(&json!("1")), "{read}");
            let step = asked(&inspector, &json!({ "op": "step", "kind": "over" }))
                .recv()
                .unwrap();
            assert_eq!(step["paused"]["line"], 3, "{step}");
            let deep = asked(&inspector, &json!({ "name": "deep" }))
                .recv()
                .unwrap();
            assert_eq!(deep["bindings"][0]["value"], "2", "{deep}");
            asked(&inspector, &json!({ "op": "clear" })).recv().unwrap();
            let continued = asked(&inspector, &json!({ "op": "continue" }))
                .recv()
                .unwrap();
            assert_eq!(continued, json!({ "paused": null }));
            going.store(false, Ordering::Release);
            assert!(running.join().unwrap() >= 1);
        });
        let told: Vec<serde_json::Value> = events
            .try_iter()
            .map(|event| event["event"].clone())
            .collect();
        assert!(told.contains(&json!("resumed")), "{told:?}");
    }

    /// A host whose wait the test holds: while it is held, a wake doesn't
    /// end the wait, so requests queue behind a pause the program hasn't
    /// woken to.
    struct Gated {
        gate: Mutex<Gate>,
        changed: std::sync::Condvar,
    }

    #[derive(Default)]
    struct Gate {
        held: bool,
        woken: bool,
        /// The program is in a wait, which ends only once the gate opens.
        waiting: bool,
    }

    impl Gated {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                gate: Mutex::new(Gate::default()),
                changed: std::sync::Condvar::new(),
            })
        }

        /// Hold the gate, and wait for the paused program to wait behind
        /// it: no request reaches the pause before [`Self::open`].
        fn hold(&self) {
            let mut gate = self.gate.lock().unwrap();
            gate.held = true;
            drop(self.changed.wait_while(gate, |gate| !gate.waiting).unwrap());
        }

        fn open(&self) {
            let mut gate = self.gate.lock().unwrap();
            gate.held = false;
            gate.woken = true;
            self.changed.notify_all();
        }
    }

    impl super::Host for Arc<Gated> {
        fn can_wait(&self) -> bool {
            true
        }

        fn wait(&self) -> Result<(), String> {
            let mut gate = self.gate.lock().unwrap();
            gate.waiting = true;
            self.changed.notify_all();
            let mut gate = self
                .changed
                .wait_while(gate, |gate| gate.held || !gate.woken)
                .unwrap();
            gate.waiting = false;
            gate.woken = false;
            Ok(())
        }

        fn wake(&self) {
            self.gate.lock().unwrap().woken = true;
            self.changed.notify_all();
        }
    }

    /// Opens a [`Gated`] host once its test is done, a failed one too, so
    /// the program's pause goes on.
    struct Opened<'a>(&'a Gated);

    impl Drop for Opened<'_> {
        fn drop(&mut self) {
            self.0.open();
        }
    }

    /// The program's next `paused` event.
    fn next_pause(events: &std::sync::mpsc::Receiver<serde_json::Value>) -> serde_json::Value {
        events
            .iter()
            .find(|event| event["event"] == "paused")
            .unwrap()
    }

    /// An eval and a read asked at a pause that a continue ends before the
    /// paused program woke are answered as resumed at once, never at the
    /// next pause; a continue first leaves nothing to evaluate in. The host
    /// holds the paused program's wake, so each order is forced (D1100.3).
    #[test]
    fn a_request_a_continue_overtakes_is_answered_as_resumed_in_either_order() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let gate = Gated::new();
        let (inspector, engine, ast, events) = hosted(Arc::clone(&gate), &going);
        asked(&inspector, &json!({ "op": "break", "function": "inner" }))
            .recv()
            .unwrap();
        std::thread::scope(|scope| {
            let ending = Ending(&inspector, &going);
            let opened = Opened(&gate);
            let running = scope.spawn(|| {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "run", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });

            // The eval and the read first, then the continue.
            next_pause(&events);
            gate.hold();
            let eval = asked(&inspector, &json!({ "op": "eval", "code": "depth" }));
            let read = asked(&inspector, &json!({ "frame": 1 }));
            let continued = asked(&inspector, &json!({ "op": "continue" }))
                .recv()
                .unwrap();
            assert_eq!(continued, json!({ "paused": null }));
            let evaluated = eval.try_recv().unwrap();
            assert_eq!(evaluated["resumed"], true, "{evaluated}");
            assert!(evaluated["error"].is_string(), "{evaluated}");
            assert_eq!(
                read.try_recv().unwrap(),
                json!({ "reached": false, "resumed": true, "paused": null, "pauses": 1 })
            );
            gate.open();

            // The continue first, then the eval.
            next_pause(&events);
            gate.hold();
            let continued = asked(&inspector, &json!({ "op": "continue" }))
                .recv()
                .unwrap();
            assert_eq!(continued, json!({ "paused": null }));
            let evaluated = asked(&inspector, &json!({ "op": "eval", "code": "depth" }))
                .try_recv()
                .unwrap();
            assert_eq!(evaluated, json!({ "error": "not paused" }));
            gate.open();

            // The next pause answers what is asked in it: this host keeps
            // no files to compile code from, which the pause says.
            let paused = next_pause(&events);
            assert_eq!(paused["line"], 2, "{paused}");
            let evaluated = asked(&inspector, &json!({ "op": "eval", "code": "depth" }))
                .recv()
                .unwrap();
            assert!(evaluated.get("resumed").is_none(), "{evaluated}");
            assert!(evaluated["error"].is_string(), "{evaluated}");
            going.store(false, Ordering::Release);
            drop(opened);
            drop(ending);
            assert!(running.join().unwrap() >= 3);
        });
    }

    /// A program each of whose `once` calls reaches `twice` once, telling
    /// `arrive` first.
    const ONCE: &str = "fn twice(n: i64) -> i64 {\n\
        \x20   n * 2\n\
        }\n\
        pub fn once(n: i64) -> i64 {\n\
        \x20   arrive(n);\n\
        \x20   twice(n)\n\
        }\n";

    /// [`ONCE`] compiled on an engine `inspector` answers for, with a
    /// breakpoint on `twice`: each `arrive` goes to the receiver.
    fn once(
        inspector: &super::Inspector,
    ) -> (
        rawr_runtime::Engine,
        rawr_runtime::AST,
        std::sync::mpsc::Receiver<i64>,
    ) {
        let (arrive, arrived) = std::sync::mpsc::channel();
        let arrive = Mutex::new(arrive);
        let mut engine = rawr_runtime::Engine::new();
        engine.register_fn("arrive", move |n: i64| {
            let _ = arrive.lock().unwrap().send(n);
        });
        inspector.attach(&mut engine);
        let executable = crate::package::Compiler::new(&engine)
            .compile_executable(ONCE)
            .unwrap_or_else(|error| panic!("{error}"));
        let located = executable.located().unwrap();
        let (ast, _) = executable.into_ast_with_positions();
        inspector.locate_with(move |position| {
            located
                .line(position)
                .map(|(_, line)| ("main.rs".to_owned(), line))
        });
        inspector.compiled(&ast);
        let set = asked(
            inspector,
            &serde_json::json!({ "op": "break", "function": "twice" }),
        )
        .recv()
        .unwrap();
        assert!(set.get("error").is_none(), "{set}");
        (engine, ast, arrived)
    }

    /// An inspector whose pauses wait on its `Condvar`, as a socket's do,
    /// telling its events to the receiver.
    fn threaded() -> (
        super::Inspector,
        std::sync::mpsc::Receiver<serde_json::Value>,
    ) {
        let (told, events) = std::sync::mpsc::channel();
        let told = Mutex::new(told);
        let inspector = super::Inspector(Arc::new(super::Shared::new(
            super::State::default(),
            super::Seams {
                saved: None,
                told: Some(super::Told::Host(Box::new(
                    move |event: &serde_json::Value| {
                        let _ = told.lock().unwrap().send(event.clone());
                    },
                ))),
                waits: super::Waits::Thread,
                files: super::Files::Compiled,
            },
        )));
        (inspector, events)
    }

    /// Two program threads reach a breakpoint: the one that comes second
    /// waits while the first is paused, and pauses once it resumes, in
    /// either order of the two. Each pause carries its own count, and the
    /// events never show two pauses at once.
    #[test]
    fn a_second_thread_at_a_breakpoint_pauses_once_the_first_resumes_in_either_order() {
        use serde_json::json;
        for (first, second) in [(1_i64, 2_i64), (2, 1)] {
            let (inspector, events) = threaded();
            let (engine, ast, arrived) = once(&inspector);
            std::thread::scope(|scope| {
                let call = |n: i64| {
                    let (engine, ast) = (&engine, &ast);
                    scope.spawn(move || {
                        engine
                            .call_fn::<i64>(&mut rawr_runtime::Scope::new(), ast, "once", (n,))
                            .unwrap_or_else(|error| panic!("{error}"))
                    })
                };
                let leading = call(first);
                assert_eq!(arrived.recv().unwrap(), first);
                let paused = next_pause(&events);
                assert_eq!(paused["pauses"], 1, "{paused}");
                let read = asked(&inspector, &json!({ "name": "n" })).recv().unwrap();
                assert_eq!(read["bindings"][0]["value"], first.to_string(), "{read}");
                let trailing = call(second);
                assert_eq!(arrived.recv().unwrap(), second);
                let continued = asked(&inspector, &json!({ "op": "continue" }))
                    .recv()
                    .unwrap();
                assert_eq!(continued, json!({ "paused": null }));
                assert_eq!(leading.join().unwrap(), first * 2);
                // The first pause's end is told before the second pause.
                let resumed = events.recv().unwrap();
                assert_eq!(resumed, json!({ "event": "resumed", "pauses": 1 }));
                let paused = next_pause(&events);
                assert_eq!(paused["pauses"], 2, "{paused}");
                let read = asked(&inspector, &json!({ "name": "n" })).recv().unwrap();
                assert_eq!(read["bindings"][0]["value"], second.to_string(), "{read}");
                asked(&inspector, &json!({ "op": "continue" }))
                    .recv()
                    .unwrap();
                assert_eq!(trailing.join().unwrap(), second * 2);
            });
        }
    }

    /// On a hosted page a second stack that reaches a breakpoint while the
    /// first is paused runs on, as it can't wait (D1057.7).
    #[test]
    fn a_hosted_second_call_at_a_breakpoint_runs_on_while_the_first_is_paused() {
        use serde_json::json;
        let (told, events) = std::sync::mpsc::channel();
        let told = Mutex::new(told);
        let host = Suspending::new(true);
        let inspector =
            super::Inspector::hosted(Arc::clone(&host), move |event: &serde_json::Value| {
                let _ = told.lock().unwrap().send(event.clone());
            });
        let (engine, ast, arrived) = once(&inspector);
        std::thread::scope(|scope| {
            let leading = scope.spawn(|| {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "once", (1_i64,))
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            assert_eq!(arrived.recv().unwrap(), 1);
            next_pause(&events);
            let trailing = engine
                .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "once", (2_i64,))
                .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(trailing, 4);
            assert!(inspector.0.state().paused.is_some());
            asked(&inspector, &json!({ "op": "clear" })).recv().unwrap();
            asked(&inspector, &json!({ "op": "continue" }))
                .recv()
                .unwrap();
            assert_eq!(leading.join().unwrap(), 2);
        });
    }

    /// A read and an input racing a pause, in both orders. A read asked of
    /// the running program that no step matches is answered at the pause
    /// that comes, naming it; one asked in the pause is answered there. An
    /// input held before the pause is taken by it, and names it even after
    /// a continue; one sent in the pause is answered `paused` at once. A
    /// step's answer names the pause its event tells, by the same count.
    #[test]
    fn a_pause_racing_a_read_and_an_input_names_the_pause_in_either_order() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let (inspector, engine, ast, events) = hosted(Suspending::new(true), &going);
        let shared = &inspector.0;
        // Before the pause: a read no running step matches, and an input
        // waiting on the window.
        let read = asked(&inspector, &json!({ "name": "nothing" }));
        let input = Arc::new(super::Interrupt::default());
        assert!(shared.hold(&input).is_none());
        asked(&inspector, &json!({ "op": "break", "function": "inner" }))
            .recv()
            .unwrap();
        std::thread::scope(|scope| {
            let _ending = Ending(&inspector, &going);
            let running = scope.spawn(|| {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "run", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            let paused = next_pause(&events);
            assert_eq!(paused["pauses"], 1, "{paused}");
            let early = read.recv().unwrap();
            assert_eq!(early["reached"], false, "{early}");
            assert_eq!(early["paused"]["pauses"], 1, "{early}");
            assert!(input.is_fired(), "the pause takes the input it holds");

            // In the pause: a read, and an input.
            let late = asked(&inspector, &json!({ "name": "nothing" }))
                .recv()
                .unwrap();
            assert_eq!(late["paused"]["pauses"], 1, "{late}");
            let sent = Arc::new(super::Interrupt::default());
            let at_once = shared.hold(&sent).expect("the pause answers at once");
            assert_eq!(at_once["pauses"], 1, "{at_once}");

            // A step's answer and the event of the pause it ends at.
            let step = asked(&inspector, &json!({ "op": "step", "kind": "over" }))
                .recv()
                .unwrap();
            let stepped = next_pause(&events);
            assert_eq!(stepped["pauses"], 2, "{stepped}");
            let mut at = stepped.clone();
            at.as_object_mut().unwrap().remove("event");
            assert_eq!(step["paused"], at, "{step}");

            // The input the first pause took names it after a continue.
            asked(&inspector, &json!({ "op": "clear" })).recv().unwrap();
            asked(&inspector, &json!({ "op": "continue" }))
                .recv()
                .unwrap();
            shared.release(&input);
            let taken = shared.taken();
            assert_eq!(taken["taken"], true, "{taken}");
            assert_eq!(taken["paused"]["pauses"], 2, "{taken}");
            going.store(false, Ordering::Release);
            running.join().unwrap();
        });
    }

    /// A host whose wake ends only a wait under way, as a page's does, and
    /// whose wait the test holds once woken: a request can then arrive
    /// between the wake and the program's next wait.
    struct Turned {
        turn: Mutex<Turn>,
        changed: std::sync::Condvar,
    }

    #[derive(Default)]
    struct Turn {
        waiting: bool,
        woken: bool,
        /// A woken wait doesn't return while this holds.
        holding: bool,
        /// A woken wait is held from returning.
        held: bool,
    }

    impl Turned {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                turn: Mutex::new(Turn::default()),
                changed: std::sync::Condvar::new(),
            })
        }

        /// Wait for `ready` to hold of the turn.
        fn wait_for(&self, ready: impl Fn(&Turn) -> bool) {
            let turn = self.turn.lock().unwrap();
            drop(self.changed.wait_while(turn, |turn| !ready(turn)).unwrap());
        }

        fn hold(&self, holding: bool) {
            self.turn.lock().unwrap().holding = holding;
            self.changed.notify_all();
        }
    }

    impl super::Host for Arc<Turned> {
        fn can_wait(&self) -> bool {
            true
        }

        fn wait(&self) -> Result<(), String> {
            let mut turn = self.turn.lock().unwrap();
            turn.waiting = true;
            self.changed.notify_all();
            turn = self.changed.wait_while(turn, |turn| !turn.woken).unwrap();
            turn.woken = false;
            turn.waiting = false;
            turn.held = true;
            self.changed.notify_all();
            turn = self.changed.wait_while(turn, |turn| turn.holding).unwrap();
            turn.held = false;
            Ok(())
        }

        fn wake(&self) {
            let mut turn = self.turn.lock().unwrap();
            if turn.waiting {
                turn.woken = true;
                self.changed.notify_all();
            }
        }
    }

    /// A request that arrives between a hosted pause's wake and its next
    /// wait finds no wait to end, and is answered by the pass the wake
    /// began; one that arrives once the pause waits again wakes it.
    #[test]
    fn a_hosted_request_between_the_wake_and_the_wait_is_answered() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let host = Turned::new();
        let (inspector, engine, ast, events) = hosted(Arc::clone(&host), &going);
        asked(&inspector, &json!({ "op": "break", "function": "inner" }))
            .recv()
            .unwrap();
        std::thread::scope(|scope| {
            let ending = Ending(&inspector, &going);
            let running = scope.spawn(|| {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "run", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            next_pause(&events);
            host.wait_for(|turn| turn.waiting);
            host.hold(true);
            let woke = asked(&inspector, &json!({ "frame": 1 }));
            host.wait_for(|turn| turn.held);
            // Between the wake and the wait: the wake goes nowhere.
            let between = asked(&inspector, &json!({ "frame": 2 }));
            host.hold(false);
            assert_eq!(woke.recv().unwrap()["reached"], true);
            assert_eq!(between.recv().unwrap()["reached"], true);
            // Once the pause waits again, a request wakes it.
            host.wait_for(|turn| turn.waiting);
            let after = asked(&inspector, &json!({ "frame": 0 })).recv().unwrap();
            assert_eq!(after["reached"], true, "{after}");
            going.store(false, Ordering::Release);
            drop(ending);
            running.join().unwrap();
        });
    }

    /// A step a hosted inspector can't wait at goes on without pausing, and
    /// a read is still answered there, as the page's call into a program
    /// whose `main` doesn't wait answers one (D1057.4).
    #[test]
    fn a_hosted_step_that_cant_wait_runs_on_and_still_answers_reads() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(true));
        let (inspector, engine, ast, events) = hosted(Suspending::new(false), &going);
        asked(&inspector, &json!({ "op": "break", "function": "inner" }))
            .recv()
            .unwrap();
        std::thread::scope(|scope| {
            let _ending = Ending(&inspector, &going);
            let running = scope.spawn(|| {
                engine
                    .call_fn::<i64>(&mut rawr_runtime::Scope::new(), &ast, "run", ())
                    .unwrap_or_else(|error| panic!("{error}"))
            });
            let read = asked(&inspector, &json!({ "name": "deep" }))
                .recv()
                .unwrap();
            assert_eq!(read["reached"], true, "{read}");
            assert_eq!(read["function"], "main::inner", "{read}");
            going.store(false, Ordering::Release);
            running.join().unwrap();
        });
        let told: Vec<serde_json::Value> = events
            .try_iter()
            .map(|event| event["event"].clone())
            .collect();
        assert!(!told.contains(&json!("paused")), "{told:?}");
    }

    /// A hosted inspector serves no window: input, screenshots and menus are
    /// answered at once with an error.
    #[test]
    fn a_hosted_inspector_answers_window_requests_with_an_error() {
        use serde_json::json;
        let going = Arc::new(AtomicBool::new(false));
        let (inspector, ..) = hosted(Suspending::new(true), &going);
        for op in ["input", "screenshot", "menu"] {
            let answer = asked(&inspector, &json!({ "op": op })).recv().unwrap();
            assert!(
                answer["error"]
                    .as_str()
                    .is_some_and(|error| error.contains(op)),
                "{answer}"
            );
        }
        let answer = asked(&inspector, &json!({ "op": "eval", "code": "1" }))
            .recv()
            .unwrap();
        assert_eq!(answer, json!({ "error": "not paused" }));
    }

    /// Bodies whose last statement is a tail expression: a closure's whose
    /// body is only that, and a function's.
    const TAILED: &str = "fn twice(n: u64) -> u64 {\n\
        \x20   n * 2\n\
        }\n\
        pub fn run() -> u64 {\n\
        \x20   let f = |(a, b): (u64, u64)| {\n\
        \x20       a + b\n\
        \x20   };\n\
        \x20   let one = f((0, 1));\n\
        \x20   one + twice(one)\n\
        }\n";

    /// A tail expression is a statement a step stops at, as rustc's
    /// debuggers stop at it (#2300).
    #[cfg(unix)]
    #[test]
    fn a_step_pauses_at_a_tail_expression() {
        let seen = stepped_in(TAILED, "step-tail", 8, &["into", "over", "into"]);
        assert_eq!(seen[0]["line"], 8, "{seen:?}");
        assert_eq!(seen[1]["line"], 6, "{seen:?}");
        assert_eq!(seen[2]["line"], 9, "{seen:?}");
        assert_eq!(seen[3]["line"], 2, "{seen:?}");
    }

    #[test]
    fn type_names_are_trimmed_as_rustc_writes_them() {
        assert_eq!(short_type_name("app::Window"), "Window");
        assert_eq!(
            short_type_name("app::Window<core::option::Option<app::Id>>"),
            "Window<Option<Id>>"
        );
        assert_eq!(short_type_name("(a::B, c::D)"), "(B, D)");
    }
}
