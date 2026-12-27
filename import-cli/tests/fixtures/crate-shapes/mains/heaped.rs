// rawr
use natives::heaped::{counts, heap};

fn main() {
    println!("{:?}", heap(vec![3, 1, 2]));
    println!("{}", counts("a b a"));
    println!("{}", parts::ordered(vec![1, 1, 2]));
}
