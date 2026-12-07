use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use super::{Building, Growth, Seeds, Stage};

fn seeds(names: &[&str]) -> Seeds {
    names.iter().map(|name| Box::from(*name)).collect()
}

/// A build in flight for what `growth` owes, whose thread never answers
/// until `sender` sends or goes.
fn in_flight(
    growth: &mut Growth,
) -> (
    Arc<AtomicBool>,
    mpsc::Sender<Result<super::Prepared, Box<str>>>,
) {
    let owed = growth.take_owed().expect("something is owed");
    let (sender, done) = mpsc::channel();
    let superseded = Arc::new(AtomicBool::new(false));
    growth.building = Some(Building {
        seeds: owed,
        superseded: Arc::clone(&superseded),
        began: std::time::Instant::now(),
        stage: Stage::Preparing(done),
    });
    (superseded, sender)
}

/// A save that runs new crate instances from source owes their native
/// form once; those the start's build served, or a growth already
/// served, are owed nothing (D1148.3).
#[test]
fn a_save_owes_the_native_form_of_what_it_newly_runs_from_source() {
    let mut growth = Growth::new(seeds(&["iced|run"]));
    growth.swapped(seeds(&["iced|run"]));
    assert_eq!(growth.take_owed(), None, "the start's own reach is served");
    growth.swapped(seeds(&["iced|run", "widget|container|Container"]));
    assert_eq!(
        growth.take_owed(),
        Some(seeds(&["widget|container|Container"]))
    );
    growth.unserved(seeds(&["widget|container|Container"]), &"no piece holds it");
    growth.swapped(seeds(&["widget|container|Container"]));
    assert_eq!(
        growth.take_owed(),
        None,
        "a growth tries each instance once"
    );
}

/// A save that arrives while a native build runs is taken at once: the
/// owner's look at the build doesn't wait for it, the save supersedes it
/// and owes its instances again, and the build that follows serves the
/// program as that save left it (Phase 1 of save-under-two-seconds).
#[test]
fn a_save_during_a_native_build_is_taken_without_waiting_for_it() {
    let mut growth = Growth::new(Seeds::new());
    growth.swapped(seeds(&["widget|container|Container"]));
    let (superseded, sender) = in_flight(&mut growth);
    assert!(
        growth.ended().is_none(),
        "a build still running is left to run"
    );
    assert!(growth.building(), "and stays in flight");
    // The next save starts: the build serves an older revision.
    growth.saved();
    assert!(
        superseded.load(Ordering::Relaxed),
        "the build is told to stop"
    );
    assert!(!growth.building());
    // The superseded build's end reaches no one.
    assert!(sender
        .send(Err("a newer save superseded it".into()))
        .is_err());
    growth.swapped(seeds(&[
        "widget|container|Container",
        "core|tree|Tree::new",
    ]));
    assert_eq!(
        growth.take_owed(),
        Some(seeds(&[
            "core|tree|Tree::new",
            "widget|container|Container"
        ])),
        "the next build serves what the superseded one owed, and the save's own"
    );
}

/// A build whose thread failed or ended ends the growth's step: its
/// instances run from source and are owed nothing more.
#[test]
fn a_failed_native_build_leaves_its_instances_from_source() {
    let mut growth = Growth::new(Seeds::new());
    growth.swapped(seeds(&["widget|container|Container"]));
    let (_, sender) = in_flight(&mut growth);
    sender
        .send(Err("the piece didn't build".into()))
        .expect("the growth listens");
    let (building, ended) = growth.ended().expect("the step ended");
    let super::Ended::Failed(reason) = ended else {
        panic!("a failed step")
    };
    assert_eq!(&*reason, "the piece didn't build");
    growth.unserved(building.seeds, &reason);
    growth.swapped(seeds(&["widget|container|Container"]));
    assert_eq!(growth.take_owed(), None);
    // A thread that ended without a word fails its step too.
    growth.swapped(seeds(&["core|tree|Tree::new"]));
    let (_, sender) = in_flight(&mut growth);
    drop(sender);
    assert!(matches!(growth.ended(), Some((_, super::Ended::Failed(_)))));
}

/// A native build's thread runs below a save's priority, so a save the
/// owner compiles meanwhile takes the processor first (Phase 16 of
/// save-under-two-seconds).
#[cfg(target_os = "macos")]
#[test]
fn a_native_build_thread_runs_below_a_saves_priority() {
    let class = std::thread::spawn(|| {
        super::yielding::lower();
        super::yielding::class()
    })
    .join()
    .unwrap();
    assert_eq!(
        class as u32,
        nix::libc::qos_class_t::QOS_CLASS_UTILITY as u32,
        "the build's thread runs at the utility class"
    );
}
