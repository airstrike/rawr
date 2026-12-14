//! Script types and functions where native generic code needs Rust types
//! (D594).
//!
//! A generic Rust item a script calls with its own types, as
//! `iced::run(update, view)` is called with the program's `State`,
//! `Message`, `update` and `view`, is built in the runner at Rust types the
//! runner generates for them:
//!
//! - A script type is a [`Proxy`] newtype named as the script names it, in
//!   the project's own crate, so `type_name` and `TypeId` are its own and a
//!   bound such as `Default` is its own implementation's. A universe
//!   runner (rawr-import's `universe`), which serves many programs, names it
//!   by its index in the program's definition order (`__RawrScript0`, ..)
//!   instead, and finds its `Default` by that index. A module with its own
//!   `main` is a program of its own there, whose types count from zero. The proxy holds a
//!   shared handle to the script value, so native code that lends it to
//!   script code lends the value itself, and nothing is copied.
//! - A script function is a [`Slot`]: a function item the runner
//!   generates, which calls the script function in the generation current
//!   where native code calls it (D553). Two functions are two slots, of
//!   two Rust types, as two Rust functions are, and each is zero-sized.
//!
//! The runner's generated code reaches script code only through this
//! module; it names no crate (D497).

use crate::{Dynamic, RawrResultOf};

/// A script value where native generic code takes a Rust type: what a
/// runner's newtype for a script type holds (D594).
///
/// It holds the value by a shared handle. Native code that lends the
/// proxy to a script function, as `view(&state)` or `update(&mut state,
/// message)`, lends the handle, so the function reads and changes the
/// value itself. Script strings that native values borrow from it while
/// it is lent shared are held in its [`Pins`](crate::scope::Pins).
pub struct Proxy {
    value: Dynamic,
    pins: crate::scope::Pins,
}

impl Proxy {
    /// The proxy of `value`, which it now owns.
    #[must_use]
    pub fn new(value: Dynamic) -> Self {
        let value = value.into_shared();
        // A save that changes the value's type's fields rewrites it in its
        // cell (#2026).
        crate::types::nominal::roots::hold(&value);
        Self {
            value,
            pins: crate::scope::Pins::new(),
        }
    }

    /// The proxy of the script value an argument's `place` holds: a handle
    /// to it when script code shares it, as a borrow of `self` or of a
    /// state native code lent does (`Canvas::new(self)`), and else the
    /// value itself, which the call takes.
    pub fn from_place(place: &mut Dynamic) -> Self {
        if place.is_shared() {
            Self::new(place.clone())
        } else {
            Self::new(place.take())
        }
    }

    /// The proxy of a value `make` gives where it can, which is made the
    /// first time the value is used where `make` gives `Some`. A script
    /// function native code calls on a thread with no arena for the native
    /// values it takes, as iced's executor calls `Message::Loaded` for
    /// `Task::map`, runs so on the owner thread, where its message is
    /// delivered.
    #[must_use]
    pub fn deferred(make: impl FnMut() -> Option<Dynamic> + Send + 'static) -> Self {
        Self::new(Dynamic::from(Deferred(std::sync::Arc::new(
            std::sync::Mutex::new(Made::Pending(Box::new(make))),
        ))))
    }

    /// Make a deferred value where it can be made, and hold it from then on.
    fn settle(&self) {
        let Some(deferred) = self.value.read_lock::<Deferred>().map(|held| held.clone()) else {
            return;
        };
        let mut made = deferred
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let value = match &mut *made {
            Made::Made(value) => value.clone(),
            Made::Pending(make) => match make() {
                Some(value) => {
                    *made = Made::Made(value.clone());
                    value
                }
                None => return,
            },
        };
        drop(made);
        // Another handle to the one shared value, which it writes.
        let mut handle = self.value.clone();
        if let Some(mut held) = handle.write_lock::<Dynamic>() {
            *held = value.flatten();
        }
    }

    /// The value as it is held, still to be made where it is first used
    /// when it is deferred ([`settled`]).
    pub fn into_pending(self) -> Dynamic {
        self.value
    }

    /// The value, given back to script code: the value itself when no
    /// handle to it remains elsewhere.
    pub fn into_dynamic(self) -> Dynamic {
        self.settle();
        self.value.flatten()
    }

    /// The value, lent shared to a script function for one call, as
    /// `view(&state)` takes it.
    pub fn lend(&self) -> Dynamic {
        self.settle();
        // What a lending call's output borrowed of it, which native code
        // holds no longer (`Object::lending`).
        self.pins.end_leases();
        self.value.clone()
    }

    /// The value, lent `&mut` to a script function for one call, as
    /// `update(&mut state, message)` takes it. No native value can borrow
    /// a string of it any longer, so its pins are let go.
    pub fn lend_mut(&mut self) -> Dynamic {
        self.settle();
        self.pins.clear();
        self.value.clone()
    }

    /// A call of the impl's method whose output borrows the value `&'b
    /// mut`, and each `&'b mut` input native code lends it, past the call,
    /// as [`Object::lending`] makes one for a trait's stand-in: the runner's
    /// impl of iced's `Widget` for a program's type gives its `overlay`'s
    /// elements so (#2698).
    #[cfg(feature = "rust-import")]
    pub fn lending<'b, R>(
        &'b mut self,
        call: impl FnOnce(&mut Self, crate::scope::Nonce) -> Dynamic,
        give: impl FnOnce(&mut crate::scope::Region<'b>, Dynamic) -> R,
    ) -> R {
        let mut region = crate::scope::Region::<'b>::lending();
        let nonce = region.nonce();
        let value = crate::scope::open_anchored(&mut region, || call(self, nonce));
        let output = give(&mut region, value);
        let leases = region.take_leases();
        self.pins.lease(leases, region);
        output
    }

    /// Store what a script function that took the value `&mut` left in
    /// its place: the value it changed in place through the lent handle,
    /// or one it assigned whole.
    pub fn restore(&mut self, value: Dynamic) {
        self.settle();
        if shares(&self.value, &value) {
            return;
        }
        let value = value.flatten();
        if let Some(mut held) = self.value.write_lock::<Dynamic>() {
            *held = value;
            return;
        }
        self.value = value.into_shared();
        crate::types::nominal::roots::hold(&self.value);
    }

    /// Store `value` where a borrow of the value reaches it, as a store
    /// through a native borrow guard of a script value does (D1199.2): the
    /// value's own handle stored back changes nothing, and any other value
    /// is written into that handle in place. Every reference rooted at the
    /// handle still reaches the value, since the handle is never replaced.
    pub fn store(&mut self, value: Dynamic) {
        #[cfg(debug_assertions)]
        let held = self.value.clone();
        self.restore(value);
        #[cfg(debug_assertions)]
        assert!(
            shares(&held, &self.value),
            "rawr: a script value native storage holds keeps its own handle, which \
             references into it are rooted at"
        );
    }

    /// The strings native values borrow from the value while it is lent
    /// shared.
    #[must_use]
    pub const fn pins(&self) -> &crate::scope::Pins {
        &self.pins
    }

    /// The `Default` of the script type at `path` (`State`, `app::State`):
    /// its own `impl Default`, or the derived one. A panic when it has
    /// none, as rustc would refuse the call.
    #[must_use]
    pub fn default_of(path: &str) -> Self {
        match default_of(path) {
            Ok(value) => Self::new(value),
            Err(error) => panic!("{}", crate::future::message(&error)),
        }
    }
}

/// `value`, made where it is used now when it is one [`Proxy::into_pending`]
/// gave of a deferred value, as the output of a future polled on another
/// thread is made in the arena of the call that takes it (#1957).
pub fn settled(value: Dynamic) -> Dynamic {
    if value.read_lock::<Deferred>().is_none() {
        return value;
    }
    Proxy::new(value).into_dynamic()
}

/// A value [`Proxy::deferred`] makes, shared by the proxy's copies.
#[derive(Clone)]
struct Deferred(std::sync::Arc<std::sync::Mutex<Made>>);

enum Made {
    Pending(Box<dyn FnMut() -> Option<Dynamic> + Send>),
    Made(Dynamic),
}

/// Whether `a` and `b` are handles to one shared value.
fn shares(a: &Dynamic, b: &Dynamic) -> bool {
    use crate::types::dynamic::Union;
    match (&a.0, &b.0) {
        (Union::Shared(a, ..), Union::Shared(b, ..)) => crate::Shared::ptr_eq(a, b),
        _ => false,
    }
}

impl Clone for Proxy {
    /// The script type's own `Clone` where the program wrote one, and else
    /// a copy, as a derived `Clone` makes. Rust code clones where it calls
    /// `clone`, so this copy is the one Rust makes.
    fn clone(&self) -> Self {
        self.settle();
        let copy = self.value.flatten_clone();
        Self::new(match crate::future::clone_value(&copy) {
            Some(Ok(cloned)) => cloned,
            Some(Err(error)) => panic!("{}", crate::future::message(&error)),
            None => copy,
        })
    }
}

impl PartialEq for Proxy {
    /// The script type's own `PartialEq` where the program wrote one, and
    /// else as a derived one compares: Rawr's checker holds a script type
    /// a native bound asks `PartialEq` of to having it.
    fn eq(&self, other: &Self) -> bool {
        self.settle();
        other.settle();
        let (lhs, rhs) = (self.value.flatten_clone(), other.value.flatten_clone());
        match crate::future::equal(&lhs, &rhs) {
            Some(Ok(equal)) => equal,
            Some(Err(error)) => panic!("{}", crate::future::message(&error)),
            None => crate::host::value::structural_equal(&lhs, &rhs),
        }
    }
}

impl Proxy {
    /// `partial_cmp` of the two values, or with `total` their `cmp`, by
    /// their script type's own `PartialOrd` or `Ord` where the program
    /// wrote one, and else as a derived one orders them (D1137.4).
    ///
    /// # Panics
    ///
    /// When no program runs, or the program's impl fails.
    #[must_use]
    pub fn compare(&self, other: &Self, total: bool) -> Option<std::cmp::Ordering> {
        self.settle();
        other.settle();
        let (lhs, rhs) = (self.value.flatten_clone(), other.value.flatten_clone());
        match crate::future::compare(&lhs, &rhs, total) {
            Some(Ok(order)) => order,
            Some(Err(error)) => panic!("{}", crate::future::message(&error)),
            None => panic!("rawr: no program orders a program value"),
        }
    }

    /// The value's text as its script type's own `Display` writes it, as
    /// a runner's newtype's `Display` gives it, and else its `Debug` text.
    ///
    /// # Errors
    ///
    /// When the formatter fails.
    pub fn display(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.settle();
        let value = self.value.flatten_clone();
        match crate::future::display(&value) {
            Some(Ok(text)) => f.write_str(&text),
            Some(Err(error)) => panic!("{}", crate::future::message(&error)),
            None => std::fmt::Debug::fmt(self, f),
        }
    }
}

impl std::fmt::Debug for Proxy {
    /// The script type's derived `Debug` text.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.settle();
        match self.value.read_lock::<Dynamic>() {
            Some(value) => match crate::future::debug(&value) {
                Some(text) => f.write_str(&text),
                None => std::fmt::Debug::fmt(&*value, f),
            },
            None => std::fmt::Debug::fmt(&self.value, f),
        }
    }
}

impl Proxy {
    /// Whether the value is of the script type at `path`: the tag a runner's
    /// class stand-in reads to pick the program impl a value's type writes
    /// (D1125.1).
    #[must_use]
    pub fn is_of(&self, path: &str) -> bool {
        self.settle();
        let value = self.value.flatten_clone();
        crate::future::is_of(&value, path)
    }

    /// Whether `self` and `other` hold values of one script type, as two
    /// values a class stand-in compares must (D1125.5).
    #[must_use]
    pub fn same_type(&self, other: &Self) -> bool {
        self.settle();
        other.settle();
        let (lhs, rhs) = (self.value.flatten_clone(), other.value.flatten_clone());
        let identity = |value: &Dynamic| match &value.0 {
            crate::types::dynamic::Union::Struct(value, ..) => Some(value.identity().clone()),
            crate::types::dynamic::Union::Enum(value, ..) => Some(value.identity().clone()),
            _ => None,
        };
        identity(&lhs) == identity(&rhs)
    }
}

/// One of std's types that Rawr's own std holds as its Rust value
/// (rawr-import's `classify::std_binding`): a crate's `PathBuf` or
/// `io::Error` is the program's, so native code takes, gives and borrows
/// the value itself.
pub trait Std: Sized + 'static {
    /// What a shared borrow of a script value of this type lends native
    /// code: the Rust value it holds.
    type Lent: std::ops::Deref<Target = Self>;

    /// The script value holding `self`.
    fn give(self) -> Dynamic;

    /// The Rust value a script value holds, moved out of it.
    fn take(value: Dynamic) -> Option<Self>;

    /// The Rust value a script value holds, lent for a call. `arena` is
    /// the calling runner's, where a value a crate's value lends is reached
    /// ([`Borrow`]).
    fn lend(value: Dynamic, arena: &mut dyn std::any::Any) -> Option<Self::Lent>;

    /// The script value of a `&Self` a crate's value lends (#680), as a
    /// `&self` method's `&io::Error` borrows from its receiver: `borrow`
    /// reaches the value where its owner holds it at each use, so none is
    /// copied. `None` for a type whose borrow crosses as a copy, as a
    /// `&Path` does.
    fn borrowed(borrow: Borrow<Self>) -> Option<Dynamic> {
        let _ = borrow;
        None
    }
}

/// A borrow of a `T` a crate's value lends (`Std::borrowed`): given the
/// runner's arena, or `None` to reach it itself, it claims the owner and
/// gives a guard that derefs to the borrowed value while it lives, or why
/// the owner can't be reached.
pub type Borrow<T> = std::sync::Arc<
    dyn Fn(Option<&mut dyn std::any::Any>) -> RawrResultOf<Lending<T>> + Send + Sync,
>;

/// A guard a [`Borrow`] gives, which holds the owner claimed.
pub type Lending<T> = Box<dyn std::ops::Deref<Target = T> + Send>;

/// A std value a script value shares, lent for a call: one it holds, or
/// one a crate's value lends ([`Borrow`]).
pub enum Shared<T: 'static> {
    /// The value the script value holds.
    Held(std::sync::Arc<T>),
    /// The value where a crate's value holds it, its owner claimed.
    Borrowed(Lending<T>),
}

impl<T: 'static> std::ops::Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        match self {
            Self::Held(value) => value,
            Self::Borrowed(lending) => lending,
        }
    }
}

/// A std value a script value holds as itself, lent for a call.
pub struct Lent<T>(T);

impl<T> std::ops::Deref for Lent<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

macro_rules! std_held {
    ($($ty:ty),*) => {$(
        impl Std for $ty {
            type Lent = Lent<Self>;

            fn give(self) -> Dynamic {
                Dynamic::from(self)
            }

            fn take(value: Dynamic) -> Option<Self> {
                value.try_cast::<Self>()
            }

            fn lend(value: Dynamic, _arena: &mut dyn std::any::Any) -> Option<Lent<Self>> {
                value.try_cast::<Self>().map(Lent)
            }
        }
    )*};
}

std_held!(
    std::any::TypeId,
    std::path::PathBuf,
    std::ffi::OsString,
    std::io::ErrorKind,
    std::io::SeekFrom
);

/// One of std's generic types Rawr's own std holds as its Rust value at
/// Rawr's values (`std_facade::held`), as `io::Cursor<T>` is a
/// `Cursor<Dynamic>`: native code takes and gives it at its own `T`, as
/// image's `ImageReader::new` takes a `Cursor<Bytes>`, each value it holds
/// made where it crosses.
pub trait StdOf<T>: Sized {
    /// The Rust value a script value holds, moved out of it, its value made
    /// a `T` by `inner`. `None` when the script value holds none.
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>>;

    /// The script value holding `self`, its `T` made a script value by
    /// `inner`.
    ///
    /// # Errors
    ///
    /// When `inner` fails.
    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E>;
}

/// The `Default` of the script type at `path`, in the generation current
/// on this thread.
pub fn default_of(path: &str) -> RawrResultOf<Dynamic> {
    let _entry = crate::future::entry();
    let program = crate::future::current_program()
        .ok_or_else(|| crate::future::error("rawr: no program runs script code on this thread"))?;
    program.default_of(path).unwrap_or_else(|| {
        Err(crate::future::error(format!(
            "rawr: the script type `{path}` has no `Default`"
        )))
    })
}

/// A function of a script impl where a runner's impl for the owner's proxy
/// calls it (D594): the function the running program holds at its path,
/// its owner's path and the member (`Arc::Program<Message>::draw`). Each
/// thread that calls it finds it once per generation, with the witness of
/// each parameter, and keeps what it found by the member's place in the
/// runner, so a call looks up no path and takes no lock.
pub struct Member {
    path: &'static str,
}

thread_local! {
    /// What each member this thread called was found as, by the
    /// [`Member`]'s address or the [`Object`]'s path, in the generation it
    /// was found in.
    static FOUND: std::cell::RefCell<std::collections::HashMap<Place, std::sync::Arc<Found>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// What a [`Member`] found in one generation.
struct Found {
    program: crate::future::Program,
    callable: crate::future::Callable,
    witnesses: Box<[Option<crate::host::runtime::Witness>]>,
}

impl Member {
    /// The member at `path`, found at its first call.
    #[must_use]
    pub const fn new(path: &'static str) -> Self {
        Self { path }
    }

    /// Begin a call from native code into the member, in the generation
    /// current on this thread once a newer one offered is admitted, so an
    /// edit to its body takes effect at the next call. A panic with the
    /// reason when no program holds it, as a Rust function that fails does.
    pub fn enter(&self) -> Call {
        let _entry = crate::future::entry();
        let found = self
            .found()
            .unwrap_or_else(|error| panic!("{}", crate::future::message(&error)));
        Call { found }
    }

    /// The member in the generation current on this thread ([`found`]).
    fn found(&self) -> RawrResultOf<std::sync::Arc<Found>> {
        found(Place::Static(std::ptr::from_ref(self).addr()), self.path)
    }
}

/// Where a thread keeps what a member was found as: by a [`Member`]'s
/// address, or by the path an [`Object`] holds.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Place {
    Static(usize),
    #[cfg(feature = "rust-import")]
    Path(crate::ImmutableString),
}

/// The member at `path` in the generation current on this thread, found
/// again only when that generation is another than this thread found it
/// in at `place`.
fn found(place: Place, path: &str) -> RawrResultOf<std::sync::Arc<Found>> {
    let program = crate::future::current_program()
        .ok_or_else(|| crate::future::error("rawr: no program runs script code on this thread"))?;
    // A thread whose own values are being dropped finds it each call.
    let kept = FOUND
        .try_with(|found| found.borrow().get(&place).cloned())
        .ok()
        .flatten()
        .filter(|found| {
            std::ptr::addr_eq(
                std::sync::Arc::as_ptr(&found.program),
                std::sync::Arc::as_ptr(&program),
            )
        });
    if let Some(found) = kept {
        return Ok(found);
    }
    let function = program.member(path).ok_or_else(|| {
        crate::future::error(format!("rawr: the running program has no `{path}`"))
    })?;
    let found = std::sync::Arc::new(Found {
        witnesses: program.member_witnesses(path).into_boxed_slice(),
        callable: crate::future::Callable::of_item(function, program.clone()),
        program,
    });
    // The one found before drops once the table is let go, as its drop may
    // call back into script code.
    let before = FOUND
        .try_with(|kept| kept.borrow_mut().insert(place, found.clone()))
        .ok()
        .flatten();
    drop(before);
    Ok(found)
}

/// A program's value of any type as a crate trait's object (#2698): what
/// the runner's one stand-in for the trait holds. Each method of the
/// trait calls the member of the value's impl the coercion named, found
/// in the generation current where native code calls it, as a proxy's
/// impl calls its [`Member`], so a program type no runner was built for,
/// a crate's generic type at the program's arguments among them, is the
/// trait's object with no rebuild.
#[cfg(feature = "rust-import")]
pub struct Object {
    proxy: Proxy,
    members: std::sync::Arc<[(crate::ImmutableString, crate::ImmutableString)]>,
}

#[cfg(feature = "rust-import")]
impl Object {
    /// The object of the program's value `value` coerced to the trait
    /// (`object::PROGRAM`). A panic when it is not one, as the adapter
    /// reads it only under that tag.
    #[must_use]
    pub fn new(value: Dynamic) -> Self {
        let program = value
            .try_cast_result::<crate::object::Program>()
            .unwrap_or_else(|_| panic!("rawr: a program's trait object crossed as another value"));
        Self {
            proxy: Proxy::new(program.value),
            members: program.members,
        }
    }

    /// A second object of the same value, shared with this one, as the
    /// trait's own body for a provided method takes it.
    #[must_use]
    pub fn share(&self) -> Self {
        Self {
            proxy: Proxy::new(self.proxy.lend()),
            members: self.members.clone(),
        }
    }

    /// Whether the value's impl writes `method`, which the trait's own
    /// body runs where it doesn't.
    #[must_use]
    pub fn writes(&self, method: &str) -> bool {
        self.members.iter().any(|(name, _)| name == method)
    }

    /// Begin a call of the impl's `method` from native code, as
    /// [`Member::enter`] does. A panic when the impl has none.
    #[must_use]
    pub fn enter(&self, method: &str) -> Call {
        let _entry = crate::future::entry();
        let path = self
            .members
            .iter()
            .find(|(name, _)| name == method)
            .map(|(_, path)| path.clone())
            .unwrap_or_else(|| panic!("rawr: a program's trait object has no `{method}`"));
        let found = found(Place::Path(path.clone()), &path)
            .unwrap_or_else(|error| panic!("{}", crate::future::message(&error)));
        Call { found }
    }

    /// The value, lent shared for one call ([`Proxy::lend`]).
    pub fn lend(&self) -> Dynamic {
        self.proxy.lend()
    }

    /// `defaults`, the value whose impl runs a provided method's body
    /// where the program's impl writes none, kept in the value's pins for
    /// as long as `self` is borrowed: a provided method whose output
    /// borrows its `&'b mut` receiver, as iced's `overlay` of a widget
    /// that writes none, gives what borrows it for `'b` (#2698).
    pub fn defaulted<D: 'static>(&mut self, defaults: D) -> &mut D {
        // What an earlier call kept, which nothing borrows now that `self`
        // is borrowed `&mut` again.
        self.proxy.pins.end_leases();
        let place = self.proxy.pins.keep_leased(defaults);
        // SAFETY: `keep_leased` made the place from a box it keeps until
        // the pins let their leases go, which only a borrow of `self`
        // does, and the result borrows `self` exclusively for `'b`. No
        // other reference is made from the place.
        unsafe { &mut *place }
    }

    /// A call of the impl's method whose output borrows the value `&'b
    /// mut`, and each `&'b mut` input native code lends it, past the call,
    /// as iced's `overlay<'b>(&'b mut self, tree: &'b mut Tree, ..)` gives
    /// elements that borrow both (#2698). `call` runs in a lending region
    /// at `'b` whose nonce it takes, so each crate call the impl makes
    /// that borrows so makes its output there ([`Region::lending`]), and
    /// `give` takes what the impl gave out of that region at `'b`. What
    /// those calls borrow of the value is kept in its pins, with the
    /// region, while native code may hold the output: rustc ends the
    /// output's borrow of the value before native code reaches it again,
    /// and that is where the pins let them go.
    ///
    /// [`Region::lending`]: crate::scope::Region::lending
    pub fn lending<'b, R>(
        &'b mut self,
        call: impl FnOnce(&mut Self, crate::scope::Nonce) -> Dynamic,
        give: impl FnOnce(&mut crate::scope::Region<'b>, Dynamic) -> R,
    ) -> R {
        let mut region = crate::scope::Region::<'b>::lending();
        let nonce = region.nonce();
        let value = crate::scope::open_anchored(&mut region, || call(self, nonce));
        let output = give(&mut region, value);
        let leases = region.take_leases();
        self.proxy.pins.lease(leases, region);
        output
    }

    /// The value, lent `&mut` for one call ([`Proxy::lend_mut`]).
    pub fn lend_mut(&mut self) -> Dynamic {
        self.proxy.lend_mut()
    }

    /// Store what a call that took the value `&mut` left in its place
    /// ([`Proxy::restore`]).
    pub fn restore(&mut self, value: Dynamic) {
        self.proxy.restore(value);
    }

    /// The value, given back whole ([`Proxy::into_dynamic`]).
    pub fn into_dynamic(self) -> Dynamic {
        self.proxy.into_dynamic()
    }

    /// The strings native values borrow from the value while it is lent
    /// shared.
    #[must_use]
    pub const fn pins(&self) -> &crate::scope::Pins {
        self.proxy.pins()
    }
}

/// One call from native code into a [`Member`], in one generation.
/// One call from native code into a [`Member`], in one generation.
pub struct Call {
    found: std::sync::Arc<Found>,
}

impl Call {
    /// The witness of each parameter of the member, where it has one: a
    /// native value native code gives it is attested as its parameter's
    /// type, so script code reads it as that type.
    #[must_use]
    pub fn witnesses(&self) -> &[Option<crate::host::runtime::Witness>] {
        &self.found.witnesses
    }

    /// Call the member with `arguments`. Each index in `mutable` is an
    /// argument it takes `&mut`, as in [`Slot::call`]. A panic with the
    /// reason when it fails, as a Rust function that fails does.
    pub fn call(&self, arguments: &mut [Dynamic], mutable: &[usize]) -> Dynamic {
        let _entry = crate::future::entry();
        self.found
            .callable
            .call_places_in(&self.found.program, arguments, mutable)
            .unwrap_or_else(|error| panic!("{}", crate::future::message(&error)))
    }
}

/// A script function where native generic code takes a callable: what a
/// runner's generated function item calls (D594). The runner keeps one
/// per script function, set each time script code passes the function,
/// and the function item reads it, so the item itself captures nothing:
/// a function item native code kept calls what the latest pass set, and
/// that callable runs in the current generation (D553.1). The function
/// and its parameters' witnesses fill it together, so one read gives one
/// pass's pair.
pub struct Slot(std::sync::RwLock<Option<std::sync::Arc<Filled>>>);

/// What one pass of a script function fills a [`Slot`] with: the function,
/// and the witness of each of its parameters, where it has one.
pub struct Filled {
    callable: crate::future::Callable,
    witnesses: Box<[Option<crate::host::runtime::Witness>]>,
}

impl Default for Slot {
    fn default() -> Self {
        Self::new()
    }
}

impl Slot {
    /// A slot no function fills yet.
    #[must_use]
    pub const fn new() -> Self {
        Self(std::sync::RwLock::new(None))
    }

    /// Fill the slot with the script function `function` and the
    /// `witnesses` of its parameters.
    pub fn set(
        &self,
        function: Dynamic,
        witnesses: Vec<Option<crate::host::runtime::Witness>>,
    ) -> RawrResultOf<()> {
        let filled = Filled {
            callable: crate::future::Callable::new(function)?,
            witnesses: witnesses.into_boxed_slice(),
        };
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::sync::Arc::new(filled));
        Ok(())
    }

    /// What the slot holds now, for one call to read whole. A panic when
    /// no pass filled it yet, as a Rust function that fails does.
    #[must_use]
    pub fn filled(&self) -> std::sync::Arc<Filled> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| panic!("rawr: a slot was called before it was filled"))
    }
}

impl Filled {
    /// The witness of each parameter of the function, where it has one.
    #[must_use]
    pub fn witnesses(&self) -> &[Option<crate::host::runtime::Witness>] {
        &self.witnesses
    }

    /// Call the function with `arguments`. Each index in `mutable` is an
    /// argument the function takes `&mut`: it is the function's own place
    /// afterwards, changed in place or given back.
    pub fn call(&self, arguments: &mut [Dynamic], mutable: &[usize]) -> RawrResultOf<Dynamic> {
        self.callable.call_places(arguments, mutable)
    }

    /// [`Filled::call`], or a panic with the error's message, as a Rust
    /// function that fails does.
    pub fn invoke(&self, arguments: &mut [Dynamic], mutable: &[usize]) -> Dynamic {
        self.call(arguments, mutable)
            .unwrap_or_else(|error| panic!("{}", crate::future::message(&error)))
    }
}

/// `scan` over each value the script closure `value` captured, which it
/// may change: `value` holds the changed captures after. A value that is
/// no closure, or captured nothing, is left as it is.
pub fn rebind_captures(value: &mut Dynamic, scan: impl FnMut(&mut Dynamic)) {
    let Some(function) = value
        .read_lock::<crate::item::Value>()
        .map(|function| function.clone())
    else {
        return;
    };
    if function.captures().is_empty() {
        return;
    }
    let mut captures = function.captures().to_vec();
    captures.iter_mut().for_each(scan);
    *value = Dynamic::from(function.bind(captures));
}

pub use crate::std_facade::panic::adapting;
pub use crate::std_value::counted::Link;

/// A rawr `Rc` or `Arc` of `value`, the handle of a crate value a crate's
/// own pointer holds, which `link` reads (#775).
pub fn counted(value: Dynamic, link: Link) -> Dynamic {
    crate::std_value::counted::native(value, link)
}

/// A new rawr `Rc` or `Arc` of `value`, the value Rust's own pointer to a
/// value that crosses by value held, as an `Arc<String>` a crate gives.
pub fn shared(value: Dynamic) -> Dynamic {
    crate::std_value::counted::new(value)
}

/// The value the rawr `Rc` or `Arc` `pointer` points to, rawr's strong
/// count of it, and whether `pointer` is rawr's only pointer to it, strong
/// or weak.
#[must_use]
pub fn pointee(pointer: &Dynamic) -> Option<(Dynamic, usize, bool)> {
    crate::std_value::counted::pointee(pointer)
}

/// Link the rawr `Rc` or `Arc` `pointer` to the crate's own pointer `link`
/// reads, where its value moved into one when it crossed (#775).
pub fn link(pointer: &Dynamic, link: Link) {
    crate::std_value::counted::link(pointer, link);
}

/// A rawr `Rc` or `Arc` of `value`, a value rawr holds as its own, standing
/// for the crate's own pointer in the runner's slot `home`, which `link`
/// reads (#2810): the pointer a crate gives that others share.
pub fn counted_at(value: Dynamic, home: Dynamic, link: Link) -> Dynamic {
    crate::std_value::counted::native_at(value, home, link)
}

/// The handle of the runner's slot the crate's own pointer the rawr `Rc`
/// or `Arc` `pointer` stands for sits in, when its value is one rawr holds
/// as its own and one crossed (#2810).
#[must_use]
pub fn pointer_home(pointer: &Dynamic) -> Option<Dynamic> {
    crate::std_value::counted::home(pointer)
}

/// The rawr `Rc` or `Arc` the rawr `Weak` `weak` upgrades to, `Some(None)`
/// once its value is gone, and `None` when `weak` is no `Weak` (#2810).
#[must_use]
pub fn upgraded(weak: &Dynamic) -> Option<Option<Dynamic>> {
    crate::std_value::counted::with_weak(weak, |pointer| pointer.upgrade().map(Dynamic::from))
}

/// Link the rawr `Rc` or `Arc` `pointer`, of a value rawr holds as its
/// own, to the crate's own pointer in the runner's slot `home`, which
/// `link` reads, where it crossed while rawr shares it (#2810).
pub fn link_at(pointer: &Dynamic, home: Dynamic, link: Link) {
    crate::std_value::counted::link_at(pointer, home, link);
}

/// A crate value a program lends a `self: Pin<&mut Self>` method, as
/// `Future::poll`, pinned where it is. The runner's arena holds each value
/// in a box of its own, and a lease lends it in that box, so it stays put
/// from one call to the next. Only a move by value takes it out, which the
/// program's `Pin::new_unchecked` promises won't happen and `pin!` rules
/// out, as in Rust.
#[doc(hidden)]
pub fn pin_in_place<T: ?Sized>(value: &mut T) -> std::pin::Pin<&mut T> {
    // SAFETY: `value` is in its arena box, which no lease moves; a value
    // pinned there moves only by value, which the program's pinning rules
    // out as Rust's does.
    unsafe { std::pin::Pin::new_unchecked(value) }
}

/// Rawr's thread handle of a crate's `JoinHandle<T>`, as a crate's function
/// gives one: its `join` waits for the crate's thread and `give` makes the
/// thread's `T` rawr's, where it is joined, with the witness of `T` the
/// handle was attested with (#1266, #1275).
pub fn joined<T, F>(handle: std::thread::JoinHandle<T>, give: F) -> Dynamic
where
    T: Send + 'static,
    F: FnOnce(T, Option<&crate::host::runtime::Witness>) -> RawrResultOf<Dynamic> + Send + 'static,
{
    Dynamic::from(crate::eval::threads::Handle::native(handle, give))
}

/// Attest the value a crate's thread gives with `witness`, the witness of
/// its `T`, when `value` is rawr's handle of the thread: whether it is
/// one (#1275).
pub fn attest_joined(
    value: &Dynamic,
    witness: impl FnOnce() -> Option<crate::host::runtime::Witness>,
) -> bool {
    let Some(handle) = value.read_lock::<crate::eval::threads::Handle>() else {
        return false;
    };
    if let Some(witness) = witness() {
        handle.attest(witness);
    }
    true
}

/// The crate's `JoinHandle<T>` of rawr's thread handle `handle`, as a crate
/// takes one (#1274): the crate's own, as it gave it, or one of a thread
/// that joins the program's and makes what it gave a `T` with `make`.
/// `None` for a value that is no handle, or one already joined.
pub fn join_handle<T, F>(handle: Dynamic, make: F) -> Option<std::thread::JoinHandle<T>>
where
    T: Send + 'static,
    F: FnOnce(Dynamic) -> Result<T, String> + Send + 'static,
{
    handle
        .read_lock::<crate::eval::threads::Handle>()
        .map(|handle| handle.clone())?
        .take_native(make)
}
