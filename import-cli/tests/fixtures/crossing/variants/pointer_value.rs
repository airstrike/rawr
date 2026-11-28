// rawr
// A value of a function pointer type passed where a crate function takes a
// function pointer: valid Rust, which rawr reports at the argument, since
// only a named function that captures nothing fills the pointer.

use events::grid::produce;

fn seven() -> i64 {
    7
}

fn through(f: fn() -> i64) -> i64 {
    produce(f)
}

fn main() {
    println!("{}", through(seven));
}
