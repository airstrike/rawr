//! Native islands at run time (D501): a program whose `main` is native Rust
//! and calls into marked modules.
//!
//! The runner links the program's shadow crate, whose trampolines stand for
//! the marked functions (`package::island`). Functions defined here with
//! fixed symbol names are what the shadow crate calls, so it never depends
//! on this crate: [`__rawr_island_start_v1`] registers the native `main`,
//! and [`__rawr_island_call_v4`] runs one call of a marked function in the
//! current generation and returns its result in the wire format of
//! `program::model::island`.
//!
//! The thread that owns the program is the process's main thread, as under
//! `cargo run`: the runner [`publish`]es the first generation there, calls
//! the program's Rawr `main` (which registers the native one) and runs the
//! native `main` there, from [`take_entry`]. A call it makes runs the marked
//! code on that same thread, so a marked function can start winit's event
//! loop, which must run on the main thread (#1119). The runner's protocol
//! goes on beside it and offers each saved generation to that thread, which
//! admits it at its next call from native code (D553.3). A call from any
//! other thread runs there too, with an evaluation of its own (D490), in
//! the generation published last.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use crate::program::model::island::{Natives, Reader};
use crate::{item, program, type_def, Dynamic, ImmutableString};

mod facts;
pub mod lend;
mod panic;
pub mod place;

pub use facts::{Facts, Next};

/// The native `main` the program registered, for the runner to start.
static START: Mutex<Option<fn() -> i32>> = Mutex::new(None);
/// How the runner moves a native value out of the script value that holds
/// it, which [`moves`] names.
static MOVE: OnceLock<Move> = OnceLock::new();

/// The generation that calls from threads that don't own the program run
/// in, with what they look up in it. Its shared program is also the one
/// script values native code holds belong to ([`published`]).
static ELSEWHERE: std::sync::RwLock<Option<(Arc<Calls>, Arc<Shared>)>> =
    std::sync::RwLock::new(None);

thread_local! {
    /// The generation native calls run in, on the thread that owns the
    /// program.
    static CURRENT: RefCell<Option<Rc<Current>>> = const { RefCell::new(None) };
    /// Each marked value native code lent whole to a running call (#1484),
    /// by the first of its parts it lent: the whole's lend.
    static WHOLES: RefCell<Vec<(crate::scope::Nonce, crate::scope::Lent)>> =
        const { RefCell::new(Vec::new()) };
    /// Each text read from a call's receiver while it is noted
    /// ([`read_text`]), in the order native code wrote them.
    static TEXTS: RefCell<Option<Vec<ImmutableString>>> = const { RefCell::new(None) };
}

/// How the runner keeps a native value native code gives a marked function,
/// which [`lodges`] names.
static LODGE: OnceLock<Lodge> = OnceLock::new();

/// The native value a script value holds, moved out of the runner's arena
/// as the value's last copy moves it; `None` when it holds none, and `Err`
/// when it can't be reached from this thread.
pub type Move = fn(&Dynamic) -> Option<Result<Box<dyn Any>, String>>;

/// Name how the runner moves a native value out of the script value that
/// holds it, so a marked function can give native code a value of a native
/// type, as the `iced::Error` of an `iced::Result` (#1118). Set once.
pub fn moves(moved: Move) {
    let _ = MOVE.set(moved);
}

/// The native value `value` holds, moved out for native code.
pub(crate) fn moved(value: &Dynamic) -> Option<Result<Box<dyn Any>, String>> {
    MOVE.get()?(value)
}

/// A native value moved out of the runner's arena, with its type's witness.
pub type Settled = (Box<dyn Any>, Option<crate::host::runtime::Witness>);

/// The native value a script value holds, moved out of the runner's arena
/// with its type's witness; `None` when it holds none.
pub type Settle = fn(&Dynamic) -> Option<Result<Settled, String>>;

static SETTLE: OnceLock<Settle> = OnceLock::new();

/// Name how the runner moves a native value out of its arena for a static
/// declared in a body to keep for the program's life (D862). Set once.
pub fn settles(settle: Settle) {
    let _ = SETTLE.set(settle);
}

/// The native value `value` holds and its witness, moved out for a static
/// declared in a body.
pub(crate) fn settled(value: &Dynamic) -> Option<Result<Settled, String>> {
    SETTLE.get()?(value)
}

/// The slot of the native value a script value holds: its arena, index and
/// generation, which every script value holding that native value shares.
pub type Identify = fn(&Dynamic) -> Option<[u64; 3]>;

static IDENTIFY: OnceLock<Identify> = OnceLock::new();

/// Name how the runner tells which native value a script value holds
/// (#1600). Set once.
pub fn identifies(identify: Identify) {
    let _ = IDENTIFY.set(identify);
}

/// Drop what a call left of an argument given for it alone: the native
/// value it is, as a by-value `Props<'a>` of borrows (#1225), or each one
/// inside its `Option`s, arrays and tuples, as an `Option<Element<'a,
/// Message>>` (#1224). One the call moved on, as into a native function
/// that took it, has nothing left to drop, and nor has one in `kept`, the
/// native values of what native code holds by a handle the call gave it,
/// as the elements of the program's iterator a marked `Bar::new` keeps
/// (#1600), which live as long as native code holds it.
fn drop_left(value: &Dynamic, kept: &[[u64; 3]]) {
    if let Some(inner) = crate::option::read(value) {
        if let Some(inner) = inner {
            drop_left(&inner, kept);
        }
        return;
    }
    if let Some(items) = value.read_lock::<crate::Array>() {
        for item in items.iter() {
            drop_left(item, kept);
        }
        return;
    }
    if IDENTIFY
        .get()
        .and_then(|identify| identify(value))
        .is_some_and(|identity| kept.contains(&identity))
    {
        return;
    }
    if let Some(Ok(left)) = moved(value) {
        drop(left);
    }
}

thread_local! {
    /// The handles [`kept_handle`] gave out on this thread, in order, which
    /// a call's arguments given for it alone keep their native values for
    /// ([`drop_left`]).
    static GIVEN_HANDLES: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// The native values each value kept under a handle given out since
/// `start` holds ([`GIVEN_HANDLES`]), those handles forgotten.
fn kept_since(start: usize) -> Vec<[u64; 3]> {
    let handles = GIVEN_HANDLES.with_borrow_mut(|given| given.split_off(start.min(given.len())));
    let Some(identify) = IDENTIFY.get() else {
        return Vec::new();
    };
    let mut natives = Vec::new();
    for handle in handles {
        let value = kept(|kept| kept.values.get(&handle).and_then(|held| held.value.clone()));
        if let Some(mut value) = value {
            value.deep_scan(|held| natives.extend(identify(held)));
        }
    }
    natives
}

/// An arena of one call's own, on a thread that doesn't own the program, as
/// a tokio worker that runs a `Task::perform`'s output closure: the native
/// values the call's marked function makes, takes and gives back live there
/// until what this gives drops.
pub type Arena = fn() -> Box<dyn Any>;

/// How the runner gives a call an arena of its own, which [`arenas`] names.
static ARENA: OnceLock<Arena> = OnceLock::new();

/// Name how the runner gives a call from a thread that doesn't own the
/// program an arena of the call's own. Set once.
pub fn arenas(arena: Arena) {
    let _ = ARENA.set(arena);
}

/// Make this thread's arena the one a future took with it when it was last
/// polled, or a call arena of the future's own: `false`, with the taken
/// arena left, when the thread has an arena already.
pub type Arrive = fn(&mut Option<Box<dyn Any + Send>>) -> bool;

/// The arena [`Arrive`] made, out of this thread, to go with its future
/// to the thread that polls it next.
pub type Depart = fn() -> Option<Box<dyn Any + Send>>;

/// How the runner moves a future's arena between the threads that poll it,
/// which [`travels`] names.
static TRAVEL: OnceLock<(Arrive, Depart)> = OnceLock::new();

/// Name how the runner gives a script future polled on threads that don't
/// own the program an arena that goes with it from poll to poll, as a
/// tokio worker polls iced's `Task::perform` future (#1949). Set once.
pub fn travels(arrive: Arrive, depart: Depart) {
    let _ = TRAVEL.set((arrive, depart));
}

/// The arena `away` holds, or a new one, on this thread for one poll of
/// its future: whether it is the future's, to [`depart`] after the poll.
pub(crate) fn arrive(away: &mut Option<Box<dyn Any + Send>>) -> bool {
    TRAVEL.get().is_some_and(|(arrive, _)| arrive(away))
}

/// The arena [`arrive`] made, out of this thread, after its future's poll.
pub(crate) fn depart() -> Option<Box<dyn Any + Send>> {
    TRAVEL.get().and_then(|(_, depart)| depart())
}

/// A script future's output, with the native values it holds in the arena
/// of the poll that made it moved out with it, to the arena where it is
/// first used ([`crate::crossing::settled`]).
pub type Output = fn(Dynamic) -> Dynamic;

static OUTPUT: OnceLock<Output> = OnceLock::new();

/// Name how the runner moves a script future's output out of the arena it
/// was made in, which ends with the future, with the crate values made on
/// the thread that polled it (#1957). Set once.
pub fn outputs(output: Output) {
    let _ = OUTPUT.set(output);
}

/// `value`, a script future's output, as [`outputs`] moves it.
pub(crate) fn output(value: Dynamic) -> Dynamic {
    match OUTPUT.get() {
        Some(output) => output(value),
        None => value,
    }
}

/// The core's future of a native value whose type is a future, as tokio's
/// `JoinHandle<T>` is, made by the calls the value carries, which takes the
/// witness of the `.await` that runs it (`host::runtime::Unwitnessed`);
/// the value back when it carries none.
pub type Await = fn(Dynamic) -> Result<Dynamic, Dynamic>;

static AWAIT: OnceLock<Await> = OnceLock::new();

/// Name how the runner makes the core's future of a native value that is
/// awaited. Set once.
pub fn awaits(awaited: Await) {
    let _ = AWAIT.set(awaited);
}

/// What [`awaits`] makes of `value`; the value back without a runner.
pub(crate) fn awaited(value: Dynamic) -> Result<Dynamic, Dynamic> {
    match AWAIT.get() {
        Some(awaited) => awaited(value),
        None => Err(value),
    }
}

/// Where the native value a script value holds is, lent to native code in
/// place for as long as `pins` are kept; `None` when it holds none, and
/// `Err` when it can't be lent so long. Without pins, only a value that
/// lives as long as the program may be lent.
pub type Lend = fn(&Dynamic, Option<&crate::scope::Pins>) -> Option<Result<*const dyn Any, String>>;

/// How the runner lends a native value in place, which [`lends`] names.
static LEND: OnceLock<Lend> = OnceLock::new();

/// Name how the runner lends native code a native value a script value
/// holds, where it is (#1442). Set once.
pub fn lends(lend: Lend) {
    let _ = LEND.set(lend);
}

/// The reference a call gives native code to the native value `value` is
/// (#1442), boxed for its trampoline: a `&'static [T]` of a static slice
/// of native values, or the place of any other value, a static's or one
/// `pins` keep where it is. Without `pins` the reference is a `&'static`,
/// which only a static fills.
fn in_place(value: &Dynamic, pins: Option<&crate::scope::Pins>) -> Result<Box<dyn Any>, String> {
    // A `&'static str` is the program's own text, pinned for as long as
    // the runner lives, once per text.
    if let Ok(text) = value.flatten_clone().into_immutable_string() {
        return Ok(Box::new(lasting_text(text)));
    }
    if let Some(slice) =
        crate::place::get(value).and_then(|place| crate::place::lasting_reference(&place))
    {
        return Ok(slice);
    }
    match LEND.get().and_then(|lend| lend(value, pins)) {
        Some(Ok(place)) => Ok(Box::new(place)),
        Some(Err(error)) => Err(error),
        None => Err(format!(
            "a `{}` is no native value it can lend in place",
            value.type_name()
        )),
    }
}

/// `text`, pinned for as long as the runner lives, once per text.
fn lasting_text(text: ImmutableString) -> &'static str {
    // Per thread: the interpreter's thread is the one that pins texts.
    thread_local! {
        static TEXTS: &'static crate::scope::Pins =
            Box::leak(Box::new(crate::scope::Pins::constant()));
    }
    let pins: &'static crate::scope::Pins = TEXTS.with(|pins| *pins);
    pins.pin(text)
}

/// The reference a call gives native code into a part native code lent it
/// where it is (#1468), boxed for its trampoline: the place `value` reaches,
/// a part the call was lent or a field borrowed of one (`&theme.colors`, a
/// projection through the part), and the accessor of its lend, which
/// proves the place's type to the trampoline. The trampoline checks that
/// the place is in its receiver, which native code keeps borrowed for as
/// long as the reference.
fn lent_place(value: &Dynamic) -> Result<Box<dyn Any>, String> {
    let refused = || {
        format!(
            "a `{}` is no reference into what native code lent it",
            value.type_name()
        )
    };
    let found = if let Some(lent) = value.read_lock::<crate::scope::Lent>().map(|lent| *lent) {
        crate::scope::place(lent.nonce()).zip(lent.shared())
    } else if let Some(projected) = value
        .read_lock::<crate::scope::Projected>()
        .map(|projected| projected.clone())
    {
        let mut found = None;
        projected
            .open(&mut |lent| {
                found = crate::scope::place(lent.nonce()).zip(lent.shared());
                Ok(Dynamic::UNIT)
            })
            .map(drop)
            .map_err(|error| error.to_string())?;
        found
    } else {
        None
    };
    let (place, accessor) = found.ok_or_else(refused)?;
    Ok(Box::new((place.cast_const(), accessor)))
}

/// What a trampoline finds of a value's type, for the runner to keep it as
/// it keeps a value it made: its `Debug` and `Display` text, its `Clone`,
/// `PartialEq`, `Hash` and `PartialOrd`, each when the type has it.
pub type Traits = (
    Option<fn(&dyn Any) -> Option<String>>,
    Option<fn(&dyn Any) -> Option<String>>,
    Option<fn(&dyn Any) -> Option<Box<dyn Any>>>,
    Option<fn(&dyn Any, &dyn Any) -> Option<bool>>,
    Option<fn(&dyn Any) -> Option<u64>>,
    Option<fn(&dyn Any, &dyn Any) -> Option<std::cmp::Ordering>>,
);

/// A native value native code gives a marked function by value (#1139):
/// the value, its type's name and its [`Traits`].
pub type Given = (Box<dyn Any>, &'static str, Traits);

/// The script value that holds a [`Given`] value, kept in the runner's
/// arena on this thread as a value of the type the witness proves; `Err`
/// says why it can't be.
pub type Lodge = fn(Given, Option<&crate::host::runtime::Witness>) -> Result<Dynamic, String>;

/// Name how the runner keeps a native value native code gives a marked
/// function. Set once.
pub fn lodges(lodge: Lodge) {
    let _ = LODGE.set(lodge);
}

/// The script value that holds `given`, kept by the runner as a value of
/// the type `witness` proves.
pub(crate) fn lodged(
    given: Given,
    witness: Option<&crate::host::runtime::Witness>,
) -> Result<Dynamic, String> {
    let lodge = LODGE.get().ok_or("no program is running on this thread")?;
    lodge(given, witness)
}

/// What makes a native trait's object of a program value (#1264): given
/// the trait's path from the crate's root and the value's handle, a box of
/// the stand-in rawr's copy of the crate declares for the value's type,
/// which then owns the handle; `None` when the stand-in's impl is of
/// another trait.
pub type Maker = fn(&str, u64) -> Option<Given>;

/// What each crate registered of how native code holds program values.
static MAKERS: Mutex<Registered> = Mutex::new(Registered {
    makers: Vec::new(),
    handles: Vec::new(),
});

/// [`MAKERS`]: the stand-ins' makers, by their type's path, and the
/// paths of the structs native code holds by the handle of the program
/// value (D961).
struct Registered {
    makers: Vec<(&'static str, Maker)>,
    handles: Vec<&'static str>,
}

/// Whether native code holds a value of the struct at `path`, from its
/// crate's root, by the handle of the program value: a value of it the
/// program gives native code is kept, and native code gets its handle.
pub(crate) fn handled(path: &str) -> bool {
    MAKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .handles
        .contains(&path)
}

/// The program values native code holds as a native trait's object, by
/// their handle (#1264).
#[derive(Default)]
struct Kept {
    next: u64,
    values: HashMap<u64, Held>,
    /// What native code borrows of a marked value it holds through the
    /// results of calls that borrow it (#1473), as `view<'a>(&'a self) ->
    /// Element<'a, Message>` of a marked `State` gives: the program's
    /// strings the result reads and the regions the calls ran in, by the
    /// value's [`Anchor`]. They are let go when native code next takes the
    /// value `&mut`, as rustc has ended every such borrow by then. Boxed,
    /// so a region kept in them can name them while the table moves.
    borrowed: HashMap<Anchor, Box<crate::scope::Pins>>,
}

/// A marked value native code holds, as a call's header names it (#1473):
/// its address and a hash of its type's name, so a value of another type
/// at the same address, as a field at its start, is another anchor.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Anchor {
    address: u64,
    ty: u64,
}

/// The pins of the marked value at `anchor`, made at its first borrow, while
/// a call that borrows it runs.
fn pins_at(anchor: Anchor) -> std::ptr::NonNull<crate::scope::Pins> {
    kept(|kept| std::ptr::NonNull::from(&**kept.borrowed.entry(anchor).or_default()))
}

/// Let go of what native code borrowed of the marked values at `anchors`,
/// each taken `&mut` by the call about to run (#1473).
fn release_anchors(anchors: &[Anchor]) {
    // Dropped once the table is free again.
    let released = kept(|kept| {
        anchors
            .iter()
            .filter_map(|anchor| kept.borrowed.remove(anchor))
            .collect::<Vec<_>>()
    });
    drop(released);
}

/// One program value native code holds as a native trait's object.
struct Held {
    /// The value, which each `&self` call on it shares, as a shared borrow
    /// does (#1302); `None` while a `&mut self` call has it.
    value: Option<Dynamic>,
    /// How many `&self` calls on it run.
    readers: usize,
    /// What native code borrows of the value through its `&self` calls'
    /// results (#1322, #1321): the program's strings a `&str` result reads
    /// in place, and the regions those calls ran in, which a result such as
    /// `view(&self)`'s `Element<'_, Message>` borrows. They are let go when
    /// the value is next taken `&mut`, as rustc has ended every such borrow
    /// by then (D772). Boxed, so a region kept in them can name them while
    /// the table moves.
    pins: Box<crate::scope::Pins>,
}

/// How a call has the program value it is the receiver of.
#[derive(Clone, Copy)]
enum Borrow {
    /// `&self`: shared with every other `&self` call that runs on it.
    Shared,
    /// `&mut self`: taken for the call, alone.
    Mutable,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

/// `change` of the kept program values, or `None` while they are busy, as
/// they are when a value a change drops drops a marked value (#1492).
fn try_kept<R>(change: impl FnOnce(&mut Kept) -> R) -> Option<R> {
    let mut kept = match KEPT.try_lock() {
        Ok(kept) => kept,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    Some(change(kept.get_or_insert_with(Kept::default)))
}

/// `change` of the kept program values.
fn kept<R>(change: impl FnOnce(&mut Kept) -> R) -> R {
    let mut kept = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    change(kept.get_or_insert_with(Kept::default))
}

/// Register the makers of a crate's stand-ins, each by its type's path
/// from the crate's root, and the paths of the structs its native code
/// holds by their handle: the shadow crate's island module calls this
/// before its first call into marked code.
#[unsafe(no_mangle)]
pub fn __rawr_island_objects_v2(makers: &[(&'static str, Maker)], handles: &[&'static str]) {
    let mut registered = MAKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    registered.makers.extend_from_slice(makers);
    registered.handles.extend_from_slice(handles);
}

/// Let go of the program value a stand-in held: its box was dropped.
#[unsafe(no_mangle)]
pub fn __rawr_island_release_v1(handle: u64) {
    // Dropped once the table is free again.
    let released = kept(|kept| kept.values.remove(&handle));
    drop(released);
}

/// `value` kept under a handle of its own, as a native trait object's.
fn keep(value: Dynamic) -> u64 {
    kept(|kept| {
        kept.next += 1;
        kept.values.insert(
            kept.next,
            Held {
                value: Some(value),
                readers: 0,
                pins: Box::default(),
            },
        );
        kept.next
    })
}

/// Whether `value`, where a member's type is a trait object of std's, holds
/// a native value rather than the program's own (#1600): one native code
/// gave, lent or a crate call made.
pub(crate) fn native(value: &Dynamic) -> bool {
    match &value.0 {
        crate::types::dynamic::Union::Variant(..) => true,
        crate::types::dynamic::Union::Shared(..) => native(&value.flatten_clone()),
        _ => false,
    }
}

/// The handle native code holds the program value `value` by, as std's
/// trait object (#1600) or a struct's handle (D961): always a handle of its
/// own. A value native code lent where it is ([`kept_shared`]) is the cell
/// its handle keeps, and the new handle keeps that cell too, as native code
/// that takes the value back, as a `&mut Vec<State>`'s copy, drops the
/// object of the lent handle, which lets that one go (D1164).
pub(crate) fn kept_handle(value: &Dynamic) -> u64 {
    let handle = keep(value.clone());
    GIVEN_HANDLES.with_borrow_mut(|given| given.push(handle));
    handle
}

/// The program value native code held under `handle` and gave back whole,
/// let go of by the handle (#1600).
pub(crate) fn unkeep(handle: u64) -> Result<Dynamic, String> {
    let held = kept(|kept| kept.values.remove(&handle));
    held.and_then(|held| held.value)
        .map(Dynamic::flatten)
        .ok_or_else(|| "a kept program value native code gave back is gone".to_owned())
}

/// The program value native code holds under `handle`, lent where it is
/// (#1600): shared with the table, so what the call does to it, as pulling
/// items, is what native code pulls on from.
pub(crate) fn kept_shared(handle: u64) -> Result<Dynamic, String> {
    kept(|kept| {
        let value = kept
            .values
            .get_mut(&handle)
            .and_then(|held| held.value.as_mut())
            .ok_or("a kept program value native code lent is gone or in use")?;
        if !value.is_shared() {
            *value = value.take().into_shared();
        }
        Ok(value.clone())
    })
}

/// `value`, of the program's type at `owner`, as the native trait object
/// `Box<dyn trait_name>`: the value is kept under a handle, and the
/// stand-in rawr's copy of the crate declares for `owner` holds it and
/// calls the impl's functions through it, in the generation of each call.
/// `trait_name` is the trait's path from the crate's root.
pub fn object(value: Dynamic, owner: &str, trait_name: &str) -> Result<Dynamic, String> {
    let makers = MAKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .makers
        .iter()
        .filter(|(path, _)| *path == owner)
        .map(|(_, maker)| *maker)
        .collect::<Vec<_>>();
    let handle = keep(value);
    // The crate's own path of the trait, without the crate's name, which
    // the stand-in's impl compares with its own.
    let below = trait_name
        .split_once("::")
        .map_or(trait_name, |(_, below)| below);
    match makers.iter().find_map(|maker| maker(below, handle)) {
        Some(given) => lodged(given, None),
        None => {
            __rawr_island_release_v1(handle);
            Err(format!(
                "rawr: native code has no stand-in for `{owner}` as a `dyn {trait_name}`; \
                 restart `rawr run`"
            ))
        }
    }
}

/// Whether rawr's copy of the crate declares a stand-in for the program's
/// type at `owner`, a native island's (#1264).
pub fn declares_object(owner: &str) -> bool {
    !owner.is_empty()
        && MAKERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .makers
            .iter()
            .any(|(path, _)| *path == owner)
}

/// The program value of `handle` for one call of the impl's function it
/// is the receiver of, `borrow`ed: a `&self` call shares it with any other
/// that runs, at any depth of calls back into the same object (#1302), and
/// a `&mut self` call takes it. A `&mut self` call while another call on
/// it runs is the borrow conflict rustc reports of such code.
///
/// A `&mut self` call lets go of what native code borrowed of the value
/// (`Held::pins`), once the table is free again.
fn take_kept(handle: u64, borrow: Borrow) -> Result<Dynamic, String> {
    let mut released = None;
    let taken = kept(|kept| {
        let held = kept.values.get_mut(&handle).ok_or_else(|| {
            "rawr: a native trait object's program value was used after it was dropped".to_owned()
        })?;
        match (borrow, held.value.as_mut()) {
            (Borrow::Shared, Some(value)) => {
                if !value.is_shared() {
                    *value = value.take().into_shared();
                }
                held.readers += 1;
                Ok(value.clone())
            }
            (Borrow::Mutable, Some(_)) if held.readers == 0 => {
                if !held.pins.is_empty() {
                    released = Some(std::mem::take(&mut held.pins));
                }
                Ok(held.value.take().map(Dynamic::flatten).unwrap_or_default())
            }
            (Borrow::Mutable, Some(_)) => Err(
                "error[E0502]: cannot borrow a native trait object as mutable because it is \
                 also borrowed as immutable: a `&mut self` method was called on it while a \
                 `&self` method on it runs"
                    .to_owned(),
            ),
            (Borrow::Shared, None) => Err(
                "error[E0502]: cannot borrow a native trait object as immutable because it is \
                 also borrowed as mutable: a `&self` method was called on it while a \
                 `&mut self` method on it runs"
                    .to_owned(),
            ),
            (Borrow::Mutable, None) => Err(
                "error[E0499]: cannot borrow a native trait object as mutable more than once \
                 at a time: a `&mut self` method was called on it while another on it runs"
                    .to_owned(),
            ),
        }
    });
    drop(released);
    taken
}

/// The pins of the program value of `handle` (`Held::pins`), while a
/// `&self` call on it runs.
fn pins_of(handle: u64) -> Option<std::ptr::NonNull<crate::scope::Pins>> {
    kept(|kept| {
        let held = kept.values.get(&handle)?;
        Some(std::ptr::NonNull::from(&*held.pins))
    })
}

/// What a stand-in's std trait asks of the program value it holds, as
/// the shadow crate's support numbers it (#1301).
mod op {
    pub(super) const DEBUG: u8 = 0;
    pub(super) const DISPLAY: u8 = 1;
    pub(super) const CLONE: u8 = 2;
    pub(super) const EQUAL: u8 = 3;
    pub(super) const HASH: u8 = 4;
    pub(super) const DEFAULT: u8 = 5;
    pub(super) const PARTIAL_ORDER: u8 = 6;
    pub(super) const ORDER: u8 = 7;
}

/// One question a stand-in's std trait asks (`__rawr_island_trait_v1`).
struct Asked<'a> {
    /// The marked type's path from the crate's root.
    owner: &'a str,
    op: u8,
    handle: u64,
    /// The other operand's handle, of an `eq` or a comparison.
    other: u64,
}

/// Answer what a stand-in's impl of a std trait asks of the program value
/// at `handle` (and `other`), by the impl of the type at `owner` the
/// program has, derived or written (#1301): its `Debug` or `Display` text,
/// a clone under a handle of its own, `eq`, a hash, a `Default` under a
/// handle of its own, `partial_cmp` or `cmp`. The reply starts with `0`
/// and holds the answer, or starts with `1` and holds a message to panic
/// with, or with `2` and the message of the program's panic, which this
/// printed, to unwind with (#1657). The value is borrowed as a `&self`
/// call borrows it.
#[unsafe(no_mangle)]
pub fn __rawr_island_trait_v1(owner: &str, op: u8, handle: u64, other: u64) -> Vec<u8> {
    let asked = Asked {
        owner,
        op,
        handle,
        other,
    };
    if current().is_some() {
        let _entry = crate::future::trampoline();
        if let Some(current) = current() {
            let program = &current.program;
            let caught = panic::Caught::default();
            let invoke = |function: &item::Value, arguments: &mut [Dynamic]| {
                program
                    .invoke(function, arguments)
                    .map_err(|error| caught.text(&error))
            };
            let reply = current
                .calls
                .ask(&asked, program.model(), &invoke)
                .unwrap_or_else(|message| failure(&message));
            return caught.reply(reply);
        }
    }
    if let Some((calls, shared)) = elsewhere() {
        let _entry = crate::future::entry();
        let caught = panic::Caught::default();
        let invoke = |function: &item::Value, arguments: &mut [Dynamic]| {
            shared
                .program
                .invoke(function, arguments)
                .map_err(|error| caught.text(&error))
        };
        let reply = calls
            .ask(&asked, shared.program.model(), &invoke)
            .unwrap_or_else(|message| failure(&message));
        return caught.reply(reply);
    }
    failure(&format!(
        "rawr: trait methods of `{owner}` were called with no program running"
    ))
}

/// The next item of the program's iterator native code holds under
/// `handle` as std's `Box<dyn Iterator<Item = T>>` (#1600), pulled one at a
/// time, so the program's iterator runs only as far as native code pulls.
/// The reply starts with `0` and holds the `Option` of the item, written
/// as `T` crosses, its native values moved to `natives`, or starts with `1`
/// and holds a message to panic with, or with `2` and the message of the
/// program's panic, which this printed, to unwind with (#1657).
#[unsafe(no_mangle)]
pub fn __rawr_island_next_v1(handle: u64, natives: &mut Natives) -> Vec<u8> {
    if current().is_some() {
        let _entry = crate::future::trampoline();
        if let Some(current) = current() {
            let program = &current.program;
            let caught = panic::Caught::default();
            let invoke = |function: &item::Value, arguments: &mut [Dynamic]| {
                program
                    .invoke(function, arguments)
                    .map_err(|error| caught.text(&error))
            };
            let step = |value: &mut Dynamic| {
                program
                    .next_item(value)
                    .map_err(|error| caught.failure(&error))
            };
            let pull = Pull {
                invoke: &invoke,
                step: &step,
            };
            let reply = current
                .calls
                .next(handle, program.model(), &pull, natives)
                .unwrap_or_else(|message| failure(&message));
            return caught.reply(reply);
        }
    }
    if let Some((calls, shared)) = elsewhere() {
        let _entry = crate::future::entry();
        let _arena = ARENA.get().map(|arena| arena());
        let caught = panic::Caught::default();
        let invoke = |function: &item::Value, arguments: &mut [Dynamic]| {
            shared
                .program
                .invoke(function, arguments)
                .map_err(|error| caught.text(&error))
        };
        let step = |value: &mut Dynamic| {
            shared
                .program
                .next_item(value)
                .map_err(|error| caught.failure(&error))
        };
        let pull = Pull {
            invoke: &invoke,
            step: &step,
        };
        let reply = calls
            .next(handle, shared.program.model(), &pull, natives)
            .unwrap_or_else(|message| failure(&message));
        return caught.reply(reply);
    }
    failure("rawr: a program's iterator was advanced with no program running")
}

/// End the call `borrow` gave `value`, the program value of `handle`: a
/// `&mut self` call's value goes back, a `&self` call's share ends.
fn put_kept(handle: u64, borrow: Borrow, value: Dynamic) {
    // A value whose object was dropped meanwhile is dropped once the table
    // is free again.
    let released = kept(|kept| {
        let Some(held) = kept.values.get_mut(&handle) else {
            return Some(value);
        };
        match borrow {
            Borrow::Shared => {
                held.readers = held.readers.saturating_sub(1);
                Some(value)
            }
            Borrow::Mutable => {
                held.value = Some(value);
                None
            }
        }
    });
    drop(released);
}

/// `text`, a `&'static str` the program gives native code, kept once per
/// text for as long as the program runs, as a literal is, in the process's
/// lasting pins (`scope::lasting`).
#[unsafe(no_mangle)]
pub fn __rawr_island_lasting_v1(text: &str) -> &'static str {
    crate::scope::lasting().text(text)
}

/// Register the native `main` to start: the shadow crate's island module
/// calls this from the program's Rawr `main`.
#[unsafe(no_mangle)]
pub fn __rawr_island_start_v1(entry: fn() -> i32) {
    if let Ok(mut start) = START.lock() {
        *start = Some(entry);
    }
}

/// Run one call of a marked function on this thread: `path` names it from
/// the crate root, `arguments` holds its header and values, `given` the
/// native values it takes by value, which the runner keeps, and `lent` what
/// native code lends the call (D558.3), as ratatui's `&mut Frame<'_>`: each
/// its key, its type's name, its place, and the accessors the generated
/// runner reaches it by, a mutable one only when it is lent `&mut`. Only
/// those accessors claim the key, and each place stays borrowed while the
/// call runs.
///
/// The reply starts with `0` and holds the result and each argument the
/// call could change, each native value among them moved to `natives`, or
/// starts with `1` and holds a message to panic with, or with `2` and the
/// message of the program's panic, which this printed at its place in
/// the program's files, to unwind with (#1657).
///
/// [`__rawr_scope_claim_v1`] and [`__rawr_scope_release_v1`] are what the
/// accessors claim a lend by.
#[unsafe(no_mangle)]
pub fn __rawr_island_call_v4(
    path: &str,
    arguments: &[u8],
    given: &mut [Option<Given>],
    lent: &[(
        std::any::TypeId,
        &'static str,
        *mut (),
        Option<crate::scope::Accessor>,
        crate::scope::Accessor,
    )],
    natives: &mut Natives,
) -> Vec<u8> {
    let lent = lent.iter().map(|&lent| Loan(lent)).collect::<Vec<_>>();
    if current().is_some() {
        // The generation offered last is admitted first, so this call
        // runs in it.
        let _entry = crate::future::trampoline();
        if let Some(current) = current() {
            return current.answer(path, arguments, given, &lent, natives);
        }
    }
    if let Some((calls, shared)) = elsewhere() {
        let _entry = crate::future::entry();
        // The call's native values live in an arena of its own, which
        // ends once its reply holds what it gives back.
        let _arena = ARENA.get().map(|arena| arena());
        let caught = panic::Caught::default();
        let invoke = |function: &item::Value, arguments: &mut [Dynamic]| {
            shared
                .program
                .invoke(function, arguments)
                .map_err(|error| caught.text(&error))
        };
        let call = Call {
            path,
            arguments,
            model: shared.program.model(),
            invoke: &invoke,
        };
        let reply = calls.answer(&call, given, &lent, natives);
        return caught.reply(reply);
    }
    failure(&format!(
        "rawr: `{path}` was called with no program running"
    ))
}

/// One argument a trampoline lends: its key, name, place and accessors.
#[derive(Clone, Copy)]
struct Loan(
    (
        std::any::TypeId,
        &'static str,
        *mut (),
        Option<crate::scope::Accessor>,
        crate::scope::Accessor,
    ),
);

/// Claim the lend `nonce` names under `key` for one access by a
/// trampoline's accessor, which ends it with [`__rawr_scope_release_v1`].
/// `Err` holds a [`crate::scope::Error`]'s code.
#[unsafe(no_mangle)]
pub fn __rawr_scope_claim_v1(
    nonce: u64,
    key: std::any::TypeId,
    shared: bool,
) -> Result<*mut (), u8> {
    crate::scope::claim(crate::scope::nonce(nonce), key, shared)
        .map(crate::scope::Claim::keep)
        .map_err(crate::scope::Error::code)
}

/// Let go of what native code borrowed of the marked value at `address`
/// whose type's name hashes to `ty`, which drops or moves out for good, so
/// rustc has ended every borrow of it (#1492). A drop while the kept values
/// are busy, inside a change of them, lets go of nothing.
#[unsafe(no_mangle)]
pub fn __rawr_island_unanchor_v1(address: u64, ty: u64) {
    // Dropped once the table is free again.
    let released = try_kept(|kept| kept.borrowed.remove(&Anchor { address, ty }));
    drop(released);
}

/// End an access [`__rawr_scope_claim_v1`] began.
#[unsafe(no_mangle)]
pub fn __rawr_scope_release_v1(nonce: u64, shared: bool) {
    crate::scope::end_claim(crate::scope::nonce(nonce), shared);
}

/// Make `program` the generation native calls run in, on this thread,
/// which owns the program from now on, and on every other thread. Async
/// steps run in it too (D513.3).
pub fn publish(program: crate::Shared<dyn program::Bound>) {
    MOVED.set(None);
    install(Current::new(program));
}

/// Make `current` the generation this thread's calls from native code
/// run in, and any thread's.
fn install(current: Current) {
    let current = Rc::new(current);
    crate::future::serve(current.clone());
    *ELSEWHERE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some((current.calls.clone(), current.shared.clone()));
    CURRENT.with(|slot| *slot.borrow_mut() = Some(current));
}

/// A generation installed while a marked `main`'s own frame may run on, as
/// a `main` that loops in script code does: the libraries its calls ran
/// with, and the ones and the runtime they run with now.
struct Moved {
    from: [crate::SharedModule; 2],
    to: [crate::SharedModule; 2],
    runtime: crate::Shared<crate::host::runtime::Registry>,
}

thread_local! {
    /// The generation installed last, until a marked `main`'s own frame
    /// follows it.
    static MOVED: RefCell<Option<Moved>> = const { RefCell::new(None) };
}

/// Move the frame evaluating a statement at `global`'s level to the
/// generation installed last, when it is a marked `main`'s own frame, or a
/// crate module's run from source with no program frame live but `main`'s
/// (D1141.3), that still runs with the libraries of the one before: its
/// next calls are entries (D553.1), so a `main` that loops in script code,
/// or a crate's loop that calls the program, calls the new code from its
/// next statement on, its locals as they were. The frames' own bodies are
/// the same, or the save restarted the program (D1141.2).
pub(crate) fn follow(
    global: &mut crate::eval::GlobalRuntimeState,
    caches: &mut crate::eval::Caches,
) {
    if !crate::future::outermost() || !crate::future::only_crate_frames() {
        return;
    }
    MOVED.with_borrow_mut(|moved| {
        let Some(Moved { from, to, runtime }) = moved.as_ref() else {
            return;
        };
        let mut followed = false;
        for library in &mut global.lib {
            if let Some(at) = from
                .iter()
                .position(|from| crate::Shared::ptr_eq(from, library))
            {
                *library = to[at].clone();
                followed = true;
            }
        }
        if !followed {
            return;
        }
        caches.rewind_fn_resolution_caches(0);
        if global.host_runtime.is_some() {
            global.host_runtime = Some(runtime.clone());
        }
        *moved = None;
    });
}

/// The future of the program's async `main`, which its runtime's entry
/// awaits (`__rawr_island_main_v1`).
static MAIN: Mutex<Option<crate::future::Future>> = Mutex::new(None);

/// Hold `future`, the Rawr `main`'s, for the native entry its runtime's
/// attribute carries (D513.4). The runner then runs that entry, from
/// [`take_entry`].
pub fn await_main(future: crate::future::Future) {
    if let Ok(mut main) = MAIN.lock() {
        *main = Some(future);
    }
}

/// The Rawr `main`'s future as the native entry awaits it: its status is
/// the process's, as `main`'s output gives Rust's (`program::Termination`),
/// and 101 when it fails.
#[unsafe(no_mangle)]
pub fn __rawr_island_main_v1() -> std::pin::Pin<Box<dyn std::future::Future<Output = i32> + Send>> {
    let Some(future) = MAIN.lock().ok().and_then(|mut main| main.take()) else {
        return Box::pin(async {
            eprintln!("rawr: the program's async `main` gave no future");
            101
        });
    };
    let mut script = future.into_script();
    // The entry's `block_on` polls this on the thread that owns the program
    // (D527): each poll runs the steps other threads queued, then `main`'s,
    // all in the runtime's context.
    Box::pin(std::future::poll_fn(move |cx| {
        crate::future::drive(cx.waker());
        let _entered = crate::future::enter();
        crate::future::drain();
        script.poll_output(cx).map(|output| match output {
            Ok(value) => {
                let ended = crate::program::Termination::of(value);
                if let Some(report) = ended.report() {
                    main_stderr(&format!("{report}\n"));
                }
                i32::from(ended.status())
            }
            Err(error) => {
                main_stderr(&main_panic(&error));
                101
            }
        })
    }))
}

/// What a program built by Cargo prints on stderr when its `main` fails
/// with `error`: a run-time failure is its panic on the main thread, as
/// Rust's panic hook prints it; rawr's own refusal to run it is its error.
pub fn main_failure(error: &program::Error) -> String {
    match error {
        program::Error::Evaluation { error, .. } => main_panic(error),
        error => format!("error: {error}\n"),
    }
}

/// Write `text`, what an async `main` ended with, to stderr, which the
/// run's session hears too when stderr is a terminal (#2319).
fn main_stderr(text: &str) {
    eprint!("{text}");
    #[cfg(unix)]
    crate::teller::tell(crate::Output::Stderr, text);
}

/// A future's failure from its function's `error`: a run-time failure as
/// it is, so a panic keeps its message and position; rawr's own refusal to
/// run the function by its text.
fn runtime_error(error: program::Error) -> Box<crate::EvalAltResult> {
    match error {
        program::Error::Evaluation { error, .. } => error,
        error => crate::future::error(error.to_string()),
    }
}

/// The panic of `main`'s run-time failure `error`, with Rust's note on
/// backtraces.
fn main_panic(error: &crate::EvalAltResult) -> String {
    match crate::diagnostic::located(error) {
        Some(report) => crate::diagnostic::panic(&report),
        None => format!("error: {}\n", crate::future::message(error)),
    }
}

/// Call the published generation's Rawr `fn main`. `None` when nothing is
/// published or it has no `main`.
pub fn invoke_main() -> Option<Result<Dynamic, program::Error>> {
    invoke_root(&*current()?.program, "main", &mut [])
}

/// Call the published generation's root function `name` with
/// `arguments`, as a call from native code into script code: the outermost
/// one first admits the generation offered last (D553.3). `None` when
/// nothing is published on this thread or its program has no such
/// function.
pub fn invoke(name: &str, arguments: &mut [Dynamic]) -> Option<Result<Dynamic, program::Error>> {
    let _entry = crate::future::entry();
    invoke_root(&*current()?.program, name, arguments)
}

/// The generation published on this thread, as bound to its runtime.
#[must_use]
pub fn program() -> Option<crate::Shared<dyn program::Bound>> {
    current().map(|current| current.program.clone())
}

/// Call `program`'s function `name` at its root package's crate root with
/// `arguments`. `None` when it has no such function. A `&mut` parameter
/// the call changes is changed in `arguments`.
fn invoke_root(
    program: &dyn program::Bound,
    name: &str,
    arguments: &mut [Dynamic],
) -> Option<Result<Dynamic, program::Error>> {
    let package = program.package();
    let function = program.items().find(|item| {
        let key = item.key();
        item.kind() == item::Kind::Function
            && key.package() == package
            && key.modules().is_empty()
            && key.name() == name
    })?;
    Some(program.invoke(function, arguments))
}

/// Check `value`, which native code gave back where a script type was
/// erased to [`crate::Value`] (D513.2), against the exact type `witness`
/// proves, in the generation published on this thread.
pub fn validate(witness: &crate::host::runtime::Witness, value: &Dynamic) -> Result<(), String> {
    let current = current().ok_or("no generation is published on this thread")?;
    let program = &current.program;
    witness
        .ty()
        .validate(value, program.model(), program.runtime())
        .map_err(|error| error.to_string())
}

/// `value`, a program value of a marked type the runner holds as its
/// mirror in rawr's copy of the crate, as a crate's generic takes it
/// (`Task<Message>`, #1249): written as a reply writes a marked function's
/// value, each native value it holds moved to the natives that come with
/// the bytes. `Err` names what can't cross.
pub fn mirror_out(value: &Dynamic) -> Result<(Vec<u8>, Natives), String> {
    let mut bytes = Vec::new();
    let mut natives = Natives::new();
    with_types(|model, _| model.island_write_in(value, None, &mut bytes, &mut natives, 0))?;
    Ok((bytes, natives))
}

/// The program value of a mirror native code gives back (#1249), which
/// [`mirror_out`]'s counterpart in rawr's copy of the crate wrote as
/// `bytes`, each native value it gives kept by the runner.
pub fn mirror_in(bytes: &[u8], given: &mut [Option<Given>]) -> Result<Dynamic, String> {
    with_types(|model, types| model.island_read(types, &[], given, None, &mut Reader { bytes }, 0))
}

/// `body` of the program value of a mirror native code lends a program
/// function by `&` (#1583), as a crate calls a style closure with its
/// `&Theme`: what rawr's copy of the crate wrote of it as a marked
/// function's `&` argument (`bytes`), its native parts and the value whole
/// lent where they are (`lent`, D841) while `body` runs, as a call from
/// native code lends them.
pub fn mirror_lent<R>(
    bytes: &[u8],
    given: &mut [Option<Given>],
    lent: &[(
        std::any::TypeId,
        &'static str,
        *mut (),
        Option<crate::scope::Accessor>,
        crate::scope::Accessor,
    )],
    body: impl FnOnce(Dynamic) -> R,
) -> Result<R, String> {
    let lent = lent.iter().map(|&lent| Loan(lent)).collect::<Vec<_>>();
    // What the read notes of the value's whole ends with its lends.
    let wholes = WHOLES.with_borrow(Vec::len);
    let output = lend_all(
        &lent,
        &mut Vec::with_capacity(lent.len()),
        Box::new(|lent| {
            let value = with_types(|model, types| {
                model.island_read(types, lent, given, None, &mut Reader { bytes }, 0)
            })?;
            Ok(body(value))
        }),
    );
    WHOLES.with_borrow_mut(|noted| noted.truncate(wholes));
    output
}

/// Note that native code lent `value`, a marked value read from a call's
/// arguments, whole by `whole` (#1484), as well as part by part. A value
/// none of whose parts is lent in place needs no note: it crosses whole by
/// the wire format.
pub(crate) fn lent_whole(value: &Dynamic, whole: crate::scope::Lent) {
    if let Some(part) = first_lent(value, 0) {
        WHOLES.with_borrow_mut(|wholes| wholes.push((part, whole)));
    }
}

/// Whether native code lent `value` whole to a running call, as a value of
/// some type ([`lent_whole_of`]).
#[must_use]
pub fn lends_whole(value: &Dynamic) -> bool {
    // Most calls run with no whole lent, and search nothing.
    if WHOLES.with_borrow(Vec::is_empty) {
        return false;
    }
    first_lent(value, 0).is_some_and(|part| {
        WHOLES.with_borrow(|wholes| wholes.iter().any(|(first, _)| *first == part))
    })
}

/// The lend of `value`, a marked value of the mirror `T` native code lent
/// a running call whole (#1484): native code's own `&T`, which the call
/// gives back to native code that takes the value by reference, as rustc
/// reborrows it. `None` when native code lent no such `T`, or its lend has
/// ended.
#[must_use]
pub fn lent_whole_of<T: 'static>(value: &Dynamic) -> Option<crate::scope::Lent> {
    if WHOLES.with_borrow(Vec::is_empty) {
        return None;
    }
    let part = first_lent(value, 0)?;
    WHOLES.with_borrow(|wholes| {
        wholes
            .iter()
            .rev()
            .filter(|(first, _)| *first == part)
            .map(|(_, whole)| *whole)
            .find(|whole| {
                // The trampoline made this accessor for a `T`'s place.
                whole
                    .accessor::<fn(u64, &mut dyn FnMut(&T)) -> Result<(), u8>>(false)
                    .is_ok()
                    && crate::scope::place(whole.nonce()).is_some()
            })
    })
}

/// The lend of the first native part `value` holds lent in place, searched
/// field by field.
fn first_lent(value: &Dynamic, depth: usize) -> Option<crate::scope::Nonce> {
    if depth > 64 {
        return None;
    }
    let depth = depth + 1;
    match &value.0 {
        crate::types::dynamic::Union::Struct(value, ..) => value
            .fields()
            .iter()
            .find_map(|field| first_lent(field, depth)),
        crate::types::dynamic::Union::Enum(value, ..) => value
            .payload()
            .iter()
            .find_map(|item| first_lent(item, depth)),
        crate::types::dynamic::Union::Array(items, ..) => {
            items.iter().find_map(|item| first_lent(item, depth))
        }
        crate::types::dynamic::Union::Shared(cell, ..) => {
            first_lent(&crate::func::shared_read(cell), depth)
        }
        crate::types::dynamic::Union::Variant(..) => {
            if let Some(lent) = value.read_lock::<crate::scope::Lent>() {
                return Some(lent.nonce());
            }
            let option = value.read_lock::<crate::option::Value>()?;
            match &*option {
                Some(inner) => first_lent(inner, depth),
                None => None,
            }
        }
        _ => None,
    }
}

/// `text`, read from a call's arguments, is one the receiver holds when
/// the call notes them: a `&str` its method gives may be in it, as
/// `&self.0` of an `Id(String)` is.
pub(crate) fn read_text(text: &ImmutableString) {
    TEXTS.with_borrow_mut(|texts| {
        if let Some(texts) = texts {
            texts.push(text.clone());
        }
    });
}

/// Where `text` starts in `held`, when it is a part of that very text, as
/// `&self.0` is of the receiver's: by address, never by what it reads.
fn start_in(held: &str, text: &str) -> Option<usize> {
    let start = held.as_ptr().addr();
    let at = text.as_ptr().addr();
    let offset = at.checked_sub(start)?;
    (offset + text.len() <= held.len()).then_some(offset)
}

/// `read` of the published generation's model and its crate's script
/// types: on the thread that owns the program, or the one published last.
fn with_types<R>(
    read: impl FnOnce(&program::model::Model, &program::model::island::Types) -> Result<R, String>,
) -> Result<R, String> {
    if let Some(current) = current() {
        return read(current.program.model(), &current.calls.types);
    }
    if let Some((calls, shared)) = elsewhere() {
        return read(shared.program.model(), &calls.types);
    }
    Err("no program is published on this thread".to_owned())
}

/// The entry the program registered for the thread that owns it to run:
/// its native `main` (D501), or the runtime entry an async `main` gave
/// (D513.4), whose `block_on` drives the program (D527).
pub fn take_entry() -> Option<fn() -> i32> {
    START.lock().ok().and_then(|mut start| start.take())
}

/// What [`lend_all`] runs once its lends are made, with the script values
/// that stand for them.
type Lending<'b, R> = Box<dyn FnOnce(&[crate::scope::Lent]) -> R + 'b>;

/// Run `body` with each of `lent` lent, outermost first, and the script
/// values that stand for them. Every lend ends before this returns.
fn lend_all<R>(lent: &[Loan], values: &mut Vec<crate::scope::Lent>, body: Lending<'_, R>) -> R {
    let Some((Loan((key, name, place, mutable, shared)), rest)) = lent.split_first() else {
        return body(values);
    };
    // SAFETY: the trampoline that made this call made `place` from its
    // argument's borrow for the call (`Call::lend`), on this thread, which
    // runs the call. The reply is made inside this lend, and only its
    // accessors claim `key`, reading the place as the type it is.
    unsafe {
        crate::scope::lend_raw(*key, *place, mutable.is_some(), |nonce| {
            values.push(crate::scope::Lent::new(
                nonce,
                name,
                *mutable,
                Some(*shared),
            ));
            lend_all(rest, values, body)
        })
    }
}

fn current() -> Option<Rc<Current>> {
    CURRENT.with(|slot| slot.borrow().clone())
}

/// The free function at `path` of the generation published on this
/// thread, as a callable native code holds, for a test.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn callable(path: &str) -> Option<crate::future::Callable> {
    let current = current()?;
    let function = current.calls.items.get(&(false, path.to_owned()))?.clone();
    Some(crate::future::Callable::of_item(
        function,
        current.shared.clone(),
    ))
}

fn failure(message: &str) -> Vec<u8> {
    let mut reply = Vec::with_capacity(1 + message.len());
    reply.push(1);
    reply.extend_from_slice(message.as_bytes());
    reply
}

/// One published generation, on the thread that owns the program.
struct Current {
    program: crate::Shared<dyn program::Bound>,
    shared: Arc<Shared>,
    calls: Arc<Calls>,
}

/// What a generation's calls from native code look up, found once: each
/// function by whether it belongs to a type, and its path, and the crate's
/// script types.
struct Calls {
    items: HashMap<(bool, String), item::Value>,
    types: program::model::island::Types,
    /// What each native value a function takes by value is attested as.
    inputs: HashMap<(bool, String), Box<[Option<program::model::island::Part>]>>,
}

/// One call from native code: the function's path and the arguments its
/// trampoline wrote, with the generation's model and how it invokes a
/// function.
struct Call<'a> {
    path: &'a str,
    arguments: &'a [u8],
    model: &'a program::model::Model,
    invoke: &'a Invoke<'a>,
}

/// How a generation invokes one of its functions with its arguments.
type Invoke<'a> = dyn Fn(&item::Value, &mut [Dynamic]) -> Result<Dynamic, String> + 'a;

/// How native code's pull of a program iterator runs the program: a marked
/// type's `next` by `invoke`, and a runtime iterator's step by `step`.
struct Pull<'a> {
    invoke: &'a Invoke<'a>,
    step: &'a (dyn Fn(&mut Dynamic) -> Result<Option<Dynamic>, String> + 'a),
}

impl crate::future::Host for Current {
    fn invoke(
        &self,
        function: &item::Value,
        arguments: &mut [Dynamic],
    ) -> crate::RawrResultOf<Dynamic> {
        self.program
            .invoke(function, arguments)
            .map_err(runtime_error)
    }

    fn share(&self) -> Option<crate::future::Program> {
        Some(self.shared.clone() as crate::future::Program)
    }
}

/// `program` as any thread may use it, with each script type's own
/// `Clone` found once, as a test calls it.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn shared(program: crate::Shared<dyn program::Bound>) -> crate::future::Program {
    share(program)
}

/// `program` as any thread may use it, with each script type's own
/// `Clone` found once.
fn share(program: crate::Shared<dyn program::Bound>) -> Arc<Shared> {
    let methods = |name: &str| {
        program
            .items()
            .filter(|item| item.kind() == item::Kind::Method && item.key().name() == name)
            .filter_map(|item| Some((item.key().owner()?.clone(), item.clone())))
            .collect::<HashMap<_, _>>()
    };
    let clones = methods("Clone::clone");
    let equals = methods("PartialEq::eq");
    // `impl PartialOrd for T` is keyed by its `Rhs`, `T` itself
    // (`PartialOrd<Rank>::partial_cmp`): an order with another type is no
    // order of two values of `T`.
    let partial_orders = program
        .items()
        .filter(|item| item.kind() == item::Kind::Method)
        .filter_map(|item| {
            let owner = item.key().owner()?;
            let rhs = item
                .key()
                .name()
                .strip_prefix("PartialOrd")?
                .strip_suffix("::partial_cmp")?;
            let own = match owner {
                type_def::Identity::Script(script) => {
                    rhs.is_empty()
                        || rhs
                            .strip_prefix('<')
                            .and_then(|rhs| rhs.strip_suffix('>'))
                            .is_some_and(|rhs| {
                                rhs == script.name()
                                    || rhs
                                        .strip_prefix(script.name())
                                        .is_some_and(|rest| rest.starts_with('<'))
                            })
                }
                type_def::Identity::Host(_) => rhs.is_empty(),
            };
            own.then(|| (owner.clone(), item.clone()))
        })
        .collect::<HashMap<_, _>>();
    let orders = methods("Ord::cmp");
    let displays = methods("Display::fmt");
    let defaults = program
        .items()
        .filter(|item| {
            item.kind() == item::Kind::AssociatedFunction && item.key().name() == "Default::default"
        })
        .filter_map(|item| match item.key().owner()? {
            type_def::Identity::Script(owner) => {
                let mut path = owner.modules().join("::");
                if !path.is_empty() {
                    path.push_str("::");
                }
                path.push_str(owner.name());
                // Keyed as the runner names the type (`crossing_path`).
                Some((program.model().crossing_path(&path), item.clone()))
            }
            type_def::Identity::Host(_) => None,
        })
        .collect();
    let members = program
        .items()
        .filter(|item| {
            matches!(
                item.kind(),
                item::Kind::Method | item::Kind::AssociatedFunction
            ) && item.key().name().contains("::")
        })
        .filter_map(|item| match item.key().owner()? {
            type_def::Identity::Script(owner) => {
                let mut path = owner.modules().join("::");
                if !path.is_empty() {
                    path.push_str("::");
                }
                path.push_str(owner.name());
                let mut path = program.model().crossing_path(&path);
                path.push_str("::");
                path.push_str(item.key().name());
                Some((path, item.clone()))
            }
            type_def::Identity::Host(_) => None,
        })
        .collect();
    let layouts = layouts(program.items());
    Arc::new(Shared {
        program,
        clones,
        equals,
        partial_orders,
        orders,
        displays,
        defaults,
        members,
        layouts,
    })
}

/// The script type of `value`, a script struct or enum.
pub(crate) fn script_identity(value: &Dynamic) -> Option<&type_def::Identity> {
    match &value.0 {
        crate::types::dynamic::Union::Struct(value, ..) => Some(value.identity()),
        crate::types::dynamic::Union::Enum(value, ..) => Some(value.identity()),
        _ => None,
    }
}

/// The function that writes a lifted closure, by its path, or a method's
/// owner and name: its closures are named `{name}{closure#N}`. `None` for
/// any other item.
fn enclosing(key: &item::Key) -> Option<String> {
    let mut path = key.to_string();
    let at = path.find("{closure#")?;
    path.truncate(at);
    Some(path)
}

/// The closures each function writes, in key order, found once for a
/// generation.
fn layouts<'a>(
    items: impl Iterator<Item = &'a item::Value>,
) -> HashMap<String, Box<[item::Value]>> {
    let mut layouts = HashMap::<String, Vec<item::Value>>::new();
    for item in items {
        if let Some(enclosing) = enclosing(item.key()) {
            layouts.entry(enclosing).or_default().push(item.clone());
        }
    }
    layouts
        .into_iter()
        .map(|(enclosing, mut closures)| {
            closures.sort_by(|a, b| a.key().cmp(b.key()));
            (enclosing, closures.into_boxed_slice())
        })
        .collect()
}

/// Whether two generations' closures of one function are numbered alike:
/// the same keys, in order (D553.5). A closure inserted before another
/// renumbers it, and the other's body would run a sibling's. A sibling
/// whose own signature or captures changed under the same key is no
/// concern of a held closure's: native code holds only the held one, whose
/// own item is compared apart, and the sibling takes its new body with the
/// generation, as `run#1{closure#3}` of iced's from-source `run` does once
/// a save settles its types differently (#2698).
fn same_closures(one: Option<&[item::Value]>, other: Option<&[item::Value]>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(a, b)| a.key() == b.key())
        }
        _ => false,
    }
}

/// The first part in which two generations' items `was` and `now` differ
/// as [`item::Value::same_item`] compares them, and both parts' text, for
/// a verbose report of why a held closure's function changed (#2698).
/// `None` when they are the same item.
fn difference(was: &item::Value, now: &item::Value) -> Option<(&'static str, String, String)> {
    let part = |name, left: &dyn std::fmt::Debug, right: &dyn std::fmt::Debug| {
        Some((name, format!("{left:?}"), format!("{right:?}")))
    };
    if was.key() != now.key() {
        return part("key", was.key(), now.key());
    }
    if was.kind() != now.kind() {
        return part("kind", &was.kind(), &now.kind());
    }
    if was.owner() != now.owner() {
        return part("owner", &was.owner(), &now.owner());
    }
    if was.receiver() != now.receiver() {
        return part("receiver", &was.receiver(), &now.receiver());
    }
    if was.signature() != now.signature() {
        return Some((
            "signature",
            was.signature().written(),
            now.signature().written(),
        ));
    }
    if was.capabilities() != now.capabilities() {
        return part("capabilities", was.capabilities(), now.capabilities());
    }
    None
}

/// The crate root's `fn main`, from `fn` to its closing brace, without its
/// comments and with each run of whitespace one space: an edit that only
/// moves or reflows it changes nothing. The closures it writes are part of
/// it, so an edit to one restarts too. `None` without a `fn main`.
fn main_text(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let start = (0..bytes.len()).find(|&at| {
        text.is_char_boundary(at)
            && text[at..].starts_with("fn")
            && (at == 0 || !is_ident(bytes[at - 1]))
            && text[at + 2..].trim_start().starts_with("main")
            && text[at + 2..].trim_start()[4..]
                .trim_start()
                .starts_with(['(', '<'])
            && bytes.get(at + 2).is_some_and(u8::is_ascii_whitespace)
    })?;
    let mut output = String::new();
    let mut depth = 0_usize;
    let mut at = start;
    let mut space = false;
    while at < bytes.len() {
        let rest = &text[at..];
        let byte = bytes[at];
        let skip = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.find("*/").map_or(rest.len(), |end| end + 4)
        } else {
            0
        };
        if skip > 0 {
            space = true;
            at += skip;
            continue;
        }
        if byte.is_ascii_whitespace() {
            space = true;
            at += 1;
            continue;
        }
        if space && !output.is_empty() {
            output.push(' ');
        }
        space = false;
        let length = if byte == b'"' || (byte == b'r' && rest[1..].starts_with(['"', '#'])) {
            // A string: its text counts as it is.
            let hashes = rest[usize::from(byte == b'r')..]
                .bytes()
                .take_while(|&b| b == b'#')
                .count();
            let open = usize::from(byte == b'r') + hashes + 1;
            if byte == b'r' || hashes > 0 {
                let close = format!("\"{}", "#".repeat(hashes));
                rest[open..]
                    .find(&close)
                    .map_or(rest.len(), |end| open + end + close.len())
            } else {
                let mut end = 1;
                while end < rest.len() && bytes[at + end] != b'"' {
                    end += if bytes[at + end] == b'\\' { 2 } else { 1 };
                }
                (end + 1).min(rest.len())
            }
        } else if byte == b'\'' && rest[1..].starts_with('\\') {
            rest[2..].find('\'').map_or(rest.len(), |end| end + 3)
        } else if byte == b'\'' && rest[1..].chars().nth(1) == Some('\'') {
            1 + rest[1..].chars().next().map_or(0, char::len_utf8) + 1
        } else {
            rest.chars().next().map_or(1, char::len_utf8)
        };
        output.push_str(&rest[..length]);
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(output);
                }
            }
            _ => {}
        }
        at += length;
    }
    Some(output)
}

/// Why `next`, the generation a save compiled, can't replace `running`'s
/// while a marked `main` runs (D553.6), in one line for `rawr run` to
/// restart with. `None` when it swaps in: a body edit, or a new function
/// or type.
///
/// - A script type that was removed while a live value of it is held:
///   the running program's state, a value native code holds as a handle,
///   a pending task or a captured closure (#1746), or a static the value
///   its first read made (#2519). A crate type run from source is
///   never removed by what the program names, as the runner carries it
///   (D1165): one missing is rawr's fault, said as such. One whose
///   fields or variants changed is left to [`admit`], which rewrites its
///   live values in place or says why it can't (#2026), and checks again
///   with the callables native code holds. Its derives aren't its
///   representation: a new derive swaps in. A type native code names
///   rebuilds by the island's shape instead (D932).
/// - A callable a marked `main`'s own frame gave native code, which no
///   longer rebinds: `main` never runs again to give a new one.
/// - A program that never reached a point that admits a generation: an
///   outermost call from native code into script code, a step of an async
///   body that its executor polls among them. Nothing would run the new
///   generation.
/// - An async function a suspended future waits in, whose body changed:
///   its frame can't resume in the new body, and runs it from its start
///   only in a fresh program (#2117).
#[must_use]
pub fn refusal(running: &Facts<'_>, next: &Next<'_>) -> Option<String> {
    // A type a live value holds that the save changed the fields of is
    // left to the admission, which rewrites the value (#2026). A static the
    // candidate doesn't declare alike is a new one, and holds no value
    // that lives on (#2519).
    let departed = crate::place::statics::apart(
        || next.ast.kept_statics(),
        || {
            let reason = departure(running.schemas, next.facts.schemas, |identity, schema| {
                (schema.is_none() && crate::types::nominal::census::holds(identity))
                    .then_some(Hold::Value)
            });
            (reason, crate::place::statics::After::Restore)
        },
    );
    if let Some(reason) = departed {
        return Some(reason);
    }
    if !crate::future::admits() {
        return Some("the source changed".to_owned());
    }
    // `main` runs once: an edit to it would need it to run again.
    if main_text(running.entry) != main_text(next.facts.entry) {
        return Some("`main` changed".to_owned());
    }
    if let Some(reason) = suspension(
        |key| next.machines.get(key).copied(),
        |key| {
            next.asynchronous
                .iter()
                .any(|function| function.writes(key))
        },
    ) {
        return Some(reason);
    }
    let held = crate::future::held();
    if held.is_empty() {
        return None;
    }
    let items = next
        .items
        .iter()
        .map(|item| (item.key(), *item))
        .collect::<HashMap<_, _>>();
    let closures = layouts(next.items.iter().copied());
    for (function, program) in held {
        let key = function.key();
        let same = items.get(key).is_some_and(|next| next.same_item(&function))
            && enclosing(key).is_none_or(|enclosing| {
                same_closures(
                    closures.get(&enclosing).map(|closures| &**closures),
                    program.closures(key),
                )
            });
        if !same {
            // Under `RAWR_VERBOSE`, which part differs (#2698).
            if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                let next = items.get(key);
                let enclosing = enclosing(key);
                let (before, after) = (
                    program.closures(key).map_or(0, <[_]>::len),
                    enclosing
                        .as_ref()
                        .and_then(|enclosing| closures.get(enclosing))
                        .map_or(0, |closures| closures.len()),
                );
                // The held item's own part that differs, and how.
                if let Some((part, left, right)) = next.and_then(|next| difference(&function, next))
                {
                    eprintln!(
                        "rawr: held `{}` differs in its {part}: {left} then {right}",
                        key.name()
                    );
                }
                // The first of the function's closures that differs, and how.
                if let (Some(held), Some(next)) = (
                    program.closures(key),
                    enclosing
                        .as_ref()
                        .and_then(|enclosing| closures.get(enclosing)),
                ) {
                    for (was, now) in held.iter().zip(next.iter()) {
                        if let Some((part, left, right)) = difference(was, now) {
                            eprintln!(
                                "rawr: held `{}`'s sibling `{}` differs in its {part}: {left} then {right}",
                                key.name(),
                                was.key().name()
                            );
                            break;
                        }
                    }
                }
                eprintln!(
                    "rawr: held `{}`: {}; its function's closures {before} then {after}",
                    key.name(),
                    match next {
                        None => "the new generation has no item of its key",
                        Some(next) if !next.same_item(&function) => {
                            "its signature, owner or captures changed"
                        }
                        Some(_) => "the item is the same",
                    },
                );
            }
            let name = key.name();
            return Some(match name.find("{closure#") {
                Some(at) => format!("a closure `{}` gave native code changed", &name[..at]),
                None => format!("`{name}`, which `main` gave native code, changed"),
            });
        }
    }
    None
}

/// Why a generation can't resume each suspended future: the body of an
/// async function one waits in changed, or went. `machine_body` gives the
/// generation's body hash of a step, and `in_async_fn` whether an
/// `async fn` writes it. Of the bodies that changed, it names the
/// innermost: a body another awaits first suspends after the one awaiting
/// it.
fn suspension(
    machine_body: impl Fn(&crate::item::Key) -> Option<u64>,
    in_async_fn: impl Fn(&crate::item::Key) -> bool,
) -> Option<String> {
    crate::future::suspended()
        .into_iter()
        .rev()
        .find(|(step, body)| machine_body(step.key()) != Some(*body))
        .map(|(step, _)| {
            let key = step.key();
            let name = key.name();
            let at = name.find("{closure#").unwrap_or(name.len());
            let function = &name[..at];
            // An `async fn`'s body is one of its closures, as Rust
            // desugars it; any other is an async block.
            if at == name.len() || in_async_fn(key) {
                format!("`{function}`, which a suspended future waits in, changed")
            } else {
                format!(
                    "an async block in `{function}`, which a suspended future waits in, changed"
                )
            }
        })
}

/// Why a generation can't run on under the live frames of crate modules
/// run from source, `frames` by their functions' names and arities, as
/// `from`, the running generation's functions, holds them (D1141.2): the
/// lowering of one changed in `to`, the next's, or went, as a program
/// type's associated type an instance reads changes it. A frame runs on
/// in the body it started in, so its lowering must be the same. Of the
/// frames that changed, it names the outermost.
fn crate_frame_changed(
    frames: &[(ImmutableString, usize)],
    from: &crate::SharedModule,
    to: &crate::SharedModule,
) -> Option<String> {
    frames.iter().find_map(|(name, arity)| {
        // No instance switches between native and interpreted within a
        // runner (D1141.2, check 4): a crate frame's function is a crate
        // module's in the next generation too, where it has one.
        assert!(
            to.get_script_fn(name, *arity)
                .is_none_or(|function| function.crate_frame),
            "`{}` switched from interpreted to native within a runner",
            crate::naming::function_display_name(name)
        );
        let body = |library: &crate::SharedModule| {
            library
                .get_script_fn(name, *arity)
                .map(|function| crate::eval::machine::body_hash(function))
        };
        let same = body(from).is_some_and(|before| body(to) == Some(before));
        // Under `RAWR_VERBOSE`, the first statement that differs (#2698).
        if !same && std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            let cut = |text: String| text.chars().take(6000).collect::<String>();
            match (from.get_script_fn(name, *arity), to.get_script_fn(name, *arity)) {
                (Some(was), Some(now)) => {
                    if let Some((left, right)) = crate::eval::machine::body_difference(was, now) {
                        eprintln!(
                            "rawr: live frame `{name}` differs in its lowering:\n  was {}\n  now {}",
                            cut(left),
                            cut(right)
                        );
                    }
                }
                (_, None) => eprintln!("rawr: live frame `{name}` has no lowering in the next generation"),
                (None, _) => eprintln!("rawr: live frame `{name}` had no lowering"),
            }
        }
        (!same).then(|| {
            format!(
                "`{}`, which a live frame of a crate runs from source, changed its lowering",
                crate::naming::function_display_name(name)
            )
        })
    })
}

/// The path of `identity` when a generation of `form` waits for it: a
/// flip's next generation runs natively the crate type run from source
/// that `identity` is, which it no longer has (`missing`), while a value
/// of it lives or a held callable can make one (`held`). A program type,
/// or a crate type the next generation still runs from source, never
/// waits: the census and migration answer for it (D1148.3).
fn flip_waits(
    form: Form,
    identity: &type_def::Identity,
    missing: bool,
    held: bool,
) -> Option<String> {
    (form == Form::Flips && missing && held)
        .then(|| from_crate(identity))
        .flatten()
}

/// The path of `identity` when it is a crate type run from source, whose
/// module is a crate module's (D1165.3).
fn from_crate(identity: &type_def::Identity) -> Option<String> {
    let type_def::Identity::Script(key) = identity else {
        return None;
    };
    let module = key.modules().first()?;
    crate::naming::is_name(module).then(|| {
        key.modules()
            .iter()
            .map(ImmutableString::as_str)
            .chain([key.name()])
            .collect::<Vec<_>>()
            .join("::")
    })
}

/// What still depends on a script type a save removed or changed the
/// fields of (#1746).
enum Hold {
    /// A value of it lives.
    Value,
    /// A callable native code holds, which won't rebind in the new
    /// generation, runs code that makes the old type.
    Code,
}

/// Why `next` can't replace `current` for a script type `current` has
/// and `next` removed or changed the fields of, which `hold` says still
/// depends on it: given the type and its schema in `next`. A removed type
/// is named first, as a type whose fields hold it changed only because it
/// went. `None` when nothing depends on any.
fn departure(
    current: &program::schema::Manifest,
    next: &program::schema::Manifest,
    mut hold: impl FnMut(&type_def::Identity, Option<&program::schema::Fingerprint>) -> Option<Hold>,
) -> Option<String> {
    let path = |key: &type_def::Key| {
        key.modules()
            .iter()
            .map(ImmutableString::as_str)
            .chain([key.name()])
            .collect::<Vec<_>>()
            .join("::")
    };
    let mut changed = None;
    for (identity, fingerprint) in current.iter() {
        let type_def::Identity::Script(key) = identity else {
            continue;
        };
        let schema = next.get(identity);
        if schema.is_some_and(|schema| schema.same_representation(fingerprint)) {
            continue;
        }
        let Some(held) = hold(identity, schema) else {
            continue;
        };
        // A crate type run from source is never removed by what the
        // program names: the runner carries it (D1165.1, D1165.3). One a
        // save still lacks is rawr's fault, never the program's.
        let from_crate = key
            .modules()
            .first()
            .is_some_and(|module| crate::naming::is_name(module));
        match (schema, held) {
            (Some(_), held) => {
                changed.get_or_insert((key, held));
            }
            (None, Hold::Value) if from_crate => {
                return Some(format!(
                    "`{}` is missing from the reloaded program while values of it are still in \
                     use (this is a bug in rawr)",
                    path(key)
                ));
            }
            (None, Hold::Code) if from_crate => {
                return Some(format!(
                    "`{}` is missing from the reloaded program while a closure passed to a \
                     dependency can still create it (this is a bug in rawr)",
                    path(key)
                ));
            }
            (None, Hold::Value) => {
                return Some(format!(
                    "`{}` was removed while values of it are still in use",
                    path(key)
                ));
            }
            (None, Hold::Code) => {
                return Some(format!(
                    "`{}` was removed while a closure passed to a dependency can still create one",
                    path(key)
                ));
            }
        }
    }
    changed.map(|(key, held)| match held {
        Hold::Value => format!(
            "`{}` changed its fields while values of it are still in use",
            path(key)
        ),
        Hold::Code => format!(
            "`{}` changed its fields while a closure passed to a dependency can still create \
             the old version",
            path(key)
        ),
    })
}

/// The status a runner ends with when [`admit`] refuses a generation it
/// committed, having said why: `rawr run` starts the program again, with
/// the new code (#1746).
pub const REFUSED: i32 = 75;

/// What [`admit`] did with a generation committed beside the running one.
#[must_use]
pub enum Admission {
    /// It runs now. `Some` says how the live values of the types it
    /// changed took their new fields, in one line (#2026).
    Admitted(Option<String>),
    /// It can't replace the running generation, which stays, for this
    /// reason.
    Refused(String),
    /// It can't replace the running generation yet, for this reason: a
    /// call on another thread has a live value its migration rewrites
    /// (D1164). The caller admits the generation again at the next
    /// admission point ([`crate::future::defer`]), with the program's state
    /// kept.
    Waiting(String),
}

impl std::fmt::Debug for Admission {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Admitted(report) => formatter.debug_tuple("Admitted").field(report).finish(),
            Self::Refused(reason) => formatter.debug_tuple("Refused").field(reason).finish(),
            Self::Waiting(reason) => formatter.debug_tuple("Waiting").field(reason).finish(),
        }
    }
}

/// Why a generation can't replace the running one ([`admission`]).
enum Blocked {
    /// Not in this process.
    Refuses(String),
    /// Not yet: the next admission point may find it can.
    Waits(String),
}

/// Admit `program`, a generation committed beside the running one, at
/// the outermost entry from native code on the thread that owns the
/// program (D553.3), where no call of the running generation is under
/// way on it. A type the save removed or changed the fields of is checked
/// again here, as values made since its compile may hold it (#1746): no
/// value of a removed one may live, and no callable native code holds
/// that won't rebind in `program` may run code that makes either. Each
/// live value of a type whose fields changed is rewritten in place to the
/// new fields (#2026), or the generation is refused when one can't be. A
/// future that suspended since the compile is checked too: it can't
/// resume in a body that changed (#2117).
pub fn admit(program: crate::Shared<dyn program::Bound>) -> Admission {
    admit_as(program, Form::Kept)
}

/// [`admit`] `program`, a generation that runs crate instances natively
/// that the running one runs from source, from a piece grown since
/// (D1148.3, D1149): one representation for each, changed only here, for
/// the whole set at once. It waits while a value of a crate type the set
/// runs from source lives, or a held callable can make one, or a frame of
/// one runs: frames in flight finish in their form, and the set flips once
/// its census is zero. Program types never flip.
pub fn admit_flipping(program: crate::Shared<dyn program::Bound>) -> Admission {
    admit_as(program, Form::Flips)
}

/// Whether a generation keeps the running one's representation of each
/// crate instance, or flips a set of them from source to native.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Kept,
    Flips,
}

fn admit_as(program: crate::Shared<dyn program::Bound>, form: Form) -> Admission {
    let next = Current::new(program);
    let mut migrated = None;
    if let Some(running) = CURRENT.with(|slot| slot.borrow().clone()) {
        // A static `next` doesn't declare alike is a new one: the old one's
        // value holds no type, and drops once `next` is admitted (#2519).
        let admitted = crate::place::statics::apart(
            || next.program.kept_statics(),
            || match admission(&running, &next, form) {
                Ok(report) => (Ok(report), crate::place::statics::After::Release),
                Err(reason) => (Err(reason), crate::place::statics::After::Restore),
            },
        );
        match admitted {
            Ok(report) => migrated = report,
            Err(Blocked::Refuses(reason)) => return Admission::Refused(reason),
            Err(Blocked::Waits(reason)) => return Admission::Waiting(reason),
        }
        replaced(&running, &next);
    }
    install(next);
    crate::future::admitted();
    crate::future::swapped();
    Admission::Admitted(migrated)
}

/// Whether `next` may replace `running`: `Ok` with what the migration of
/// the live values of a type whose fields changed did, or `Err` with why
/// it can't replace it, now or in this process.
fn admission(running: &Current, next: &Current, form: Form) -> Result<Option<String>, Blocked> {
    let kept = crate::future::kept();
    let mut changed = Vec::new();
    // The first crate type a flip runs natively that something still
    // holds in its from-source form: the flip waits for it (D1148.3).
    let mut flipping = None;
    let old = running.program.schemas();
    let reason = departure(old, next.program.schemas(), |identity, schema| {
        let makes = kept.iter().any(|(function, program)| {
            !crate::future::Remote::rebinds(&*next.shared, function, program.as_ref())
                && program.makes(identity).is_some_and(|made| {
                    schema.is_none_or(|schema| !made.same_representation(schema))
                })
        });
        let holds = crate::types::nominal::census::holds(identity);
        if let Some(path) = flip_waits(form, identity, schema.is_none(), holds || makes) {
            flipping.get_or_insert(path);
            return None;
        }
        if !holds {
            return makes.then_some(Hold::Code);
        }
        // Old code could make the old shape again after a rewrite.
        if schema.is_none() || makes {
            return Some(Hold::Value);
        }
        changed.push(identity.clone());
        None
    });
    if let Some(reason) = reason {
        return Err(Blocked::Refuses(reason));
    }
    if let Some(path) = flipping {
        return Err(Blocked::Waits(format!(
            "`{path}`, which the program's calls move to native code, still has a value \
             run from source"
        )));
    }
    let program = &next.program;
    if let Some(reason) = suspension(
        |key| program.machine_body(key),
        |key| program.in_async_fn(key),
    ) {
        return Err(Blocked::Refuses(reason));
    }
    let [from, _] = running.program.libraries();
    let [to, _] = program.libraries();
    if let Some(reason) = crate_frame_changed(&crate::future::crate_frames(), from, to) {
        // A frame in flight finishes in its form before a flip (D1148.3).
        if form == Form::Flips {
            return Err(Blocked::Waits(reason));
        }
        return Err(Blocked::Refuses(reason));
    }
    // A crate frame on another thread that outlived the last save is a
    // long-lived loop: it can't run on in its own generation (D1141.4).
    if let Some(name) = crate::future::outliving_other() {
        return Err(Blocked::Refuses(format!(
            "`{}`, which a crate runs from source on another thread, outlived a save",
            crate::naming::function_display_name(&name)
        )));
    }
    if changed.is_empty() {
        return Ok(None);
    }
    migrate(running, next, &changed)
}

/// Note that `next` replaces `running`, for a marked `main`'s own frame
/// to follow ([`follow`]). A frame that hasn't followed the generation
/// before runs with the libraries of the one it followed last.
fn replaced(running: &Current, next: &Current) {
    let libraries = |current: &Current| current.program.libraries().map(Clone::clone);
    let to = libraries(next);
    succeed(&libraries(running), &to);
    let from = MOVED
        .take()
        .map_or_else(|| libraries(running), |moved| moved.from);
    MOVED.set(Some(Moved {
        from,
        to,
        runtime: next.program.runtime().clone(),
    }));
}

/// A library a replaced generation ran with, which a value may still
/// hold, and the library at its place in the generation current now.
struct Succession {
    replaced: std::sync::Weak<crate::Module>,
    current: crate::SharedModule,
}

thread_local! {
    /// The libraries of every replaced generation a value still holds.
    static SUCCEEDED: RefCell<Vec<Succession>> = const { RefCell::new(Vec::new()) };
}

/// Note that `to` replaces `from`, library by library: a library that led
/// to one of `from` leads to `to`'s now. A library no value holds any
/// more is forgotten.
fn succeed(from: &[crate::SharedModule; 2], to: &[crate::SharedModule; 2]) {
    SUCCEEDED.with_borrow_mut(|succeeded| {
        succeeded.retain(|succession| succession.replaced.strong_count() > 0);
        for succession in succeeded.iter_mut() {
            if let Some(at) = from
                .iter()
                .position(|from| crate::Shared::ptr_eq(from, &succession.current))
            {
                succession.current = to[at].clone();
            }
        }
        succeeded.extend(from.iter().zip(to).map(|(from, to)| Succession {
            replaced: crate::Shared::downgrade(from),
            current: to.clone(),
        }));
    });
}

/// `env`, a function value's environment, with each library of a replaced
/// generation in it taken by the current one's at its place: a function
/// value a crate frame or native code holds, as iced's loop holds the
/// program's `view`, calls the new code at its next call (D553.5), as a
/// marked `main`'s own frame does ([`follow`]). Its own body is the same,
/// for an anonymous function's name is its body's hash. `None` when `env`
/// holds no replaced library.
pub(crate) fn followed(
    env: &crate::ast::EncapsulatedEnviron,
) -> Option<crate::ast::EncapsulatedEnviron> {
    SUCCEEDED.with_borrow(|succeeded| {
        if succeeded.is_empty() {
            return None;
        }
        let current = |library: &crate::SharedModule| {
            succeeded
                .iter()
                .find(|succession| {
                    std::ptr::eq(succession.replaced.as_ptr(), crate::Shared::as_ptr(library))
                })
                .map(|succession| succession.current.clone())
        };
        if !env.lib.iter().any(|library| current(library).is_some()) {
            return None;
        }
        Some(crate::ast::EncapsulatedEnviron {
            lib: env
                .lib
                .iter()
                .map(|library| current(library).unwrap_or_else(|| library.clone()))
                .collect(),
            imports: env.imports.clone(),
        })
    })
}

/// Rewrite each live value of `changed`, the script types `next` changed
/// the fields or variants of, to `next`'s types (#2026): the values native
/// code holds by their handle and those in the cells a runner's proxies
/// hold, every one the census counts. `Ok` says what it did, `Err` why it
/// can't, and nothing is rewritten then. A value a call has now, on
/// another thread, waits for the next admission point (D1164).
fn migrate(
    running: &Current,
    next: &Current,
    changed: &[type_def::Identity],
) -> Result<Option<String>, Blocked> {
    let old = running.program.schemas();
    let model = next.program.model();
    let migration = model.migration(
        running.program.model(),
        changed
            .iter()
            .filter_map(|identity| Some((identity, old.get(identity)?))),
    );
    if migration.is_empty() {
        return Ok(None);
    }
    // The program's `Drop`, when it has one, runs from its drop glue, which
    // a field the save drops doesn't run here.
    let drops = running
        .program
        .items()
        .any(|item| item.key().name() == crate::naming::GLUE);
    // The values native code holds by their handle, taken from the table
    // while the walk runs, so a `Default` the program makes, or a value
    // that drops, finds it free. One a call has now is busy.
    let mut handles = Vec::new();
    let mut busy = 0;
    let mut roots = kept(|kept| {
        kept.values
            .iter_mut()
            .filter_map(|(handle, held)| {
                if held.readers > 0 || held.value.is_none() {
                    busy += 1;
                    return None;
                }
                let value = held.value.take()?;
                handles.push(*handle);
                Some(value)
            })
            .collect::<Vec<_>>()
    });
    let held = roots.len();
    // The locals of each live crate frame run from source, each a root
    // (D1202.1), put back in place once the walk is over (D1202.2).
    #[cfg(all(feature = "rust-import", feature = "debugging"))]
    let (frames, framed) = {
        let (frames, values) = crate::future::FrameRoots::take();
        busy += frames.unreached;
        let framed = values.len();
        roots.extend(values);
        (frames, framed)
    };
    #[cfg(not(all(feature = "rust-import", feature = "debugging")))]
    let framed = 0;
    roots.extend(crate::types::nominal::roots::alive());
    let path_of = |identity: &type_def::Identity| {
        let type_def::Identity::Script(key) = identity else {
            return None;
        };
        let path = key
            .modules()
            .iter()
            .map(ImmutableString::as_str)
            .chain([key.name()])
            .collect::<Vec<_>>()
            .join("::");
        Some(model.crossing_path(&path))
    };
    let made = |ty: &crate::resolved::Type| {
        let made = match next.shared.default_at(ty) {
            Some(made) => made,
            None => {
                let crate::resolved::Type::Path(path) = ty else {
                    return None;
                };
                let crate::resolved::Target::Script { identity, .. } = &path.target else {
                    return None;
                };
                crate::future::Remote::default_of(&*next.shared, &path_of(identity)?)?
            }
        };
        Some(made.map_err(|error| crate::future::message(&error)))
    };
    // A refusal of one value a crate frame holds names the frame and the
    // local (D1202.4).
    let named = |at: Option<usize>| -> Option<String> {
        #[cfg(all(feature = "rust-import", feature = "debugging"))]
        {
            let (frame, local) = frames.named(at?.checked_sub(held)?)?;
            Some(format!(" (`{frame}`'s `{local}`)"))
        }
        #[cfg(not(all(feature = "rust-import", feature = "debugging")))]
        {
            let _ = at;
            None
        }
    };
    let blocked = |refusal: program::model::migration::Refusal, at: Option<usize>| {
        let said = format!("{refusal}{}", named(at).unwrap_or_default());
        match refusal {
            program::model::migration::Refusal::Busy { .. } => Blocked::Waits(said),
            _ => Blocked::Refuses(said),
        }
    };
    let rewritten = migration
        .survey(&mut roots, drops, busy)
        .map_err(|(refusal, at)| blocked(refusal, at))
        .and_then(|survey| {
            migration
                .defaults(&survey, &made)
                .and_then(|defaults| migration.rewrite(&mut roots, defaults))
                .map_err(|refusal| blocked(refusal, None))
        });
    roots.truncate(held + framed);
    #[cfg(all(feature = "rust-import", feature = "debugging"))]
    frames.restore(roots.drain(held..));
    kept(|kept| {
        for (handle, value) in handles.into_iter().zip(roots) {
            if let Some(held) = kept.values.get_mut(&handle) {
                held.value = Some(value);
            }
        }
    });
    let rewritten = rewritten?;
    // The dropped fields go once the table is free again.
    drop(rewritten.dropped);
    Ok(Some(rewritten.report))
}

/// The published program as any thread may use it (D490): calls with an
/// evaluation of their own, checks of values native code gives, and each
/// script type's own `Clone`.
struct Shared {
    program: crate::Shared<dyn program::Bound>,
    clones: HashMap<type_def::Identity, item::Value>,
    /// Each script type's own `PartialEq::eq`.
    equals: HashMap<type_def::Identity, item::Value>,
    /// Each script type's own `PartialOrd::partial_cmp`.
    partial_orders: HashMap<type_def::Identity, item::Value>,
    /// Each script type's own `Ord::cmp`.
    orders: HashMap<type_def::Identity, item::Value>,
    /// Each script type's own `Display::fmt`.
    displays: HashMap<type_def::Identity, item::Value>,
    /// Each script type's own `impl Default`, by its path (D594).
    defaults: HashMap<String, item::Value>,
    /// Each function of a script type's trait impls, by its owner's path
    /// and the member (`Arc::Program<Message>::draw`), which a runner's
    /// impl for the owner's proxy calls (D594).
    members: HashMap<String, item::Value>,
    /// The closures each function writes (D553.5).
    layouts: HashMap<String, Box<[item::Value]>>,
}

impl Shared {
    /// The `Default` its impl makes of `ty`, a generic type at its
    /// arguments, as a crate's `impl<T: Display> Default for State<T>`
    /// makes a `State<String>`: that of the instance the program holds of
    /// the impl's function, whose signature gives `ty`. `None` where it
    /// holds none.
    fn default_at(&self, ty: &crate::resolved::Type) -> Option<crate::RawrResultOf<Dynamic>> {
        let crate::resolved::Type::Path(path) = ty else {
            return None;
        };
        let crate::resolved::Target::Script { identity, .. } = &path.target else {
            return None;
        };
        if path.arguments.is_empty() {
            return None;
        }
        let gives = crate::signature::Fingerprint::function(true, None, [].iter(), Some(ty));
        let function = self.program.items().find(|item| {
            let key = item.key();
            item.kind() == item::Kind::AssociatedFunction
                && key.owner() == Some(identity)
                && key.name().split('#').next() == Some("Default::default")
                && *item.signature() == gives
        })?;
        Some(crate::future::Remote::invoke(self, function, &mut []))
    }
}

impl crate::future::Remote for Shared {
    fn invoke(
        &self,
        function: &item::Value,
        arguments: &mut [Dynamic],
    ) -> crate::RawrResultOf<Dynamic> {
        self.program
            .invoke(function, arguments)
            .map_err(runtime_error)
    }

    fn validate(
        &self,
        witness: &crate::host::runtime::Witness,
        value: &Dynamic,
    ) -> Result<(), String> {
        witness
            .ty()
            .validate(value, self.program.model(), self.program.runtime())
            .map_err(|error| error.to_string())
    }

    fn clone_value(&self, value: &Dynamic) -> Option<crate::RawrResultOf<Dynamic>> {
        let clone = self.clones.get(script_identity(value)?)?;
        Some(self.invoke(clone, &mut [value.clone()]))
    }

    fn debug(&self, value: &Dynamic) -> Option<String> {
        self.program.model().debug_text(value)
    }

    fn equal(&self, lhs: &Dynamic, rhs: &Dynamic) -> Option<crate::RawrResultOf<bool>> {
        let identity = script_identity(lhs)?;
        let Some(equal) = self.equals.get(identity) else {
            return Some(Ok(crate::host::value::structural_equal(lhs, rhs)));
        };
        Some(
            self.invoke(equal, &mut [lhs.clone(), rhs.clone()])
                .and_then(|equal| {
                    equal
                        .as_bool()
                        .map_err(|actual| crate::future::error(format!("rawr: `eq` gave {actual}")))
                }),
        )
    }

    fn compare(
        &self,
        lhs: &Dynamic,
        rhs: &Dynamic,
        total: bool,
    ) -> Option<crate::RawrResultOf<Option<std::cmp::Ordering>>> {
        let identity = script_identity(lhs)?;
        let own = if total {
            self.orders.get(identity)
        } else {
            self.partial_orders.get(identity)
        };
        let Some(own) = own else {
            return Some(Ok(self.program.model().island_order(lhs, rhs)));
        };
        // An `Ordering` is its integer at runtime, and `partial_cmp` gives
        // an `Option` of one.
        let ordering = |order: &Dynamic| order.as_int().ok().map(|order| order.cmp(&0));
        Some(
            self.invoke(own, &mut [lhs.clone(), rhs.clone()])
                .map(|order| {
                    if total {
                        ordering(&order)
                    } else {
                        crate::option::read(&order)
                            .flatten()
                            .as_ref()
                            .and_then(ordering)
                    }
                }),
        )
    }

    fn display(&self, value: &Dynamic) -> Option<crate::RawrResultOf<String>> {
        let display = self.displays.get(script_identity(value)?)?;
        Some(
            self.invoke(
                display,
                &mut [value.clone(), Dynamic::from(ImmutableString::new())],
            )
            .map(|text| text.to_string()),
        )
    }

    fn default_of(&self, path: &str) -> Option<crate::RawrResultOf<Dynamic>> {
        if let Some(default) = self.defaults.get(path) {
            return Some(self.invoke(default, &mut []));
        }
        self.program.model().default_by_path(path).map(|made| {
            made.map_err(|error| {
                crate::future::error(format!("rawr: `{path}`'s `Default`: {error}"))
            })
        })
    }

    fn is_of(&self, value: &Dynamic, path: &str) -> bool {
        script_identity(value)
            .is_some_and(|identity| self.program.model().script_at(path) == Some(identity))
    }

    fn member(&self, path: &str) -> Option<item::Value> {
        self.members.get(path).cloned()
    }

    fn member_witnesses(&self, path: &str) -> Vec<Option<crate::host::runtime::Witness>> {
        self.program
            .model()
            .member_types(path)
            .unwrap_or_default()
            .iter()
            .map(|ty| ty.as_ref().map(|ty| self.program.runtime().witness_for(ty)))
            .collect()
    }

    fn rebinds(&self, function: &item::Value, from: &dyn crate::future::Remote) -> bool {
        let key = function.key();
        self.program.rebind(function).is_ok()
            && (enclosing(key).is_none() || same_closures(self.closures(key), from.closures(key)))
    }

    fn closures(&self, closure: &item::Key) -> Option<&[item::Value]> {
        self.layouts
            .get(&enclosing(closure)?)
            .map(|closures| &**closures)
    }

    fn makes(&self, identity: &type_def::Identity) -> Option<&program::schema::Fingerprint> {
        self.program.model().schema(identity)
    }
}

impl Current {
    fn new(program: crate::Shared<dyn program::Bound>) -> Self {
        let calls = Arc::new(Calls::new(&*program));
        let shared = share(program.clone());
        Self {
            program,
            shared,
            calls,
        }
    }

    fn answer(
        &self,
        path: &str,
        arguments: &[u8],
        given: &mut [Option<Given>],
        lent: &[Loan],
        natives: &mut Natives,
    ) -> Vec<u8> {
        let program = &self.program;
        let caught = panic::Caught::default();
        let invoke = |function: &item::Value, arguments: &mut [Dynamic]| {
            program
                .invoke(function, arguments)
                .map_err(|error| caught.text(&error))
        };
        let call = Call {
            path,
            arguments,
            model: program.model(),
            invoke: &invoke,
        };
        let reply = self.calls.answer(&call, given, lent, natives);
        caught.reply(reply)
    }
}

/// The calls from threads that don't own the program, in the generation
/// published last.
fn elsewhere() -> Option<(Arc<Calls>, Arc<Shared>)> {
    ELSEWHERE.read().ok()?.clone()
}

/// The shared program of the generation published last.
pub(crate) fn published() -> Option<crate::future::Program> {
    let published = ELSEWHERE.read().ok()?;
    let (_, shared) = published.as_ref()?;
    Some(Arc::clone(shared) as crate::future::Program)
}

impl Calls {
    fn new(program: &dyn program::Bound) -> Self {
        let runtime = program.runtime();
        let mut items = HashMap::new();
        let mut ambiguous = Vec::new();
        for item in program.items() {
            if !matches!(
                item.kind(),
                item::Kind::Function | item::Kind::AssociatedFunction | item::Kind::Method
            ) {
                continue;
            }
            let Some(entry) = item.key().island_path() else {
                continue;
            };
            // Two crate types of one name, each with an impl of one trait.
            if entry.1.starts_with("::") && items.contains_key(&entry) {
                ambiguous.push(entry);
                continue;
            }
            items.insert(entry, item.clone());
        }
        // Two types of one name with impls of one trait: native code's call
        // names neither.
        for entry in ambiguous {
            items.remove(&entry);
        }
        let inputs = program
            .model()
            .island_input_parts(|ty| runtime.witness_for(ty));
        Self {
            items,
            types: program.model().island_types(|ty| runtime.witness_for(ty)),
            inputs,
        }
    }

    fn answer(
        &self,
        call: &Call<'_>,
        given: &mut [Option<Given>],
        lent: &[Loan],
        natives: &mut Natives,
    ) -> Vec<u8> {
        // What the call notes of its wholes ends with its lends.
        let wholes = WHOLES.with_borrow(Vec::len);
        let reply = lend_all(
            lent,
            &mut Vec::with_capacity(lent.len()),
            Box::new(|lent| self.call(call, given, lent, natives)),
        );
        WHOLES.with_borrow_mut(|noted| noted.truncate(wholes));
        reply.unwrap_or_else(|message| failure(&message))
    }

    fn call(
        &self,
        call: &Call<'_>,
        given: &mut [Option<Given>],
        lent: &[crate::scope::Lent],
        natives: &mut Natives,
    ) -> Result<Vec<u8>, String> {
        let mut scoped = Vec::new();
        let start = GIVEN_HANDLES.with_borrow(Vec::len);
        let reply = self.call_with(call, given, lent, natives, &mut scoped);
        let kept = kept_since(start);
        for value in &scoped {
            drop_left(value, &kept);
        }
        reply
    }

    /// [`Calls::call`], each argument given for the call alone added to
    /// `scoped` as it is read.
    fn call_with(
        &self,
        call: &Call<'_>,
        given: &mut [Option<Given>],
        lent: &[crate::scope::Lent],
        natives: &mut Natives,
        scoped: &mut Vec<Dynamic>,
    ) -> Result<Vec<u8>, String> {
        let path = call.path;
        let malformed = |error: String| format!("rawr: the call of `{path}` is malformed: {error}");
        let mut reader = Reader {
            bytes: call.arguments,
        };
        let flags = reader.byte().map_err(malformed)?;
        let owned = flags & program::model::island::OWNED != 0;
        let gives = if flags & program::model::island::BORROWS != 0 {
            Gives::Text
        } else if flags & program::model::island::IN_PLACE != 0 {
            Gives::InPlace {
                lasting: flags & program::model::island::LASTING != 0,
            }
        } else if flags & program::model::island::UNIT_RESULT != 0 {
            Gives::Unit
        } else {
            Gives::Value
        };
        let count = u32::from_le_bytes(reader.array().map_err(malformed)?) as usize;
        let mutable = u64::from_le_bytes(reader.array().map_err(malformed)?);
        let anchor = |reader: &mut Reader<'_>| -> Result<Anchor, String> {
            let address = u64::from_le_bytes(reader.array().map_err(malformed)?);
            let ty = u64::from_le_bytes(reader.array().map_err(malformed)?);
            Ok(Anchor { address, ty })
        };
        let anchored = if flags & program::model::island::ANCHORED != 0 {
            Some(anchor(&mut reader)?)
        } else {
            None
        };
        if flags & program::model::island::RELEASES != 0 {
            let released = u32::from_le_bytes(reader.array().map_err(malformed)?) as usize;
            let released = (0..released)
                .map(|_| anchor(&mut reader))
                .collect::<Result<Vec<_>, _>>()?;
            release_anchors(&released);
        }
        let (given_for_call, kept) = if flags & program::model::island::SCOPES != 0 {
            (
                u64::from_le_bytes(reader.array().map_err(malformed)?),
                u64::from_le_bytes(reader.array().map_err(malformed)?),
            )
        } else {
            (0, 0)
        };
        // A lend native code keeps for as long as the result, which only an
        // anchored call's result can, is reached in its region (#1413). A
        // call anchored on nothing keeps its lends for the call alone, in a
        // region of its own (#1491).
        let lent = lent
            .iter()
            .enumerate()
            .map(|(index, lent)| {
                if index < 64 && kept & (1 << index) != 0 && !lent.writable() {
                    lent.kept()
                } else {
                    *lent
                }
            })
            .collect::<Vec<_>>();
        let lent = lent.as_slice();
        // An instance native code calls a generic function at is keyed by
        // its types (D869); a generic rawr compiles once, erased, is the
        // function itself.
        let mut key = (owned, path.to_owned());
        if !self.items.contains_key(&key)
            && let Some((function, _)) = path.split_once('#')
        {
            key.1.truncate(function.len());
        }
        let path = key.1.as_str();
        let item = self.items.get(&key).ok_or_else(|| {
            format!("rawr: the running program has no function `{path}`; restart `rawr run`")
        })?;
        let model = call.model;
        let inputs = self.inputs.get(&key);
        let mut values = Vec::with_capacity(count);
        // A stand-in's receiver is its program value, taken for the call
        // (#1264), and so is a `&mut` argument of a struct native code
        // holds by its handle (#2026).
        let mut held = Vec::new();
        let mut texts = Vec::new();
        // Native code's own texts the result may borrow, for the call.
        let _native_texts = crate::scope::NativeTexts::open();
        for index in 0..count {
            if reader.bytes.first() == Some(&program::model::island::HANDLE) {
                reader.byte().map_err(malformed)?;
                let handle = u64::from_le_bytes(reader.array().map_err(malformed)?);
                let borrow = match item.receiver() {
                    Some(crate::receiver::Mode::Shared) if index == 0 => Borrow::Shared,
                    _ => Borrow::Mutable,
                };
                let value = match take_kept(handle, borrow) {
                    Ok(value) => value,
                    Err(message) => {
                        restore(&held, &mut values);
                        return Err(message);
                    }
                };
                held.push((index, handle, borrow));
                values.push(value);
                continue;
            }
            let part = inputs.and_then(|inputs| inputs.get(index)?.as_ref());
            // A method's `&str` may be in a text its receiver holds.
            let noted = index == 0 && matches!(gives, Gives::Text);
            if noted {
                TEXTS.set(Some(Vec::new()));
            }
            let read = model.island_read(&self.types, lent, given, part, &mut reader, 0);
            if noted {
                texts = TEXTS.take().unwrap_or_default();
            }
            match read {
                Ok(value) => values.push(value),
                Err(error) => {
                    restore(&held, &mut values);
                    return Err(malformed(error));
                }
            }
        }
        // An argument given for the call alone, as a by-value `Props<'a>` of
        // borrows (#1225), drops once the call returns: its handle is kept
        // to reach what the call left of it.
        scoped.extend(
            values
                .iter()
                .enumerate()
                .filter(|(index, _)| *index < 64 && given_for_call & (1 << index) != 0)
                .map(|(_, value)| value.clone()),
        );
        // A function changes its first `&mut` parameter in place and copies
        // the others back out after its value, as `[value, ..copied]`; a
        // method or an associated function copies all but its receiver
        // (`resolve::lower_nominal::copied_parameters`). A lent `&mut` is
        // one of them, as `draw(frame: &mut Frame, app: &mut App)` changes
        // `frame` in place and copies `app` out, and `draw(frame: &mut
        // Frame, state: &mut ListState)` copies out the lent `state`. They
        // are found before the call, which moves its arguments out.
        let references = values
            .iter()
            .enumerate()
            .filter(|(index, value)| {
                (*index < 64 && mutable & (1 << index) != 0)
                    || value
                        .read_lock::<crate::scope::Lent>()
                        .is_some_and(|lent| lent.writable())
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let made = Made {
            item,
            held,
            references,
            mutable,
            gives,
            own: lent.iter().map(crate::scope::Lent::nonce).collect(),
            texts,
        };
        // A `&self` call on a native trait object's program value runs in a
        // region anchored on the value's pins, so what its result borrows,
        // as `view(&self)`'s `Element<'_, Message>` borrows the value's
        // strings, lives till the value is next taken `&mut` (#1321, D772).
        // A call whose result borrows a marked value native code holds, as
        // `view<'a>(&'a self, ..) -> Element<'a, Message>` borrows its
        // `State`, runs the same way, anchored on that value's pins
        // (#1473).
        let shared = made
            .held
            .iter()
            .find(|(_, _, borrow)| matches!(borrow, Borrow::Shared))
            .and_then(|&(_, handle, _)| pins_of(handle))
            .or_else(|| anchored.map(pins_at));
        let Some(pins) = shared else {
            if kept == 0 {
                return self.finish(call, made, values, None, natives);
            }
            // Its lends kept for the call alone (#1491): a crate fn's output
            // that keeps one is made in a region of the call's own, which
            // ends with it. The result borrows nothing, so it takes nothing
            // of the region.
            let pins = crate::scope::Pins::new();
            let mut region = crate::scope::Region::anchored(&pins);
            return crate::scope::open_anchored(&mut region, || {
                self.finish(call, made, values, None, natives)
            });
        };
        // SAFETY: the pins are boxed in the value's `Held`, which stays in
        // the table while the stand-in is borrowed, as it is for this call,
        // and they are let go only by a `&mut self` call (`take_kept`) or
        // the stand-in's drop, which rustc allows only once every borrow of
        // the stand-in, and so of what this call gives back, has ended. A
        // marked value's pins (`Kept::borrowed`) are let go only by a call
        // that takes the value `&mut`, which rustc allows only once every
        // borrow of it, and so of what this call gives back, has ended.
        let pins = unsafe { pins.as_ref() };
        let mut region = crate::scope::Region::anchored(pins);
        let anchored = Anchored {
            region: region.nonce(),
            pins,
        };
        let reply = crate::scope::open_anchored(&mut region, || {
            self.finish(call, made, values, Some(anchored), natives)
        });
        static SITE: crate::scope::Site = crate::scope::Site::new();
        region.keep(&SITE);
        reply
    }

    /// The rest of `call` once its arguments are read: invoke the function,
    /// give back its receivers and write its reply. A `&self` call on a
    /// native trait object runs `anchored`, and its result may borrow the
    /// value.
    fn finish(
        &self,
        call: &Call<'_>,
        made: Made<'_>,
        mut values: Vec<Dynamic>,
        anchored: Option<Anchored<'_>>,
        natives: &mut Natives,
    ) -> Result<Vec<u8>, String> {
        let Made {
            item,
            held,
            references,
            mutable,
            gives,
            own,
            texts,
        } = made;
        let path = call.path;
        let model = call.model;
        let invoked = (call.invoke)(item, &mut values);
        let mut result = match invoked {
            Ok(result) => result,
            Err(error) => {
                restore(&held, &mut values);
                return Err(format!("rawr: `{path}` failed: {error}"));
            }
        };
        let copied = match item.kind() {
            item::Kind::Function => references.get(1..).unwrap_or_default(),
            item::Kind::Method => references
                .iter()
                .position(|index| *index != 0)
                .map_or(&[][..], |at| &references[at..]),
            _ => &references[..],
        };
        if !copied.is_empty() {
            let returned = result
                .into_array()
                .ok()
                .filter(|returned| returned.len() == copied.len() + 1);
            let Some(returned) = returned else {
                restore(&held, &mut values);
                return Err(format!(
                    "rawr: `{path}` gave back no copies of its `&mut` arguments"
                ));
            };
            let mut returned = returned.into_iter();
            result = returned.next().unwrap_or(Dynamic::UNIT);
            for (index, value) in copied.iter().zip(returned) {
                values[*index] = value;
            }
        }
        // Each value native code holds by its handle that the call had, its
        // receiver or a `&mut` argument, goes back changed, in place or as
        // its copy.
        restore(&held, &mut values);
        let mut reply = vec![0];
        let unsent = |error: String| {
            format!("rawr: `{path}` gave back a value native code can't take: {error}")
        };
        match (gives, anchored) {
            (Gives::Text, Some(Anchored { pins, .. })) => {
                // A `&str` that borrows the receiver reads the program's own
                // text where it is, pinned with the value (#1322).
                let text = result
                    .flatten_clone()
                    .into_immutable_string()
                    .map_err(|actual| unsent(format!("a `{actual}` is no `&str`")))?;
                let text = pins.pin(text);
                reply.push(program::model::island::PINNED);
                reply.extend_from_slice(&(text.as_ptr().expose_provenance() as u64).to_le_bytes());
                reply.extend_from_slice(&(text.len() as u64).to_le_bytes());
            }
            // A `&str` a method of a marked value native code holds gives
            // back: in a text native code's value holds, where native code
            // finds it in that value, or else the program's own text, pinned
            // for as long as the runner lives, once per text (#1468).
            (Gives::Text, None) => {
                let text = result
                    .flatten_clone()
                    .into_immutable_string()
                    .map_err(|actual| unsent(format!("a `{actual}` is no `&str`")))?;
                if let Some((index, start)) = texts
                    .iter()
                    .enumerate()
                    .find_map(|(index, held)| Some((index, start_in(held, &text)?)))
                {
                    reply.push(program::model::island::TEXT_AT);
                    for count in [index, start, text.len()] {
                        reply.extend_from_slice(&(count as u64).to_le_bytes());
                    }
                } else {
                    let text = lasting_text(text);
                    reply.push(program::model::island::PINNED);
                    reply.extend_from_slice(
                        &(text.as_ptr().expose_provenance() as u64).to_le_bytes(),
                    );
                    reply.extend_from_slice(&(text.len() as u64).to_le_bytes());
                }
            }
            // A reference into a part native code lent the call where it
            // is, as `&self.0.colors` of a marked `Theme` (#1468).
            (Gives::InPlace { lasting: false }, None) => {
                let lent = lent_place(&result).map_err(unsent)?;
                reply.push(program::model::island::NATIVE);
                reply.extend_from_slice(&(natives.len() as u64).to_le_bytes());
                natives.push(lent);
            }
            // A reference to a native value is the value where it is: a
            // static's, or one the receiver holds, lent for as long as
            // `&self` is borrowed (#1442).
            (Gives::InPlace { lasting }, anchored) => {
                let pins = if lasting {
                    None
                } else {
                    Some(anchored.map(|anchored| anchored.pins).ok_or_else(|| {
                        unsent("a reference it gives borrows no receiver".to_owned())
                    })?)
                };
                let lent = in_place(&result, pins).map_err(unsent)?;
                reply.push(program::model::island::NATIVE);
                reply.extend_from_slice(&(natives.len() as u64).to_le_bytes());
                natives.push(lent);
            }
            (Gives::Unit, _) => reply.push(program::model::island::UNIT),
            (Gives::Value, _) => model
                .island_write_in(
                    &result,
                    anchored.map(|anchored| anchored.region),
                    &mut reply,
                    natives,
                    0,
                )
                .map_err(unsent)?,
        }
        // Then each `&mut` argument in argument order: a copied one's copy,
        // and for one native code lent, `()` when its place is still the
        // lent one, and else the value `*place = value` gave it, which moves
        // to native code (#1139).
        for index in &references {
            // Native code holds it by its handle, which reaches it changed.
            if held.iter().any(|(at, ..)| at == index) {
                continue;
            }
            let value = &values[*index];
            let copied = *index < 64 && mutable & (1 << index) != 0;
            if !copied && value.read_lock::<crate::scope::Lent>().is_some() {
                reply.push(program::model::island::UNIT);
            } else {
                model
                    .island_write_back(value, &own, &mut reply, natives)
                    .map_err(unsent)?;
            }
        }
        Ok(reply)
    }
}

impl Calls {
    /// The reply of `__rawr_island_next_v1`: the next item of the program
    /// value of `handle`, taken `&mut` while it is pulled.
    fn next(
        &self,
        handle: u64,
        model: &program::model::Model,
        pull: &Pull<'_>,
        natives: &mut Natives,
    ) -> Result<Vec<u8>, String> {
        let mut value = take_kept(handle, Borrow::Mutable)?;
        let item = self.pull(&mut value, pull);
        put_kept(handle, Borrow::Mutable, value);
        let mut reply = vec![0];
        match item? {
            None => reply.push(program::model::island::NONE),
            Some(item) => {
                reply.push(program::model::island::SOME);
                model
                    .island_write_in(&item, None, &mut reply, natives, 0)
                    .map_err(|error| {
                        format!("rawr: an item native code pulls can't cross: {error}")
                    })?;
            }
        }
        Ok(reply)
    }

    /// The next item of `value`, the program's iterator: a runtime iterator
    /// (`std_value::lazy`) runs its chain on to its next item, an array
    /// a native operation made gives its first, and a marked type that
    /// implements `Iterator` runs its own `next`.
    fn pull(&self, value: &mut Dynamic, pull: &Pull<'_>) -> Result<Option<Dynamic>, String> {
        if crate::std_value::lazy::is(value) {
            return (pull.step)(value);
        }
        if let Ok(mut items) = value.as_array_mut() {
            return Ok((!items.is_empty()).then(|| items.remove(0)));
        }
        let invoke = pull.invoke;
        let next = program::model::island::owner_path(value)
            .and_then(|owner| self.items.get(&(true, format!("{owner}::Iterator::next"))))
            .ok_or_else(|| {
                format!(
                    "rawr: native code pulls from a `{}`, whose `next` it can't call yet",
                    value.type_name()
                )
            })?;
        let mut arguments = [std::mem::take(value)];
        let output = invoke(next, &mut arguments);
        *value = std::mem::take(&mut arguments[0]);
        let output = output.map_err(|error| format!("rawr: `Iterator::next` failed: {error}"))?;
        crate::option::read(&output)
            .ok_or_else(|| "rawr: an `Iterator::next` gave no `Option`".to_owned())
    }

    /// The answer to `asked` (`__rawr_island_trait_v1`), the program's
    /// functions run by `invoke`.
    fn ask(
        &self,
        asked: &Asked<'_>,
        model: &program::model::Model,
        invoke: &Invoke<'_>,
    ) -> Result<Vec<u8>, String> {
        let owner = asked.owner;
        let member = |name: &str| self.items.get(&(true, format!("{owner}::{name}")));
        let failed = |name: &'static str| {
            move |error: String| format!("rawr: `{owner}`'s `{name}` failed: {error}")
        };
        let mut reply = vec![0];
        if asked.op == op::DEFAULT {
            let value = match member("Default::default") {
                Some(default) => invoke(default, &mut []).map_err(failed("Default::default"))?,
                None => derived_default(model, owner)?,
            };
            reply.extend_from_slice(&keep(value.flatten()).to_le_bytes());
            return Ok(reply);
        }
        let two = matches!(asked.op, op::EQUAL | op::PARTIAL_ORDER | op::ORDER);
        let value = take_kept(asked.handle, Borrow::Shared)?;
        let other = if two {
            match take_kept(asked.other, Borrow::Shared) {
                Ok(other) => Some(other),
                Err(message) => {
                    put_kept(asked.handle, Borrow::Shared, value);
                    return Err(message);
                }
            }
        } else {
            None
        };
        let answered = Self::answer_std(asked.op, &value, other.as_ref(), model, &member, invoke);
        put_kept(asked.handle, Borrow::Shared, value);
        if let Some(other) = other {
            put_kept(asked.other, Borrow::Shared, other);
        }
        let answer = answered.map_err(|error| format!("rawr: `{owner}`: {error}"))?;
        match answer {
            Answer::Text(text) => reply.extend_from_slice(text.as_bytes()),
            Answer::Value(value) => reply.extend_from_slice(&keep(value.flatten()).to_le_bytes()),
            Answer::Bool(answer) => reply.push(u8::from(answer)),
            Answer::Number(number) => reply.extend_from_slice(&number.to_le_bytes()),
            Answer::Order(ordering) => reply.push(match ordering {
                Some(std::cmp::Ordering::Less) => 0,
                Some(std::cmp::Ordering::Equal) => 1,
                Some(std::cmp::Ordering::Greater) => 2,
                None => 3,
            }),
        }
        Ok(reply)
    }

    /// `op` of `value` (and `other`), by the program's own `member` where it
    /// wrote one and else as the derive does.
    fn answer_std<'i>(
        op: u8,
        value: &Dynamic,
        other: Option<&Dynamic>,
        model: &program::model::Model,
        member: &dyn Fn(&str) -> Option<&'i item::Value>,
        invoke: &Invoke<'_>,
    ) -> Result<Answer, String> {
        let other = || other.cloned().unwrap_or_default();
        let call = |name: &str, arguments: &mut [Dynamic]| {
            member(name).map(|function| {
                invoke(function, arguments).map_err(|error| format!("`{name}` failed: {error}"))
            })
        };
        let ordering = |order: Dynamic| -> Option<std::cmp::Ordering> {
            let order = order.as_int().ok()?;
            Some(order.cmp(&0))
        };
        Ok(match op {
            op::DEBUG => match call(
                "Debug::fmt",
                &mut [value.clone(), ImmutableString::new().into()],
            ) {
                Some(text) => Answer::Text(text?.to_string()),
                None => Answer::Text(
                    model
                        .debug_text(&value.flatten_clone())
                        .ok_or("its `Debug` can't be written yet")?,
                ),
            },
            op::DISPLAY => {
                let text = call(
                    "Display::fmt",
                    &mut [value.clone(), ImmutableString::new().into()],
                )
                .ok_or("it has no `Display`")??;
                Answer::Text(text.to_string())
            }
            op::CLONE => match call("Clone::clone", &mut [value.clone()]) {
                Some(copy) => Answer::Value(copy?),
                None => Answer::Value(value.flatten_clone()),
            },
            op::EQUAL => match call("PartialEq::eq", &mut [value.clone(), other()]) {
                Some(equal) => Answer::Bool(
                    equal?
                        .as_bool()
                        .map_err(|actual| format!("`eq` gave {actual}"))?,
                ),
                None => Answer::Bool(crate::host::value::structural_equal(
                    &value.flatten_clone(),
                    &other().flatten_clone(),
                )),
            },
            op::HASH => {
                if member("Hash::hash").is_some() {
                    return Err("its own `Hash` can't be called from native code yet".to_owned());
                }
                let mut state = std::collections::hash_map::DefaultHasher::new();
                model.island_hash(value, &mut state)?;
                Answer::Number(std::hash::Hasher::finish(&state))
            }
            op::PARTIAL_ORDER => {
                match call("PartialOrd::partial_cmp", &mut [value.clone(), other()]) {
                    Some(order) => {
                        Answer::Order(crate::option::read(&order?).flatten().and_then(ordering))
                    }
                    None => Answer::Order(model.island_order(value, &other())),
                }
            }
            op::ORDER => match call("Ord::cmp", &mut [value.clone(), other()]) {
                Some(order) => Answer::Order(ordering(order?)),
                None => Answer::Order(model.island_order(value, &other())),
            },
            _ => {
                return Err(format!(
                    "a dependency called {op}, which rawr doesn't support"
                ))
            }
        })
    }
}

/// A call whose arguments are read (`Calls::call`): its function, the
/// stand-ins' receivers it took, its `&mut` arguments and those it copies.
struct Made<'i> {
    item: &'i item::Value,
    held: Vec<(usize, u64, Borrow)>,
    references: Vec<usize>,
    mutable: u64,
    gives: Gives,
    /// The lends of what native code lent the call, as the parts of a
    /// marked value it lends (#1469).
    own: Vec<crate::scope::Nonce>,
    /// Each text the receiver of a method whose `&str` borrows it holds,
    /// in the order native code wrote them ([`read_text`]).
    texts: Vec<ImmutableString>,
}

/// The region a `&self` call on a native trait object runs in, and the
/// value's pins, which what its result borrows is pinned in
/// (`Calls::call`).
#[derive(Clone, Copy)]
struct Anchored<'p> {
    region: crate::scope::Nonce,
    pins: &'p crate::scope::Pins,
}

/// How a call gives its result back, as its header's flags say.
#[derive(Clone, Copy)]
enum Gives {
    /// By the wire format, each native value in it moved.
    Value,
    /// A `&str` that borrows the receiver: the program's own text, pinned
    /// with the value (#1322).
    Text,
    /// A reference to a native value, given where the value is (#1442):
    /// a static's place, which `lasting` asks for, or else one the receiver
    /// holds, lent for as long as it is borrowed.
    InPlace { lasting: bool },
    /// `()`, whatever value the body's last statement left.
    Unit,
}

/// What a stand-in's std trait gets back (`Calls::ask`).
enum Answer {
    Text(String),
    /// A new value, kept under a handle of its own.
    Value(Dynamic),
    Bool(bool),
    Number(u64),
    Order(Option<std::cmp::Ordering>),
}

/// The derived `Default` of the script type at `owner`.
fn derived_default(model: &program::model::Model, owner: &str) -> Result<Dynamic, String> {
    model
        .default_by_path(owner)
        .ok_or_else(|| format!("rawr: the running program has no type `{owner}`"))?
        .map_err(|error| format!("rawr: `{owner}`'s `Default`: {error}"))
}

/// End each stand-in's receiver's borrow in `values` (`put_kept`).
fn restore(held: &[(usize, u64, Borrow)], values: &mut [Dynamic]) {
    for &(index, handle, borrow) in held {
        if let Some(value) = values.get_mut(index) {
            put_kept(handle, borrow, value.take());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Dynamic;

    /// A held closure's function keeps its closures numbered alike when a
    /// sibling's own signature changes, as `run#1{closure#3}` of iced's
    /// from-source `run` did once a save settled its types: the held one
    /// stays held and the sibling takes its new body (#2698). One closure
    /// more renumbers them, which a held closure can't survive (D553.5).
    #[test]
    fn a_siblings_new_signature_keeps_a_held_closures_numbering() {
        // Two signatures, of a function taking nothing and of one taking a
        // number, which each closure below takes on.
        let number = crate::resolved::Type::Path(crate::resolved::Path {
            name: "i64".into(),
            target: crate::resolved::Target::Builtin,
            arguments: Box::default(),
            span: crate::Span::NONE,
        });
        let signature = |parameters: &[crate::resolved::Type]| {
            crate::item::Value::new(
                crate::item::Key::new(
                    "app".into(),
                    Box::default(),
                    "run".into(),
                    crate::item::Kind::Function,
                ),
                crate::item::Kind::Function,
                None,
                None,
                crate::signature::Fingerprint::function(
                    false,
                    None,
                    parameters.iter(),
                    Some(&number),
                ),
                crate::capability::Fingerprint::default(),
            )
        };
        let (nothing, number) = (signature(&[]), signature(std::slice::from_ref(&number)));
        let closures = |of: &[&crate::item::Value]| {
            of.iter()
                .enumerate()
                .map(|(index, like)| {
                    crate::item::Value::new(
                        crate::item::Key::closure(nothing.key(), index),
                        like.kind(),
                        like.owner().cloned(),
                        like.receiver(),
                        like.signature().clone(),
                        like.capabilities().clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let base = closures(&[&nothing, &nothing]);
        let resigned = closures(&[&nothing, &number]);
        let grown = closures(&[&nothing, &nothing, &nothing]);
        assert!(
            base[0].same_item(&resigned[0]),
            "the held closure is the same"
        );
        assert!(
            super::difference(&base[1], &resigned[1]).is_some(),
            "the sibling changed"
        );
        assert!(super::same_closures(Some(&base), Some(&resigned)));
        assert!(!super::same_closures(Some(&base), Some(&grown)));
    }

    /// A flip waits while a crate type it moves to native code still has
    /// a value run from source; a program type, a generation that keeps
    /// each representation, a type the next generation still has and one
    /// nothing holds never wait (D1148.3).
    #[test]
    fn a_flip_waits_for_its_crate_types_census() {
        use super::{flip_waits, Form};
        let key = |modules: &[&str], name: &str| {
            crate::type_def::Identity::Script(crate::type_def::Key::new(
                "app".into(),
                modules.iter().map(|&module| module.into()).collect(),
                name.into(),
            ))
        };
        let container = key(
            &[&crate::naming::name(&["iced_widget", "container"])],
            "Container",
        );
        let program = key(&["view"], "Card");
        assert_eq!(
            flip_waits(Form::Flips, &container, true, true),
            Some(format!(
                "{}::Container",
                crate::naming::name(&["iced_widget", "container"])
            ))
        );
        assert_eq!(flip_waits(Form::Kept, &container, true, true), None);
        assert_eq!(flip_waits(Form::Flips, &container, false, true), None);
        assert_eq!(flip_waits(Form::Flips, &container, true, false), None);
        assert_eq!(flip_waits(Form::Flips, &program, true, true), None);
    }

    #[test]
    fn a_dropped_anchor_lets_go_of_what_was_borrowed_of_it() {
        let anchor = super::Anchor {
            address: 1492,
            ty: 7,
        };
        let pins = super::pins_at(anchor);
        // SAFETY: the table keeps the pins boxed until they are let go,
        // which nothing does before this read.
        let text = unsafe { pins.as_ref() }.pin(crate::ImmutableString::from("kept"));
        assert_eq!(text, "kept");
        let held = || super::kept(|kept| kept.borrowed.contains_key(&anchor));
        super::kept(|_| super::__rawr_island_unanchor_v1(1492, 7));
        assert!(held(), "a busy table lets go of nothing");
        super::__rawr_island_unanchor_v1(1492, 7);
        assert!(!held(), "the drop let go of the pins");
    }

    /// A value native code lent a call can't go back to native code in the
    /// result or in an argument it takes back, which would keep the borrow
    /// past the call (D558.3).
    #[test]
    fn a_lent_value_given_back_is_refused_by_the_borrow_rule() {
        let model = empty_model();
        let lent = crate::scope::Lent::new(crate::scope::nonce(1), "ratatui::Frame", None, None);
        for value in [
            Dynamic::from(lent),
            Dynamic::from_array(vec![Dynamic::from(1_i64), Dynamic::from(lent)]),
        ] {
            let error = model
                .island_write_in(&value, None, &mut Vec::new(), &mut Vec::new(), 0)
                .unwrap_err();
            assert!(
                error.contains("keeps the `ratatui::Frame` native code lent it")
                    && error.contains("(E0515, E0521)"),
                "{error}"
            );
        }
    }

    /// A result crosses as its variant and its value (#1118), and a native
    /// value in it, as the `iced::Error` of an `iced::Result`, is moved out
    /// as the runner's [`super::moves`] moves it, its tag naming its place
    /// among the reply's natives.
    #[test]
    fn a_result_crosses_and_its_native_value_moves() {
        use crate::program::model::island::{ERR, NATIVE, OK, STR};

        #[derive(Clone)]
        struct Handle(u8);
        super::moves(|value| {
            value
                .read_lock::<Handle>()
                .map(|handle| Ok(Box::new(handle.0) as Box<dyn std::any::Any>))
        });
        let model = &empty_model();
        let mut natives = Vec::new();

        let mut out = Vec::new();
        let error = crate::result::err(Dynamic::from(crate::ImmutableString::from("no")));
        model
            .island_write_in(&error, None, &mut out, &mut natives, 0)
            .unwrap();
        let mut expected = vec![ERR, STR];
        expected.extend_from_slice(&2_u64.to_le_bytes());
        expected.extend_from_slice(b"no");
        assert_eq!(out, expected);

        let mut out = Vec::new();
        let ok = crate::result::ok(Dynamic::UNIT);
        let failed = crate::result::err(Dynamic::from(Handle(7)));
        model
            .island_write_in(&ok, None, &mut out, &mut natives, 0)
            .unwrap();
        model
            .island_write_in(&failed, None, &mut out, &mut natives, 0)
            .unwrap();
        let mut expected = vec![OK, crate::program::model::island::UNIT, ERR, NATIVE];
        expected.extend_from_slice(&0_u64.to_le_bytes());
        assert_eq!(out, expected);
        let [moved] = natives.as_slice() else {
            panic!("{} natives", natives.len());
        };
        assert_eq!(moved.downcast_ref::<u8>(), Some(&7));
    }

    /// The model of a program that declares no script type.
    fn empty_model() -> crate::program::model::Model {
        crate::program::model::Model::new(crate::program::GenerationId::issue(), [], Box::default())
    }
}

/// A native trait object's program value is shared by `&self` calls at
/// any depth, the one value and not a copy, and taken by a `&mut self`
/// call only while none runs; a `&mut self` call beside another call is
/// rustc's borrow conflict (#1302).
#[cfg(test)]
#[test]
fn shared_calls_share_a_kept_value_and_a_mutable_one_takes_it() {
    let handle = keep(Dynamic::from(1_i64));
    let outer = take_kept(handle, Borrow::Shared).unwrap();
    let inner = take_kept(handle, Borrow::Shared).unwrap();
    assert!(outer.is_shared() && inner.is_shared());
    assert_eq!(inner.as_int(), Ok(1));
    let conflict = take_kept(handle, Borrow::Mutable).unwrap_err();
    assert!(conflict.starts_with("error[E0502]"), "{conflict}");
    put_kept(handle, Borrow::Shared, inner);
    put_kept(handle, Borrow::Shared, outer);
    let taken = take_kept(handle, Borrow::Mutable).unwrap();
    // The share ended, so the value comes out of its cell, not copied.
    assert!(!taken.is_shared());
    let conflict = take_kept(handle, Borrow::Shared).unwrap_err();
    assert!(conflict.starts_with("error[E0502]"), "{conflict}");
    let conflict = take_kept(handle, Borrow::Mutable).unwrap_err();
    assert!(conflict.starts_with("error[E0499]"), "{conflict}");
    // A `&mut self` call's change is there at the next call.
    drop(taken);
    put_kept(handle, Borrow::Mutable, Dynamic::from(2_i64));
    assert_eq!(take_kept(handle, Borrow::Shared).unwrap().as_int(), Ok(2));
    __rawr_island_release_v1(handle);
    assert!(take_kept(handle, Borrow::Shared).is_err());
}

/// What native code borrows of a kept value through its `&self` calls is
/// pinned with the value in place, once however often it is read, and let
/// go when the value is next taken `&mut`: a page whose label is read and
/// renamed in a loop pins one string, never one per call (#1322, #1321).
#[cfg(test)]
#[test]
fn a_kept_value_s_pins_stay_flat_and_go_at_its_next_mutable_take() {
    let pinned = |handle: u64| {
        // SAFETY: a `&self` share of the value is held while they're read.
        unsafe { pins_of(handle).unwrap().as_ref() }
    };
    let handle = keep(Dynamic::from(ImmutableString::from("clicks")));
    for round in 0..100 {
        let label = take_kept(handle, Borrow::Shared).unwrap();
        let text = label.flatten_clone().into_immutable_string().unwrap();
        for _ in 0..10 {
            let read = pinned(handle).pin(text.clone());
            assert!(std::ptr::eq(read, text.as_str()));
        }
        assert_eq!(pinned(handle).len(), 1);
        put_kept(handle, Borrow::Shared, label);
        let renamed = take_kept(handle, Borrow::Mutable).unwrap();
        assert!(pinned(handle).is_empty());
        drop(renamed);
        let name = ImmutableString::from(format!("name {round}"));
        put_kept(handle, Borrow::Mutable, Dynamic::from(name));
    }
    __rawr_island_release_v1(handle);
}

/// What of `main` a running program compares: its text without comments
/// or layout, strings and characters as written, up to its closing brace.
#[cfg(test)]
#[test]
fn main_text_ignores_layout_and_comments_and_stops_at_its_brace() {
    let one = "// rawr\nuse x::y;\n\nfn main() {\n    // a comment\n    let s = \"}\";\n    let c = '}';\n    run(|t| { t + 1 }, 40);\n}\n\nfn step() {}\n";
    let moved = "// rawr\nuse x::y;\nfn helper() -> i64 { 2 }\n\nfn  main()  {\n    let s = \"}\"; /* note */\n    let c = '}';\n    run(|t| {\n        t + 1\n    }, 40);\n}\n";
    let edited = one.replace("40", "50");
    let text = main_text(one).unwrap();
    assert!(text.starts_with("fn main() {"), "{text}");
    assert!(text.ends_with("40); }"), "{text}");
    assert_eq!(main_text(moved), main_text(one));
    assert_ne!(main_text(&edited), main_text(one));
    assert_eq!(main_text("fn domain() {}"), None);
}
