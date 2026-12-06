use super::Pending;
use crate::package::import::runner::account::{self, Axis, Refusal};
use rawr_runtime::host::ImportAllocation as _;

fn native() -> account::Native {
    account::Native::transform(account::fixtures::carrier())
}

#[test]
fn unfinished_construction_releases_its_attempt() {
    let native = native();
    let baseline = native.owners();
    let pending = Pending::transform(native.attempt().unwrap());
    let owner = pending.support_owner().unwrap();
    assert_eq!(native.owners(), baseline + 1);
    assert!(pending.receipt.get().is_none());
    drop(owner);
    drop(pending);
    assert_eq!(native.owners(), baseline);
}

#[test]
fn completed_clones_share_one_receipt_until_the_last_retires() {
    let native = native();
    let baseline = native.owners();
    let mut pending = Pending::transform(native.attempt().unwrap());
    pending.retain_checked(Some(1), Some(41)).unwrap();
    let executable = pending.support_owner().unwrap();
    let closure = executable.clone();
    let receipt = std::sync::Arc::clone(&pending.receipt);
    pending.finish().require(Some(&executable));
    assert!(receipt.get().is_some());
    drop(receipt);
    assert_eq!(native.owners(), baseline + 1);
    drop(executable);
    assert_eq!(native.owners(), baseline + 1);

    // An overlapping holder shares the latch: its refusal latches the account.
    let mut overlapping = Pending::transform(native.attempt().unwrap());
    assert_eq!(native.owners(), baseline + 2);
    assert!(overlapping.retain_checked(Some(1), None).is_err());
    assert_eq!(native.first_refusal(), Some(Refusal { axis: Axis::Bytes }));
    drop(overlapping);
    assert_eq!(native.owners(), baseline + 1);
    drop(closure);
    assert_eq!(native.owners(), baseline);
}
