//! The record of the floor's exported statics and the reads of a bound
//! one. The reads also run under Miri, in both aliasing models:
//!
//! ```text
//! cargo +nightly miri test -p rawr-runtime --features rust-import --lib place::exported
//! MIRIFLAGS=-Zmiri-tree-borrows cargo +nightly miri test -p rawr-runtime --features rust-import --lib place::exported
//! ```

use std::path::Path;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Exported, Exports, Found, Refused, Site, Unbound, ANCHOR, ANCHOR_PATH};

/// A counter compiled code counts with, as a crate's body static is.
static NEXT: AtomicU64 = AtomicU64::new(1);

const NEXT_SYMBOL: &str = "_RNvNvMCs1_6eventsNtB2_6Number4next4NEXT";
const ANCHOR_SYMBOL: &str = "_RNvNtNtCs2_12rawr_runtime5place8exported6ANCHOR";

fn record(lines: &[String]) -> String {
    let mut text = String::from("rawr.statics/v1\tfloor-a\n");
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

fn static_line(symbol: &str, kind: &str, site: &str, name: &str, path: &str) -> String {
    format!(
        "static\t{symbol}\t{kind}\t0\t0\t0\t8\t8\t{}\t{site}\t{name}\tnext\t{path}",
        std::any::type_name::<AtomicU64>()
    )
}

fn exports() -> Exports {
    Exports::parse(
        &record(&[
            static_line(
                NEXT_SYMBOL,
                "data",
                "/crate/src/numbered.rs\t20\t16",
                "NEXT",
                "events::numbered::Number::next::NEXT",
            ),
            format!(
                "static\t{ANCHOR_SYMBOL}\tdata\t0\t1\t1\t1\t1\tu8\t-\t0\t0\tANCHOR\t-\t__{ANCHOR_PATH}"
            ),
            "function\t_RNvCs1_6events4next\tevents::next".to_owned(),
        ]),
        "floor-a",
    )
    .unwrap()
}

/// A lookup that finds the anchor and `NEXT` where this process holds them.
fn found(symbol: &str) -> Option<NonNull<u8>> {
    match symbol {
        ANCHOR_SYMBOL => Some(NonNull::from(&ANCHOR)),
        NEXT_SYMBOL => Some(NonNull::from(&NEXT).cast()),
        _ => None,
    }
}

/// A static is found by where its name is written, and only by its name
/// there.
#[test]
fn a_static_is_found_by_its_site_and_name() {
    let exports = exports();
    let site = Site::new(Path::new("/crate/src/numbered.rs"), 20, 16);
    let Found::One(found) = exports.at(&site, "NEXT") else {
        panic!("one static is written at its own site");
    };
    assert_eq!(found.symbol(), NEXT_SYMBOL);
    assert!(found.binds() && !found.deeply_immutable());
    assert_eq!(exports.at(&site, "OTHER"), Found::None);
    let elsewhere = Site::new(Path::new("/crate/src/numbered.rs"), 21, 16);
    assert_eq!(exports.at(&elsewhere, "NEXT"), Found::None);
}

/// A piece's body, whose lines are not its file's, finds its static by
/// its file, its function, its name and its column.
#[test]
fn a_piece_s_static_is_found_by_its_function_and_column() {
    let exports = exports();
    let file = Path::new("/crate/src/numbered.rs");
    let Found::One(found) = exports.within(file, "next", (None, 16), "NEXT") else {
        panic!("one static of `next` is written at column 16");
    };
    assert_eq!(found.symbol(), NEXT_SYMBOL);
    assert_eq!(
        exports.within(file, "other", (None, 16), "NEXT"),
        Found::None
    );
    assert_eq!(exports.within(file, "next", (None, 9), "NEXT"), Found::None);
    assert_eq!(
        exports.within(file, "next", (Some(21), 16), "NEXT"),
        Found::None
    );
    assert!(matches!(
        exports.within(file, "next", (Some(20), 16), "NEXT"),
        Found::One(_)
    ));
    let relative = Path::new("src/numbered.rs");
    assert!(matches!(
        exports.within(relative, "next", (None, 16), "NEXT"),
        Found::One(_)
    ));
}

/// Two statics recorded at one site, as a macro's two expansions there
/// would be, are told apart by nothing, so neither is found.
#[test]
fn two_statics_at_one_site_are_ambiguous() {
    let site = "/crate/src/lib.rs\t3\t5";
    let exports = Exports::parse(
        &record(&[
            static_line("_RA", "data", site, "ID", "a::ID"),
            static_line("_RB", "data", site, "ID", "b::ID"),
        ]),
        "floor-a",
    )
    .unwrap();
    let site = Site::new(Path::new("/crate/src/lib.rs"), 3, 5);
    assert_eq!(exports.at(&site, "ID"), Found::Ambiguous);
}

/// A record of another floor's build, or one not as the driver writes it,
/// is refused whole.
#[test]
fn another_floors_record_or_a_malformed_one_is_refused() {
    let text = record(&[]);
    assert!(matches!(
        Exports::parse(&text, "floor-b"),
        Err(Refused::Digest { .. })
    ));
    let text = record(&["static\t_RA\theap".to_owned()]);
    assert!(matches!(
        Exports::parse(&text, "floor-a"),
        Err(Refused::Malformed(2))
    ));
    let text = record(&[static_line("_RA", "heap", "-\t0\t0", "A", "a::A")]);
    assert!(matches!(
        Exports::parse(&text, "floor-a"),
        Err(Refused::Malformed(2))
    ));
}

/// A thread-local's record never binds: only a plain static of data does.
#[test]
fn a_thread_local_never_binds() {
    let exports = Exports::parse(
        &record(&[static_line("_RT", "tls", "/f.rs\t1\t1", "T", "a::T")]),
        "floor-a",
    )
    .unwrap();
    let Found::One(found) = exports.at(&Site::new(Path::new("/f.rs"), 1, 1), "T") else {
        panic!("the thread-local is recorded at its site");
    };
    assert!(!found.binds());
}

/// Bound, a static is read where native code holds it: a count through the
/// binding is the count compiled code sees, and only its own type reads it.
#[test]
fn a_bound_static_is_the_one_compiled_code_counts_with() {
    let mut exports = exports();
    // SAFETY: `found` gives where this process holds each symbol's static.
    unsafe { exports.bind(NonNull::from(&ANCHOR), found) }.unwrap();
    let bound = exports.bound.get(NEXT_SYMBOL).unwrap();
    let next: &'static AtomicU64 = bound.get().unwrap();
    assert!(std::ptr::eq(next, &NEXT));
    let before = NEXT.load(Ordering::SeqCst);
    next.fetch_add(1, Ordering::SeqCst);
    assert_eq!(NEXT.load(Ordering::SeqCst), before + 1);
    assert!(bound.get::<u64>().is_none(), "another type of its size");
    assert!(bound.get::<u32>().is_none(), "another size");
}

/// A floor whose anchor `dlsym` finds elsewhere than `&ANCHOR` binds
/// nothing (D1198.4).
#[test]
fn a_floor_whose_anchor_is_elsewhere_binds_nothing() {
    static ELSEWHERE: u8 = 0;
    let mut exports = exports();
    // SAFETY: the lookup gives each symbol's static's address, the
    // anchor's a static of the anchor's type.
    let bound = unsafe {
        exports.bind(NonNull::from(&ANCHOR), |symbol| {
            if symbol == ANCHOR_SYMBOL {
                Some(NonNull::from(&ELSEWHERE))
            } else {
                found(symbol)
            }
        })
    };
    assert_eq!(bound, Err(Unbound::RouteOff));
    assert!(exports.bound.is_empty());
}

/// An `Exported` reads its static only as a type of the recorded name,
/// size and alignment.
#[test]
fn an_exported_static_is_read_only_as_its_recorded_type() {
    // SAFETY: `NEXT` is a static of the recorded type, for the program's
    // life.
    let exported = unsafe {
        Exported::new(
            NonNull::from(&NEXT).cast(),
            8,
            8,
            std::any::type_name::<AtomicU64>(),
        )
    };
    assert!(exported
        .get::<AtomicU64>()
        .is_some_and(|next| std::ptr::eq(next, &NEXT)));
    assert!(exported.get::<std::sync::atomic::AtomicI64>().is_none());
}
