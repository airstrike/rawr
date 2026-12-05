// rawr
// iced_core's `layout::positioned`: a child borrowed from one field of a
// node lent `&mut` lives past a store into another field, as rustc allows.

use events::custom::{self, Node, Size};

struct Positioned;

impl custom::Place for Positioned {
    fn place(&self, node: &mut Node) {
        let child = &mut node.children[0];
        child.size = Size::new(2.0, 3.0);
        node.size = Size::new(child.size.width + 1.0, child.size.height + 1.0);
        child.translation = 5;
    }
}

fn main() {
    println!("{}", custom::positioned(Positioned));
}
