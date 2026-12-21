use std::cell::Cell;
use std::sync::{Arc, Mutex};

use super::{Owned, Writes};
use crate::scope::{self, Accessor, Error, Fixed, Lent, Nonce};
use crate::{Dynamic, RawrResult, RawrResultOf};

thread_local! {
    static DROPS: Cell<usize> = const { Cell::new(0) };
}

/// A native value that counts its drops.
#[derive(Debug)]
struct Counted(i64);

impl Drop for Counted {
    fn drop(&mut self) {
        DROPS.set(DROPS.get() + 1);
    }
}

/// What a script value holds of a `Counted`: the value itself, once.
#[derive(Clone)]
struct Handle(Arc<Mutex<Option<Counted>>>);

struct CountedOwned;

impl Owned for CountedOwned {
    type Value = Counted;
    type Proof = ();

    fn take(value: Dynamic) -> RawrResultOf<(Counted, ())> {
        let handle = value.try_cast_result::<Handle>().expect("a handle");
        Ok((handle.0.lock().unwrap().take().expect("moved once"), ()))
    }

    fn give(value: Counted, (): ()) -> RawrResult {
        Ok(handle(value))
    }
}

static WRITES: Writes = Writes::of::<CountedOwned>();

type Mutable = fn(u64, &mut dyn FnMut(&mut Counted)) -> Result<(), u8>;
type Shared = fn(u64, &mut dyn FnMut(&Counted)) -> Result<(), u8>;
static MUTABLE: Mutable = |nonce, visit| {
    scope::with::<Fixed<Counted>, _>(scope::nonce(nonce), |value| visit(value)).map_err(Error::code)
};
static SHARED: Shared = |nonce, visit| {
    scope::with_ref::<Fixed<Counted>, _>(scope::nonce(nonce), |value| visit(value))
        .map_err(Error::code)
};

fn handle(value: Counted) -> Dynamic {
    Dynamic::from(Handle(Arc::new(Mutex::new(Some(value)))))
}

fn taken(value: Dynamic) -> Counted {
    CountedOwned::take(value).expect("a counted value").0
}

fn mutable(nonce: Nonce) -> Lent {
    let writer: Accessor = &MUTABLE;
    Lent::new(nonce, "Counted", Some(writer), Some(&SHARED)).with_writes(&WRITES)
}

fn read(lent: &Lent) -> i64 {
    let access = lent.accessor::<Shared>(false).unwrap();
    let mut value = 0;
    access(lent.nonce().bits(), &mut |counted| value = counted.0).unwrap();
    value
}

fn drops() -> usize {
    DROPS.get()
}

#[test]
fn a_store_through_a_loan_reaches_the_owner_and_drops_the_old_value_once() {
    let mut owner = Counted(1);
    let before = drops();
    scope::lend::<Fixed<Counted>, _>(&mut owner, |nonce| {
        let loan = mutable(nonce);
        loan.store(handle(Counted(2))).unwrap();
        assert_eq!(drops() - before, 1);
        assert_eq!(read(&loan), 2);
        // The loan's own value, stored back, changes and drops nothing.
        loan.store(Dynamic::from(loan)).unwrap();
        assert_eq!(drops() - before, 1);
    });
    assert_eq!(owner.0, 2);
    drop(owner);
    assert_eq!(drops() - before, 2);
}

#[test]
fn a_replace_through_a_loan_gives_the_old_value_undropped() {
    let mut owner = Counted(1);
    let before = drops();
    let old = scope::lend::<Fixed<Counted>, _>(&mut owner, |nonce| {
        let loan = mutable(nonce);
        let old = loan.replace(handle(Counted(2))).unwrap();
        assert_eq!(read(&loan), 2);
        old
    });
    assert_eq!((owner.0, drops() - before), (2, 0));
    assert_eq!(taken(old).0, 1);
    assert_eq!(drops() - before, 1);
}

#[test]
fn two_loans_swap_where_they_are() {
    let (mut one, mut two) = (Counted(1), Counted(2));
    let before = drops();
    scope::lend::<Fixed<Counted>, _>(&mut one, |first| {
        scope::lend::<Fixed<Counted>, _>(&mut two, |second| {
            let (first, second) = (mutable(first), mutable(second));
            first.swap(&second).unwrap();
            assert_eq!((read(&first), read(&second)), (2, 1));
        });
    });
    assert_eq!((one.0, two.0, drops() - before), (2, 1, 0));
}

/// rustc rejects `swap(a, a)` (E0499), and the claims refuse it.
#[test]
fn two_loans_of_one_place_do_not_swap() {
    let mut owner = Counted(1);
    scope::lend::<Fixed<Counted>, _>(&mut owner, |nonce| {
        let error = mutable(nonce).swap(&mutable(nonce)).unwrap_err();
        assert!(error.to_string().contains("E0499"), "{error}");
        assert_eq!(read(&mutable(nonce)), 1);
    });
}

#[test]
fn a_shared_loan_refuses_every_write() {
    let owner = Counted(1);
    scope::lend_ref::<Fixed<Counted>, _>(&owner, |nonce| {
        let loan = Lent::new(nonce, "Counted", None, Some(&SHARED)).with_writes(&WRITES);
        for error in [
            loan.store(handle(Counted(2))).unwrap_err(),
            loan.replace(handle(Counted(2))).unwrap_err(),
            loan.swap(&loan).unwrap_err(),
        ] {
            assert!(error.to_string().contains("E0596"), "{error}");
        }
    });
    assert_eq!(owner.0, 1);
}

#[test]
fn a_loan_with_no_writes_names_its_type() {
    let mut owner = Counted(1);
    scope::lend::<Fixed<Counted>, _>(&mut owner, |nonce| {
        let loan = Lent::new(nonce, "Counted", Some(&MUTABLE), Some(&SHARED));
        let error = loan.store(handle(Counted(2))).unwrap_err().to_string();
        assert!(error.contains("`Counted`"), "{error}");
    });
    assert_eq!(owner.0, 1);
}

#[test]
fn a_panic_after_a_store_keeps_what_was_stored() {
    let mut owner = Counted(1);
    let before = drops();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scope::lend::<Fixed<Counted>, _>(&mut owner, |nonce| {
            mutable(nonce).store(handle(Counted(2))).unwrap();
            panic!("the callee");
        });
    }));
    assert!(run.is_err());
    assert_eq!((owner.0, drops() - before), (2, 1));
}

/// An old value that panics as it drops leaves the new one in place.
#[test]
fn a_panic_in_the_old_values_drop_keeps_the_new_value() {
    struct Bomb(bool);
    impl Drop for Bomb {
        fn drop(&mut self) {
            assert!(!self.0, "armed");
        }
    }
    struct BombOwned;
    impl Owned for BombOwned {
        type Value = Bomb;
        type Proof = ();
        fn take(_: Dynamic) -> RawrResultOf<(Bomb, ())> {
            Ok((Bomb(false), ()))
        }
        fn give(_: Bomb, (): ()) -> RawrResult {
            Ok(Dynamic::UNIT)
        }
    }
    static BOMB: Writes = Writes::of::<BombOwned>();
    let mut owner = Bomb(true);
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scope::lend::<Fixed<Bomb>, _>(&mut owner, |nonce| {
            let loan = Lent::new(nonce, "Bomb", Some(&MUTABLE), None).with_writes(&BOMB);
            loan.store(Dynamic::UNIT)
        })
    }));
    assert!(run.is_err());
    assert!(!owner.0);
}
