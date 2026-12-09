// rawr
use natives::stamps::{self, Stamp};

struct Tag(i64);

impl Stamp for Tag {
    fn label(&self) -> String {
        format!("tag {}", self.0)
    }

    fn stamp(self) -> String {
        format!("stamped {}", self.0)
    }
}

fn main() {
    println!("{}", stamps::label_of(Box::new(Tag(2))));
    println!("{}", Tag(3).stamp());
}
