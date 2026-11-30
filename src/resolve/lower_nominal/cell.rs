//! `std::cell::RefCell<T>`, Rust's cell whose value a shared reference may
//! change. At runtime it is a `Cell`, whose copies share one value, as a
//! moved or borrowed `RefCell` is one cell in Rust.
//!
//! A borrow is a `Guard`, which the cell counts until it is released.
//! `let mut v = cell.borrow_mut();` keeps its guard in a hidden local, so
//! the borrow lasts until the local's block ends, as Rust's `RefMut` does.
//! A borrow in an expression is released at the end of its statement. A
//! borrow that conflicts with one still held is Rust's panic.
//!
//! A `std::sync::Mutex<T>` is the same cell, whose `lock` is a mutable
//! borrow that waits for the one held, on whichever thread holds it, to be
//! released, as Rust's lock does. A guard's release, or the drop of its
//! last copy, wakes a waiting locker.

use super::*;

type BorrowToken = std::sync::Weak<Held>;

/// A `RefCell`: its value and the borrows it holds.
#[derive(Clone)]
pub struct Cell(crate::Shared<Inner>);

pub struct Inner {
    value: crate::Locked<Dynamic>,
    /// Whether this is a `Cell`, which `Debug` names, not a `RefCell`.
    plain: bool,
    /// Each held borrow's token and whether it is mutable. A borrow whose
    /// guard is gone is released.
    borrows: crate::Locked<Vec<(BorrowToken, bool)>>,
    /// A `Mutex`'s waiting lockers, woken as a lock is released.
    lockers: Option<Lockers>,
}

/// What a `Mutex`'s lock waits on.
struct Lockers {
    gate: std::sync::Mutex<()>,
    released: std::sync::Condvar,
}

/// One borrow of a cell, held while any copy of it lives.
#[derive(Clone)]
pub(super) struct Guard(crate::Shared<Held>);

/// What the copies of one borrow share. The cell's list holds it weakly,
/// so the borrow ends at its release or as its last copy drops, whichever
/// comes first, and a `Mutex`'s waiting locker wakes then.
struct Held {
    cell: crate::Shared<Inner>,
    released: std::sync::atomic::AtomicBool,
}

impl Guard {
    /// A new borrow of `cell`, mutable when `mutable`.
    fn of(cell: &crate::Shared<Inner>, mutable: bool) -> Self {
        let held = crate::Shared::new(Held {
            cell: cell.clone(),
            released: std::sync::atomic::AtomicBool::new(false),
        });
        crate::func::waited_write(&cell.borrows).push((crate::Shared::downgrade(&held), mutable));
        Self(held)
    }

    /// End the borrow before its copies drop: a borrow in an expression,
    /// at the end of its statement.
    fn release(&self) {
        if self
            .0
            .released
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let held = crate::Shared::as_ptr(&self.0);
        crate::func::waited_write(&self.0.cell.borrows).retain(|(token, _)| token.as_ptr() != held);
        if let Some(lockers) = &self.0.cell.lockers {
            lockers.release();
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !*self.released.get_mut()
            && let Some(lockers) = &self.cell.lockers
        {
            lockers.release();
        }
    }
}

// A cell's value and borrow list are held only for the read or store at
// hand, never while a script runs, so a conflict is another thread's, and
// each waits it out (#1823).
impl Inner {
    fn value(&self) -> Dynamic {
        crate::func::waited_read(&self.value).clone()
    }

    fn set(&self, value: Dynamic) -> Dynamic {
        std::mem::replace(&mut *crate::func::waited_write(&self.value), value)
    }

    /// Whether a borrow is held, and whether a held one is mutable.
    fn held(&self) -> (bool, bool) {
        let mut borrows = crate::func::waited_write(&self.borrows);
        borrows.retain(|(token, _)| token.strong_count() > 0);
        (
            !borrows.is_empty(),
            borrows.iter().any(|(_, mutable)| *mutable),
        )
    }
}

fn panic(message: &str) -> RawrResult {
    Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
}

fn cell(value: &Dynamic) -> Option<crate::Shared<Inner>> {
    if let Some(cell) = value.read_lock::<Cell>() {
        return Some(cell.0.clone());
    }
    value.read_lock::<Guard>().map(|guard| guard.0.cell.clone())
}

/// The value of a cell or a borrow, for `==`.
pub(super) fn value(value: &Dynamic) -> Option<Dynamic> {
    cell(value).map(|cell| cell.value())
}

/// The value of a `RefCell`, `Cell` or `Mutex`, not of a borrow of one:
/// what the cell's drop drops.
pub(super) fn owned_value(value: &Dynamic) -> Option<Dynamic> {
    value.read_lock::<Cell>().map(|cell| cell.0.value())
}

/// The cell's type name and value, for `Debug`.
pub(super) fn named_value(value: &Dynamic) -> Option<(&'static str, Dynamic)> {
    cell(value).map(|cell| {
        let name = if cell.plain { "Cell" } else { "RefCell" };
        (name, cell.value())
    })
}

/// A new cell of `value`, a `Cell` when `plain`.
pub(crate) fn made(value: Dynamic, plain: bool) -> Dynamic {
    Dynamic::from(Cell(crate::Shared::new(Inner {
        value: crate::Locked::new(value),
        plain,
        borrows: crate::Locked::new(Vec::new()),
        lockers: None,
    })))
}

/// A new `Mutex` of `value`.
fn mutex(value: Dynamic) -> Dynamic {
    Dynamic::from(Cell(crate::Shared::new(Inner {
        value: crate::Locked::new(value),
        plain: false,
        borrows: crate::Locked::new(Vec::new()),
        lockers: Some(Lockers {
            gate: std::sync::Mutex::new(()),
            released: std::sync::Condvar::new(),
        }),
    })))
}

/// Whether `value` is a `Mutex`, whose `Debug` is its own.
pub(super) fn is_mutex(value: &Dynamic) -> bool {
    value
        .read_lock::<Cell>()
        .is_some_and(|cell| cell.0.lockers.is_some())
}

impl Lockers {
    /// Wait for `inner`'s held borrow to be released, then hold one: Rust's
    /// `lock`. A borrow is released by its explicit release or by its last
    /// guard's drop, and each wakes a waiting locker under the gate, so a
    /// locker that saw the borrow held is waiting by the time it is woken.
    fn lock(&self, inner: &crate::Shared<Inner>) -> Guard {
        counted!(CellLock);
        let mut gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while inner.held().0 {
            counted!(CellWait);
            gate = self
                .released
                .wait(gate)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        Guard::of(inner, true)
    }

    /// Wake a locker, once a lock is released.
    fn release(&self) {
        counted!(CellRelease);
        let _gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.released.notify_one();
    }
}

/// A new `RefCell` of `value`.
pub(super) fn new(value: Dynamic) -> Dynamic {
    made(value, false)
}

/// Whether the cell `value` is borrowed; `None` when it is no cell.
pub(super) fn held(value: &Dynamic) -> Option<bool> {
    let cell = value.read_lock::<Cell>()?.0.clone();
    Some(cell.held().0)
}

/// A mutable borrow of the cell `value` when nothing borrows it.
pub(super) fn try_borrow_mut(value: &Dynamic) -> Option<Dynamic> {
    let inner = value.read_lock::<Cell>()?.0.clone();
    if inner.held().0 {
        return None;
    }
    Some(Dynamic::from(Guard::of(&inner, true)))
}

pub(super) fn invoke(op: PreludeOp, args: &mut FnCallArgs) -> RawrResult {
    if matches!(op, PreludeOp::CellNew | PreludeOp::PlainCellNew) {
        return Ok(made(args[0].take(), matches!(op, PreludeOp::PlainCellNew)));
    }
    if op == PreludeOp::MutexNew {
        return Ok(mutex(args[0].take()));
    }
    // An imported method's borrow guard: each read and store reaches the
    // native target through one call of its own, so there is no borrow to
    // release.
    #[cfg(feature = "rust-import")]
    {
        let place = args[0]
            .read_lock::<crate::island::place::Place>()
            .map(|place| place.clone());
        if let Some(place) = place {
            return match op {
                PreludeOp::CellGet => place.get(),
                PreludeOp::CellSet => place.set(args[1].take()).map(|_| Dynamic::UNIT),
                PreludeOp::CellRelease => Ok(Dynamic::UNIT),
                _ => Err(invariant("a borrow guard's place is read and stored only")),
            };
        }
    }
    let inner = cell(args[0]).ok_or_else(|| invariant("a `RefCell` is not one at runtime"))?;
    match op {
        PreludeOp::CellBorrow if let Some(lockers) = &inner.lockers => {
            Ok(Dynamic::from(lockers.lock(&inner)))
        }
        PreludeOp::CellBorrow => {
            let mutable = args[1].as_bool().unwrap_or(false);
            let (held, held_mutably) = inner.held();
            if mutable && held {
                return panic("already borrowed: BorrowMutError");
            }
            if held_mutably {
                return panic("already mutably borrowed: BorrowError");
            }
            Ok(Dynamic::from(Guard::of(&inner, mutable)))
        }
        PreludeOp::CellGet => Ok(inner.value()),
        PreludeOp::CellSet => {
            let _ = inner.set(args[1].take());
            Ok(Dynamic::UNIT)
        }
        PreludeOp::CellRelease => {
            if let Some(guard) = args[0].read_lock::<Guard>() {
                guard.release();
            }
            Ok(Dynamic::UNIT)
        }
        // `replace` and `take` need the cell unborrowed, as Rust's do.
        PreludeOp::CellReplace => {
            if inner.held().0 {
                return panic("already borrowed: BorrowMutError");
            }
            Ok(inner.set(args[1].take()))
        }
        PreludeOp::CellClone => {
            if inner.held().1 {
                return panic("already mutably borrowed: BorrowError");
            }
            Ok(made(inner.value(), inner.plain))
        }
        _ => Err(invariant("not a `RefCell` operation")),
    }
}

/// `cell.update(place, rhs, apply)`: the place's value replaced by
/// `apply(value, rhs)`. A borrow guard's place does it inside one call of
/// the guard's method, so `*state.write() += 1` calls `write` once, as rustc
/// does. A cell's borrow reads and stores its cell.
pub(super) fn update(context: Option<&NativeCallContext<'_>>, args: &mut FnCallArgs) -> RawrResult {
    let context = context.ok_or_else(|| invariant("a place is updated outside a call"))?;
    let apply = args[2]
        .take()
        .try_cast::<crate::FnPtr>()
        .ok_or_else(|| invariant("a place's update is no function"))?;
    let mut rhs = Some(args[1].take());
    let mut call = |value: Dynamic| {
        let rhs = rhs.take().unwrap_or(Dynamic::UNIT);
        apply.call_raw(context, None, [value, rhs])
    };
    #[cfg(feature = "rust-import")]
    {
        let place = args[0]
            .read_lock::<crate::island::place::Place>()
            .map(|place| place.clone());
        if let Some(place) = place {
            return place.update(&mut call).map(|_| Dynamic::UNIT);
        }
    }
    let inner = cell(args[0]).ok_or_else(|| invariant("a `RefCell` is not one at runtime"))?;
    let value = call(inner.value())?;
    let _ = inner.set(value);
    Ok(Dynamic::UNIT)
}

impl Parser<'_> {
    /// Which cell the path `path` names in a body, through the scope
    /// (`std_scoped`): std's `RefCell`, `Cell` or `Mutex`.
    pub(super) fn cell_named(&self, path: &str) -> Option<CellKind> {
        let qualified = self.std_scoped(path)?;
        if crate::resolve::std_cell(&qualified) {
            Some(CellKind::RefCell)
        } else if crate::resolve::std_thread_type(&qualified) == Some("Mutex") {
            Some(CellKind::Mutex)
        } else {
            crate::resolve::std_plain_cell(&qualified).then_some(CellKind::Cell)
        }
    }

    /// How many tokens after `name` spell the path to `RefCell` or `Cell`
    /// before its `::new` or `::default` (`RefCell`, `cell::RefCell` or
    /// `std::cell::RefCell`), and which cell it is.
    pub(super) fn cell_path(&mut self, name: &str) -> Option<(usize, CellKind)> {
        if self.bindings.contains_key(name) {
            return None;
        }
        let names = self.lookahead_path(name);
        let (count, kind) = (1..=names.len()).find_map(|count| {
            self.cell_named(&names[..count].join("::"))
                .map(|kind| (count, kind))
        })?;
        matches!(
            names.get(count).map(String::as_str),
            Some("new" | "default")
        )
        .then_some(((count - 1) * 2, kind))
    }

    /// `RefCell<T>` or `Cell<T>` in a body, after the name.
    pub(super) fn parse_cell_type(&mut self, kind: CellKind) -> Result<Ty, Error> {
        self.expect(Token::LessThan, "'<' after the cell's name")?;
        let inner = self.parse_local_type()?;
        self.expect_close_angle("'>' after the cell's type argument")?;
        Ok(Ty::Cell(kind, Box::new(inner)))
    }

    /// `RefCell::new(value)` or `RefCell::default()`, and `Cell`'s, after
    /// the name.
    pub(super) fn parse_cell_constructor(
        &mut self,
        name_span: Span,
        kind: CellKind,
    ) -> Result<ParsedExpr, Error> {
        self.expect(Token::DoubleColon, "'::' after the cell's name")?;
        let (member, member_span) = self.expect_member_name()?;
        let (mut arguments, end) = self.parse_call_arguments("cell constructor arguments")?;
        let call = span(name_span.start(), end);
        match (member.as_str(), arguments.as_mut_slice()) {
            ("new", [value]) => {
                let ty = Ty::Cell(kind, Box::new(self.inference.resolve(&value.ty)));
                // A cell of a value with drop glue is refused.
                self.needs_drop(&ty, call)?;
                let source = self.prelude_op(kind.new_op(), [value.rendered_source()]);
                Ok(self.operator_expr(source, ty, call))
            }
            ("default", []) => {
                let inner = self.inference.fresh();
                let ty = Ty::Cell(kind, Box::new(inner.clone()));
                self.pending_bounds
                    .push((inner, capability::Kind::Default, member_span, None));
                let source = self.default_source(&ty, member_span)?;
                Ok(self.operator_expr(source, ty, call))
            }
            _ => Err(Error::InvalidMethodCall {
                owner: kind.name().into(),
                method: member,
                reason: format!(
                    "this `{}` constructor is not supported yet; `new` and `default` are",
                    kind.name()
                )
                .into(),
                call,
            }),
        }
    }

    /// `mutex.lock().unwrap()`, `.lock().expect(msg)` or
    /// `.lock().unwrap_or_else(f)`: the lock, held as a `RefCell`'s mutable
    /// borrow is, which no thread poisons, since a panic in rawr ends the
    /// thread it is on before the guard drops; so `f`, which takes the
    /// `PoisonError`, is never called, and `is_poisoned()` is `false`.
    /// `get_mut()` and `into_inner()`, unwrapped too, are a `RefCell`'s, and
    /// `into_inner()` kept as its `LockResult` is `Ok` of the value. A
    /// guard's `LockResult` kept as it is, and `Mutex`'s other methods, are
    /// the not-yet error (D712.1).
    pub(super) fn parse_mutex_member(
        &mut self,
        value: ParsedExpr,
        inner: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let mut ahead = self.input.clone();
        let mut next = || ahead.next().map_or(Token::EOF, |(token, _)| token);
        let unwrapped = matches!(member.as_str(), "lock" | "get_mut" | "into_inner")
            && next() == Token::Unit
            && next() == Token::Period
            && matches!(next(), Token::Identifier(name) if matches!(name.as_str(), "unwrap" | "expect" | "unwrap_or_else"))
            && matches!(next(), Token::Unit | Token::LeftParen);
        let poison = |inner: Ty| Ty::Thread(thread::Kind::PoisonError, Box::new(inner));
        match member.as_str() {
            // No lock rawr runs is poisoned.
            "is_poisoned" | "clear_poison" => {
                let (_, end) = self.parse_call_arguments("`Mutex` method arguments")?;
                let call = span(value.span.start(), end);
                let (text, ty) = if member.as_str() == "is_poisoned" {
                    ("false", Ty::Bool)
                } else {
                    ("()", Ty::Unit)
                };
                let mut source = origin::Fragment::plain("{ ");
                source.push(value.rendered_source());
                source.push_text(format!("; {text} }}"));
                let source = source.surrounded("(", ")");
                return Ok(self.operator_expr(source, ty, call));
            }
            // `LockResult<T>`: the value, taken out of the mutex.
            "into_inner" if !unwrapped => {
                let mut taken =
                    self.parse_cell_member(value, inner.clone(), member, member_span)?;
                let ok = self.prelude_op(PreludeOp::Ok, [taken.rendered_source()]);
                let ty = Ty::Result(Box::new(inner.clone()), Box::new(poison(inner)));
                taken = self.operator_expr(ok, ty, taken.span);
                return Ok(taken);
            }
            _ => {}
        }
        if !unwrapped {
            let owner = Ty::Cell(CellKind::Mutex, Box::new(inner.clone()));
            let path = std_method::inherent(&owner, &member).map_or_else(
                || {
                    Err(Error::UnknownMember {
                        owner: owner.name(&self.models),
                        member: member.clone(),
                        reference: member_span,
                    })
                },
                |found| Ok(std_method::path(&found)),
            )?;
            return Err(Error::NotYet {
                path: path.into(),
                reference: member_span,
            });
        }
        let cell_member = match member.as_str() {
            "lock" => "borrow_mut".into(),
            _ => member.clone(),
        };
        let mut locked = self.parse_cell_member(value, inner, cell_member, member_span)?;
        // A read through the lock's temporary guard (`*m.lock().unwrap()`,
        // a method's receiver, a `match` subject) holds the lock for the
        // read, so it waits for another thread's guard.
        if member.as_str() == "lock"
            && let Some(borrow) = &self.last_cell_borrow
        {
            let borrow = borrow.borrow.clone();
            locked.source = self.prelude_op(PreludeOp::CellGet, [borrow]);
        }
        self.expect(Token::Period, "'.' after the call")?;
        let (unwrap, _) = self.expect_member_name()?;
        // `unwrap_or_else(f)`: `f` takes the `PoisonError` of what the lock
        // gives, which no lock rawr runs makes, and gives that again.
        let given = self.inference.resolve(&locked.ty);
        if unwrap.as_str() == "unwrap_or_else" {
            self.closure_hints = vec![Some(Box::new([poison(given.clone())]))];
        }
        let (mut arguments, end) = self.parse_call_arguments("`unwrap` arguments")?;
        if unwrap.as_str() == "unwrap_or_else" {
            let [handler] = arguments.as_mut_slice() else {
                return Err(Error::argument_count(
                    Callee::Method,
                    crate::resolve::Qualified("Result", "unwrap_or_else").to_string(),
                    1,
                    arguments.len(),
                    span(locked.span.start(), end),
                ));
            };
            let expected = Ty::Fn {
                inputs: Box::new([poison(given.clone())]),
                output: Box::new(given),
            };
            self.coerce_expr(&expected, handler)?;
        }
        if unwrap.as_str() == "expect" {
            let [message] = arguments.as_mut_slice() else {
                return Err(Error::argument_count(
                    Callee::Method,
                    crate::resolve::Qualified("Result", "expect").to_string(),
                    1,
                    arguments.len(),
                    span(locked.span.start(), end),
                ));
            };
            self.coerce_expr(&Ty::Str, message)?;
        }
        // `let guard = m.lock().unwrap();` holds the lock for `guard`'s
        // block, as `let v = cell.borrow_mut();` does.
        locked.span = span(locked.span.start(), end);
        if member.as_str() != "into_inner"
            && let Some(borrow) = &mut self.last_cell_borrow
        {
            borrow.span = locked.span;
        }
        Ok(locked)
    }

    /// `cell.borrow()`, `borrow_mut()`, `get_mut()`, `into_inner()`,
    /// `replace(v)`, `take()` and `clone()`.
    pub(super) fn parse_cell_member(
        &mut self,
        value: ParsedExpr,
        inner: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let (mut arguments, end) =
            self.parse_std_arguments(&value.ty, &member, "`RefCell` method arguments")?;
        let call = span(value.span.start(), end);
        let cell = value.rendered_source();
        match (member.as_str(), arguments.as_mut_slice()) {
            ("borrow" | "borrow_mut" | "get_mut", []) => {
                let mutable = member.as_str() != "borrow";
                if member.as_str() != "get_mut" {
                    let guard = self.cell_guard_kind(&value.ty, mutable);
                    self.cell_guard_types.insert(call, (guard, inner.clone()));
                    self.cell_borrowed(&value, call);
                }
                let flag: origin::Fragment = if mutable { "true" } else { "false" }.into();
                let borrow = self.prelude_op(PreludeOp::CellBorrow, [cell.clone(), flag]);
                // A change borrows the cell where the place is read
                // (`PlaceStep::Cell`), so its value is read without a second
                // borrow; a shared borrow is checked where it is read.
                let source = if mutable {
                    self.prelude_op(PreludeOp::CellGet, [cell])
                } else {
                    self.prelude_op(PreludeOp::CellGet, [borrow.clone()])
                };
                let mut expression = self.operator_expr(
                    source,
                    Ty::Reference {
                        mutable,
                        target: Box::new(inner.clone()),
                    },
                    call,
                );
                // A change through a borrow in an expression: the borrow
                // made before the statement and released after it.
                if mutable {
                    let place = self.temporary("cell");
                    self.bindings.insert(
                        place.as_str().into(),
                        Binding {
                            ty: Ty::Unknown,
                            mutable: true,
                            available: true,
                            declaration: call,
                            kind: BindingKind::Local,
                        },
                    );
                    expression.lvalue = Some(Lvalue::Nested(Box::new(lvalue::Nested {
                        binding: place.as_str().into(),
                        base: borrow.clone(),
                        steps: vec![PlaceStep::Cell {
                            release: true,
                            native: false,
                        }],
                        ty: inner.clone(),
                    })));
                }
                self.last_cell_borrow = Some(CellBorrow {
                    span: call,
                    borrow,
                    mutable,
                    inner,
                    native: false,
                });
                Ok(expression)
            }
            ("into_inner", []) => {
                let source = self.prelude_op(PreludeOp::CellGet, [cell]);
                Ok(self.operator_expr(source, inner, call))
            }
            ("replace", [replacement]) => {
                self.coerce_expr(&inner, replacement)?;
                self.move_into_cell(&inner, replacement, call)?;
                let source = self.prelude_op(
                    PreludeOp::CellReplace,
                    [cell, replacement.rendered_source()],
                );
                Ok(self.operator_expr(source, inner, call))
            }
            ("take", []) => {
                if !self.type_provides(&inner, capability::Kind::Default) {
                    return Err(Error::MissingCapability {
                        owner: inner.name(&self.models),
                        capability: "Default".into(),
                        operation: member_span,
                        derive: matches!(inner, Ty::Script(..)),
                        declared: self.declared_name(&inner),
                        required_by: None,
                        formatted: None,
                        chain: crate::resolve::Chain::default(),
                    });
                }
                let default = self.default_source(&inner, member_span)?;
                let source = self.prelude_op(PreludeOp::CellReplace, [cell, default]);
                Ok(self.operator_expr(source, inner, call))
            }
            ("clone", []) => {
                let source = self.prelude_op(PreludeOp::CellClone, [cell]);
                Ok(self.operator_expr(source, Ty::Cell(CellKind::RefCell, Box::new(inner)), call))
            }
            _ => Err(self.cell_not_yet(
                Ty::Cell(CellKind::RefCell, Box::new(inner)),
                member,
                member_span,
            )),
        }
    }

    /// `value`, a cell's new value of type `inner`, moved out of its local
    /// when it has drop glue, so the local's scope does not drop it too.
    fn move_into_cell(
        &mut self,
        inner: &Ty,
        value: &mut ParsedExpr,
        call: Span,
    ) -> Result<(), Error> {
        if self.needs_drop(inner, call)? {
            self.move_local(value)?;
        }
        Ok(())
    }

    /// Which of std's guards a borrow of the cell of type `cell` gives,
    /// mutable when `mutable`: `Ref`, `RefMut` or `MutexGuard`.
    fn cell_guard_kind(&self, cell: &Ty, mutable: bool) -> &'static str {
        let mut cell = self.inference.resolve(cell);
        // Through the references and pointers its method autoderefs.
        while let Ty::Reference { target, .. } | Ty::Counted(_, target) | Ty::Boxed(target) = cell {
            cell = self.inference.resolve(&target);
        }
        match cell {
            Ty::Cell(CellKind::Mutex, _) => "MutexGuard",
            _ if mutable => "RefMut",
            _ => "Ref",
        }
    }

    /// The type of the guard of the borrow spanning `call`, as rustc
    /// writes it once the body is checked: `Ref<'_, i32>`.
    pub(super) fn cell_guard_type(&self, call: Span) -> Option<ImmutableString> {
        let (guard, inner) = self.cell_guard_types.get(&call)?;
        Some(format!("{guard}<'_, {}>", self.settled_name(inner)).into())
    }

    /// The error of a method `cell` doesn't run: the not-yet error of one
    /// std declares (D712.1), as `RefCell::replace_with`, else rustc's
    /// unknown member.
    fn cell_not_yet(&self, cell: Ty, member: ImmutableString, member_span: Span) -> Error {
        match std_method::inherent(&cell, &member) {
            Some(found) => Error::NotYet {
                path: std_method::path(&found).into(),
                reference: member_span,
            },
            None => Error::UnknownMember {
                owner: cell.name(&self.models),
                member,
                reference: member_span,
            },
        }
    }

    /// Refuses `clone()` of a value of `ty` that holds a cell of its own:
    /// Rawr's copy would share the cell, where Rust's clone makes a new
    /// one. A cell's own `clone()` makes one.
    pub(super) fn refuse_cell_clone(&self, ty: &Ty, at: Span) -> Result<(), Error> {
        let ty = match self.inference.resolve(ty) {
            Ty::Reference { target, .. } => *target,
            ty => ty,
        };
        if self.models.holds_cell(&ty, &mut Vec::new()) {
            return Err(Error::UnsupportedNominalSyntax {
                construct: crate::resolve::Unsupported::said(format!(
                    "cloning a `{}`, which holds a `Cell` or `RefCell`, is not supported yet",
                    ty.name(&self.models)
                )),
                source: at,
            });
        }
        Ok(())
    }

    /// `cell.get()`, `set(v)`, `replace(v)`, `take()`, `swap(&other)`,
    /// `into_inner()` and `clone()` of a `Cell`, whose value is copied in
    /// and out and never borrowed.
    pub(super) fn parse_plain_cell_member(
        &mut self,
        value: ParsedExpr,
        inner: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let (mut arguments, end) =
            self.parse_std_arguments(&value.ty, &member, "`Cell` method arguments")?;
        let call = span(value.span.start(), end);
        let cell = value.rendered_source();
        let needs = |this: &Self, capability: capability::Kind, name: &str| {
            if this.type_provides(&inner, capability) {
                Ok(())
            } else {
                Err(Error::MissingCapability {
                    owner: inner.name(&this.models),
                    capability: name.into(),
                    operation: member_span,
                    derive: matches!(inner, Ty::Script(..)),
                    declared: self.declared_name(&inner),
                    required_by: None,
                    formatted: None,
                    chain: crate::resolve::Chain::default(),
                })
            }
        };
        match (member.as_str(), arguments.as_mut_slice()) {
            ("get", []) => {
                needs(self, capability::Kind::Copy, "Copy")?;
                let source = self.prelude_op(PreludeOp::CellGet, [cell]);
                Ok(self.operator_expr(source, inner, call))
            }
            ("into_inner", []) => {
                let source = self.prelude_op(PreludeOp::CellGet, [cell]);
                Ok(self.operator_expr(source, inner, call))
            }
            // The value `set` replaces drops, as std's does.
            ("set", [replacement]) => {
                self.coerce_expr(&inner, replacement)?;
                if !self.needs_drop(&inner, call)? {
                    let source =
                        self.prelude_op(PreludeOp::CellSet, [cell, replacement.rendered_source()]);
                    return Ok(self.operator_expr(source, Ty::Unit, call));
                }
                self.move_local(replacement)?;
                let replaced = self.temporary("replaced");
                let replace = self.prelude_op(
                    PreludeOp::CellReplace,
                    [cell, replacement.rendered_source()],
                );
                let mut source = origin::Fragment::plain(format!("{{ let {replaced} = "));
                source.push(replace);
                source.push_text(format!(
                    "; {} }}",
                    drops::glue_call(&replaced, &self.drop_shape(&inner))
                ));
                Ok(self.operator_expr(source, Ty::Unit, call))
            }
            ("replace", [replacement]) => {
                self.coerce_expr(&inner, replacement)?;
                self.move_into_cell(&inner, replacement, call)?;
                let source = self.prelude_op(
                    PreludeOp::CellReplace,
                    [cell, replacement.rendered_source()],
                );
                Ok(self.operator_expr(source, inner, call))
            }
            ("take", []) => {
                needs(self, capability::Kind::Default, "Default")?;
                let default = self.default_source(&inner, member_span)?;
                let source = self.prelude_op(PreludeOp::CellReplace, [cell, default]);
                Ok(self.operator_expr(source, inner, call))
            }
            // `a.swap(&b)`: each takes the other's value.
            ("swap", [other]) => {
                let expected = Ty::Reference {
                    mutable: false,
                    target: Box::new(Ty::Cell(CellKind::Cell, Box::new(inner.clone()))),
                };
                self.require_type(&expected, &other.ty, other.span)?;
                let theirs = self.prelude_op(PreludeOp::CellGet, [other.rendered_source()]);
                let ours = self.prelude_op(PreludeOp::CellReplace, [cell, theirs]);
                let source = self.prelude_op(PreludeOp::CellSet, [other.rendered_source(), ours]);
                Ok(self.operator_expr(source, Ty::Unit, call))
            }
            ("clone", []) => {
                needs(self, capability::Kind::Copy, "Copy")?;
                let source = self.prelude_op(PreludeOp::CellClone, [cell]);
                Ok(self.operator_expr(source, Ty::Cell(CellKind::Cell, Box::new(inner)), call))
            }
            // `c.update(f)`, std's `let old = self.get(); self.set(f(old))`.
            ("update", [function]) => {
                needs(self, capability::Kind::Copy, "Copy")?;
                let held = self.temporary("cell");
                let old = self.prelude_op(PreludeOp::CellGet, [held.as_str().into()]);
                let new =
                    self.callable_call(function, std::slice::from_ref(&inner), &inner, vec![old])?;
                let set = self.prelude_op(PreludeOp::CellSet, [held.as_str().into(), new]);
                let mut source = origin::Fragment::plain(format!("{{ let {held} = "));
                source.push(cell);
                source.push_text("; ");
                source.push(set);
                source.push_text(" }");
                Ok(self.operator_expr(source, Ty::Unit, call))
            }
            _ => Err(self.cell_not_yet(
                Ty::Cell(CellKind::Cell, Box::new(inner)),
                member,
                member_span,
            )),
        }
    }

    /// `let v = cell.borrow_mut();`: the borrow kept in a hidden local for
    /// `v`'s block, and `v` the borrowed value, read and stored through it.
    pub(super) fn bind_cell_borrow(
        &mut self,
        name: &ImmutableString,
        name_span: Span,
        mutable: bool,
        borrow: CellBorrow,
    ) -> origin::Fragment {
        let guard = self.temporary("borrow");
        self.cell_guards.insert(
            name.clone(),
            (
                name_span,
                guard.clone(),
                borrow.mutable,
                borrow.inner.clone(),
                borrow.native,
            ),
        );
        self.bindings.insert(
            name.clone(),
            Binding {
                ty: Ty::Reference {
                    mutable: borrow.mutable,
                    target: Box::new(borrow.inner),
                },
                mutable,
                available: true,
                declaration: name_span,
                kind: BindingKind::Local,
            },
        );
        let mut rendered = origin::Fragment::plain(format!("let {guard} = "));
        rendered.push(borrow.borrow);
        rendered.push_text(";");
        rendered
    }

    /// The locals among `declared` bound to a cell's borrow, by
    /// declaration: each drops its guard, a `Ref` or a `RefMut` whose `Drop`
    /// uses the borrow, where it ends.
    pub(super) fn cell_guard_drops(&self, declared: &[Span]) -> Vec<Span> {
        // An imported method's borrow guard is no `Ref`: a crate's `&mut T`
        // output, as `get_mut(&mut self) -> &mut Pixel` gives, has no drop,
        // and its borrow ends where the local is last used.
        self.cell_guards
            .values()
            .filter(|(.., native)| !native)
            .map(|(declaration, ..)| *declaration)
            .chain(self.assigned_guards.iter().copied())
            .filter(|declaration| declared.contains(declaration))
            .collect()
    }

    /// The local bound to a borrow that `drop(..)`'s arguments name alone,
    /// before they are parsed: `drop(guard)`.
    pub(super) fn dropped_cell_guard(&self) -> Option<ImmutableString> {
        let mut ahead = self.input.clone();
        let mut next = || ahead.next().map_or(Token::EOF, |(token, _)| token);
        let (Token::LeftParen, Token::Identifier(name), Token::RightParen) =
            (next(), next(), next())
        else {
            return None;
        };
        let name: ImmutableString = name.as_str().into();
        let declaration = self.bindings.get(name.as_str())?.declaration;
        self.cell_guards
            .get(&name)
            .is_some_and(|(guard_declaration, ..)| *guard_declaration == declaration)
            .then_some(name)
    }

    /// `drop(guard)` of the local `name` bound to a borrow, its argument
    /// parsed at `at`: the borrow's guard is taken out of its hidden local
    /// and released, and `name` is moved. The release ends the borrow
    /// though a place's step still holds a copy of the guard to its block's
    /// end. `None` when a closure or async body captures `name`, whose guard
    /// is the enclosing body's.
    pub(super) fn drop_cell_guard(
        &mut self,
        name: &ImmutableString,
        at: Span,
    ) -> Option<origin::Fragment> {
        let declaration = self.bindings.get(name.as_str())?.declaration;
        if self.captured_here(name, declaration) {
            return None;
        }
        let (_, guard, ..) = self.cell_guards.get(name)?;
        let taken = origin::Fragment::call(
            crate::engine::KEYWORD_MOVE,
            [origin::Fragment::plain(guard.as_str())],
        );
        self.bindings.get_mut(name.as_str())?.available = false;
        self.moved_at.insert(declaration, at);
        self.flow().moved(at.start());
        Some(self.prelude_op(PreludeOp::CellRelease, [taken]))
    }

    /// A use of a local bound to a borrow: the cell's value, a place a
    /// change stores back into the cell. `None` once `drop(..)` moved the
    /// local, whose use is then rustc's E0382.
    pub(super) fn cell_guard_use(
        &mut self,
        name: &ImmutableString,
        at: Span,
    ) -> Option<ParsedExpr> {
        let binding = self.bindings.get(name.as_str())?;
        if !binding.available {
            return None;
        }
        let declaration = binding.declaration;
        let (_, guard, mutable, inner, native) = self
            .cell_guards
            .get(name)
            .filter(|(guard_declaration, ..)| *guard_declaration == declaration)?
            .clone();
        let source = self.prelude_op(PreludeOp::CellGet, [guard.as_str().into()]);
        let mut value = self.operator_expr(
            source,
            Ty::Reference {
                mutable,
                target: Box::new(inner.clone()),
            },
            at,
        );
        if mutable {
            value.lvalue = Some(Lvalue::Nested(Box::new(lvalue::Nested {
                binding: name.clone(),
                base: origin::Fragment::plain(guard),
                steps: vec![PlaceStep::Cell {
                    release: false,
                    native,
                }],
                ty: inner,
            })));
        }
        Some(value)
    }

    /// One cell step of a nested place: the statements reading the
    /// borrowed value into `local` (when `reads`) and storing it back.
    pub(super) fn cell_step(
        &mut self,
        place: &origin::Fragment,
        release: bool,
        reads: bool,
    ) -> (origin::Fragment, origin::Fragment, String) {
        let guard = self.temporary("guard");
        let local = self.temporary("cellvalue");
        let set = self.push_op(Op::Prelude(PreludeOp::CellSet));
        let mut read = origin::Fragment::plain(format!("let {guard} = "));
        read.push(place.clone());
        if reads {
            let get = self.push_op(Op::Prelude(PreludeOp::CellGet));
            read.push_text(format!("; let {local} = {get}({guard}); "));
        } else {
            // The statement overwrites the value, so it isn't read.
            read.push_text(format!("; let {local} = (); "));
        }
        let mut store = origin::Fragment::plain(format!("{set}({guard}, {local}); "));
        if release {
            let release = self.push_op(Op::Prelude(PreludeOp::CellRelease));
            store.push_text(format!("{release}({guard}); "));
        }
        (read, store, local)
    }

    /// One borrow guard step of a nested place that `op=` changes: the
    /// statement's opening, which hands the guard's place, the evaluated
    /// right operand `rhs` and the change to `cell.update`, and its close.
    /// The change runs inside one call of the guard's method, on `local`,
    /// with `rhs` its parameter, so it captures nothing of its own.
    pub(super) fn cell_update_step(
        &mut self,
        place: &origin::Fragment,
        rhs: &str,
    ) -> (origin::Fragment, origin::Fragment, String) {
        let local = self.temporary("cellvalue");
        let update = self.push_op(Op::Prelude(PreludeOp::CellUpdate));
        let mut read = origin::Fragment::plain(format!("{update}("));
        read.push(place.clone());
        read.push_text(format!(", {rhs}, |{local}, {rhs}| {{ "));
        let store = origin::Fragment::plain(format!("{local} }}); "));
        (read, store, local)
    }
}

/// The borrow an expression just made, which a `let` may keep.
#[derive(Clone)]
pub(super) struct CellBorrow {
    pub(super) span: Span,
    pub(super) borrow: origin::Fragment,
    pub(super) mutable: bool,
    pub(super) inner: Ty,
    /// An imported method's borrow guard, not a `RefCell`'s.
    pub(super) native: bool,
}

/// A `RefCell` of `value` (`resolve::cell_new`).
pub(crate) fn cell_new(value: Dynamic) -> Dynamic {
    new(value)
}

/// Whether the `RefCell` `value` is borrowed (`resolve::cell_held`).
pub(crate) fn cell_held(value: &Dynamic) -> Option<bool> {
    held(value)
}

/// A mutable borrow of the `RefCell` `value` when nothing borrows it
/// (`resolve::cell_lock`).
pub(crate) fn cell_lock(value: &Dynamic) -> Option<Dynamic> {
    try_borrow_mut(value)
}

/// Whether `value` is a `RefCell` at runtime.
pub(crate) fn is_cell(value: &Dynamic) -> bool {
    value.is::<Cell>()
}

/// The value an owned cell holds, moved out where it crosses into native
/// code as std's cell (D1139.1). Valid Rust leaves no alias of a cell it
/// moves, so the value is the cell's whole state. `None` when `value` is
/// no cell, or a cell of another kind than `plain` and `mutex` name.
fn moved(value: Dynamic, plain: bool, mutex: bool) -> Option<Dynamic> {
    let cell = value.try_cast::<Cell>()?;
    (cell.0.plain == plain && cell.0.lockers.is_some() == mutex).then(|| cell.0.value())
}

impl<T> crate::crossing::StdOf<T> for std::cell::Cell<T> {
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>> {
        Some(inner(moved(value, true, false)?).map(Self::new))
    }

    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E> {
        Ok(made(inner(self.into_inner())?, true))
    }
}

impl<T> crate::crossing::StdOf<T> for std::cell::RefCell<T> {
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>> {
        Some(inner(moved(value, false, false)?).map(Self::new))
    }

    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E> {
        Ok(made(inner(self.into_inner())?, false))
    }
}

impl<T> crate::crossing::StdOf<T> for std::sync::Mutex<T> {
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>> {
        Some(inner(moved(value, false, true)?).map(Self::new))
    }

    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E> {
        let value = self
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(mutex(inner(value)?))
    }
}

#[cfg(test)]
mod tests {
    use super::{made, moved, mutex};
    use crate::crossing::StdOf;
    use crate::Dynamic;

    /// An owned cell crosses into native code as std's own cell of its
    /// value, and comes back as rawr's of the same kind (D1139.1). A cell
    /// of another kind is none of std's.
    #[test]
    fn an_owned_cell_moves_into_and_out_of_stds_cell_of_its_kind() {
        let int = |value: Dynamic| value.as_int().map_err(drop);
        let cell =
            <std::cell::Cell<i64> as StdOf<i64>>::take(made(Dynamic::from(3_i64), true), int)
                .expect("a `Cell` is std's `Cell`")
                .expect("its value is an integer");
        assert_eq!(cell.get(), 3);
        let back = cell
            .give(|value| Ok::<_, ()>(Dynamic::from(value + 1)))
            .unwrap();
        assert_eq!(
            moved(back, true, false).and_then(|v| v.as_int().ok()),
            Some(4)
        );

        let refcell =
            <std::cell::RefCell<i64> as StdOf<i64>>::take(made(Dynamic::from(5_i64), false), int)
                .expect("a `RefCell` is std's `RefCell`")
                .unwrap();
        assert_eq!(*refcell.borrow(), 5);
        let back = refcell
            .give(|value| Ok::<_, ()>(Dynamic::from(value)))
            .unwrap();
        assert_eq!(
            moved(back, false, false).and_then(|v| v.as_int().ok()),
            Some(5)
        );

        let locked = <std::sync::Mutex<i64> as StdOf<i64>>::take(mutex(Dynamic::from(7_i64)), int)
            .expect("a `Mutex` is std's `Mutex`")
            .unwrap();
        assert_eq!(*locked.lock().unwrap(), 7);
        let back = locked
            .give(|value| Ok::<_, ()>(Dynamic::from(value)))
            .unwrap();
        assert_eq!(
            moved(back, false, true).and_then(|v| v.as_int().ok()),
            Some(7)
        );

        assert!(
            <std::cell::Cell<i64> as StdOf<i64>>::take(made(Dynamic::from(1_i64), false), int)
                .is_none()
        );
        assert!(<std::sync::Mutex<i64> as StdOf<i64>>::take(Dynamic::from(1_i64), int).is_none());
    }
}
