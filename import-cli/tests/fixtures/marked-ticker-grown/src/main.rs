// rawr
// A marked `main` that hands control to a native loop, which calls the
// script function `step` back each tick, with a registry crate's type.

fn step(tick: i64) -> String {
    let version = semver::Version::new(1, 0, tick as u64);
    format!("{tick} at {}", version.patch)
}

fn main() {
    ticker::run(step, 3000);
}
