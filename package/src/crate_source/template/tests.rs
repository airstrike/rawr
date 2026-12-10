//! A test's hold on the templates cells (D1188.1): the home it keeps
//! them in, whether background fills run, and an audit that sets each
//! appended function's facts beside what the parser's erased read finds.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;

thread_local! {
    static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static AUDIT: RefCell<Option<Audit>> = const { RefCell::new(None) };
    static DECIDED: Cell<usize> = const { Cell::new(0) };
}

/// What an audited compile found of each appended function, by its key:
/// the facts' read, and the parser's.
#[derive(Debug, Default)]
pub(crate) struct Audit {
    pub(crate) derived: BTreeMap<String, Option<rawr_lower::Erased>>,
    pub(crate) parsed: BTreeMap<String, bool>,
}

/// The home this thread's test keeps cells in, when it set one.
pub(crate) fn home() -> Option<PathBuf> {
    HOME.with(|home| home.borrow().clone())
}

/// Keeps this thread's cells in `home` from now on.
pub(crate) fn keep_in(home: PathBuf) {
    HOME.with(|kept| *kept.borrow_mut() = Some(home));
}

/// Whether a background fill runs: never in a test, whose cells fill only
/// where it asks.
pub(crate) fn background() -> bool {
    false
}

/// Whether this thread audits: its compiles' facts decide nothing.
pub(crate) fn audits() -> bool {
    AUDIT.with(|audit| audit.borrow().is_some())
}

/// Starts this thread's audit.
pub(crate) fn audit() {
    AUDIT.with(|audit| *audit.borrow_mut() = Some(Audit::default()));
}

/// Ends this thread's audit, with what it found.
pub(crate) fn audited() -> Audit {
    AUDIT.with(|audit| audit.borrow_mut().take().unwrap_or_default())
}

/// Notes the facts' read of `key`.
pub(crate) fn derived(key: &rawr_runtime::item::Key, erased: Option<rawr_lower::Erased>) {
    AUDIT.with(|audit| {
        if let Some(audit) = audit.borrow_mut().as_mut() {
            audit.derived.insert(key.to_string(), erased);
        }
    });
}

/// Notes the parser's read of `key`, and that the facts decided nothing
/// for it outside an audit.
pub(crate) fn parsed(key: &rawr_runtime::item::Key, reaches: bool) {
    AUDIT.with(|audit| {
        if let Some(audit) = audit.borrow_mut().as_mut() {
            audit.parsed.insert(key.to_string(), reaches);
        }
    });
}

/// Notes that the facts decided a read.
pub(crate) fn decide() {
    DECIDED.with(|decided| decided.set(decided.get() + 1));
}

/// How many reads the facts decided on this thread.
pub(crate) fn decided() -> usize {
    DECIDED.with(Cell::get)
}

mod facts {
    use super::super::erased::{Build, Called, Declared, Facts, Held};
    use super::super::{Place, Target};

    /// A build that holds each function `native` names, and nothing
    /// else.
    struct Holding(Vec<&'static str>);

    impl Build for Holding {
        fn function(&self, function: &Target) -> Option<Held> {
            Some(if self.0.contains(&function.place.name.as_str()) {
                Held::Native
            } else {
                Held::Source
            })
        }
        fn declared(&self, _: &Target) -> Option<Declared> {
            Some(Declared::Nowhere)
        }
        fn member(&self, _: &Target, _: &str) -> Option<Held> {
            None
        }
        fn resident(&self, _: &Target) -> Option<Held> {
            None
        }
        fn trait_(&self, _: &Target) -> Option<Held> {
            None
        }
    }

    fn target(module: &str, name: &str) -> Target {
        Target {
            package: "parts".into(),
            place: Place {
                module: vec![module.into()],
                name: name.into(),
            },
        }
    }

    /// A std call at a parameter reaches nothing, a call of a crate
    /// function no facade holds reaches wherever it is, and one the build
    /// holds reaches only at the body's parameters (D1188.1).
    #[test]
    fn a_body_s_facts_read_as_the_build_holds_its_callees() {
        let called = |callee: &str, arguments: &[&str]| Called {
            callee: callee.into(),
            arguments: arguments
                .iter()
                .map(|argument| (*argument).into())
                .collect(),
        };
        let clone = called("core::clone::Clone::clone@src/clone.rs:1:1", &["T"]);
        let facts = Facts::with_functions(&[], &[(clone.clone(), None)]);
        let twice = target("shapes", "twice");
        assert_eq!(
            facts
                .read(&twice, &Holding(vec![]))
                .map(|erased| erased.reaches),
            Some(false),
            "a std call at T reaches no crate"
        );
        let again = target("boxes", "again");
        let facts =
            Facts::with_functions(&["T"], &[(clone, None), (called("", &["T"]), Some(again))]);
        assert_eq!(
            facts
                .read(&twice, &Holding(vec![]))
                .map(|erased| erased.reaches),
            Some(true),
            "`again`, which no facade holds, runs from source"
        );
        assert_eq!(
            facts
                .read(&twice, &Holding(vec!["again"]))
                .map(|erased| erased.reaches),
            Some(true),
            "a held `again` at T is a native item at the body's parameter"
        );
        let fixed = Facts::with_functions(
            &["T"],
            &[(called("", &["i64"]), Some(target("boxes", "again")))],
        );
        assert_eq!(
            fixed
                .read(&twice, &Holding(vec!["again"]))
                .map(|erased| erased.reaches),
            Some(false),
            "a held `again` at i64 is fixed"
        );
        let sibling = Facts::with_functions(
            &["T"],
            &[(called("", &["T"]), Some(target("shapes", "helper")))],
        );
        let read = sibling
            .read(&twice, &Holding(vec![]))
            .expect("a sibling's call is decided");
        assert!(!read.reaches, "a sibling reaches once it is an instance's");
        assert_eq!(
            read.siblings,
            vec![rawr_runtime::ImmutableString::from("helper")]
        );
    }
}

thread_local! {
    static UNBATCHED: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread's compiles batch a round's needs' callees
/// (D1188.2): the rounds alone find them once [`unbatched`] is called.
pub(crate) fn batches() -> bool {
    !UNBATCHED.with(Cell::get)
}

/// Sets whether this thread's compiles find each callee by the rounds
/// alone, which a batched run is checked against.
pub(crate) fn unbatched(unbatched: bool) {
    UNBATCHED.with(|cell| cell.set(unbatched));
}

thread_local! {
    static WRITTEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Notes that a compile on this thread wrote a piece whose first item is
/// the function `root` of the program module `module` (D1187.3).
pub(crate) fn written(module: &str, root: &str) {
    WRITTEN.with(|written| written.borrow_mut().push(format!("{module}::{root}")));
}

/// Each piece this thread's compiles wrote since the last call, by the
/// path of the function it declares first, in order.
pub(crate) fn pieces_written() -> Vec<String> {
    WRITTEN.with(RefCell::take)
}
