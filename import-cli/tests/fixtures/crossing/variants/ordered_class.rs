// rawr
// A crate's generic `largest` and `sorted_partially` at the program's own
// types, ordered by the program's `Ord` and `PartialOrd`: `Rank` orders
// backwards by hand, and `Pair` derives its order.

use events::ordered::{largest, sorted_partially};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Rank(u32);

impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rank {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.cmp(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Pair(u8, char);

fn main() {
    let ranks = [Rank(3), Rank(1), Rank(2)];
    println!("largest rank {:?}", largest(&ranks));
    println!("sorted ranks {:?}", sorted_partially(&ranks));
    let pairs = [Pair(2, 'a'), Pair(1, 'z'), Pair(2, 'b')];
    println!("largest pair {:?}", largest(&pairs));
    println!("sorted pairs {:?}", sorted_partially(&pairs));
}
