// rawr
// A program function generic over a crate trait's implementor, which
// rawr compiles once per instantiation, annotates a local with the
// parameter's associated type, `S::Out`, as iced's `run` loop holds a
// `P::Message`.

use events::piped::SomeTrait;

struct Doubled;

impl SomeTrait for Doubled {
    type Out = u64;

    fn start(&self) -> u32 {
        1
    }

    fn step(&self, word: &str) -> Option<u64> {
        (word == "go").then_some(2)
    }

    fn apply(&self, count: &mut u32, out: u64) {
        *count *= out as u32;
    }
}

fn stepped<S: SomeTrait>(stepper: &S, word: &str) -> u32 {
    let mut count = stepper.start();
    if let Some(step) = stepper.step(word) {
        let out: S::Out = step;
        println!("step {out:?}");
        stepper.apply(&mut count, out);
    }
    count
}

fn main() {
    println!("count {}", stepped(&Doubled, "go"));
    println!("count {}", stepped(&Doubled, "stay"));
}
