// rawr
// A crate's function passed by its path where a crate function takes a
// function pointer, as rawr-hot's `Subscription::run(rawr_hot::generations)`
// does: the function is native, so its own pointer fills the parameter. A
// generic one fills it at the instance the pointer's type fixes.

use events::grid::{built, eleven, produce, three};

fn main() {
    println!("produced {}", produce(eleven));
    println!("built {}", built(eleven));
    println!("generic {}", produce(three));
    println!("generic built {}", built::<u32>(three));
}
