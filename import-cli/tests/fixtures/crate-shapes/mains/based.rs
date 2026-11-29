// rawr
use natives::looks::{self, Base, Look};

struct Mine(bool);

impl looks::Base for Mine {
    fn default(dark: bool) -> Self {
        Mine(dark)
    }
}

fn shown(look: Look) -> String {
    format!("{look:?}")
}

fn fallback() -> Result<Mine, Look> {
    Err(looks::Base::default(true))
}

fn main() {
    let look: Look = looks::Base::default(true);
    let other = <Look as looks::Base>::default(false);
    let imported: Look = Base::default(false);
    let mine: Mine = looks::Base::default(true);
    let theirs = <Mine as looks::Base>::default(false);
    println!("{look:?} {other:?} {imported:?} {} {}", mine.0, theirs.0);
    println!(
        "{} {:?}",
        shown(looks::Base::default(true)),
        fallback().err()
    );
}
