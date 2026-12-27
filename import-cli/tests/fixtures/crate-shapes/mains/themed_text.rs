// rawr
use natives::compose::text;

/// The program's own theme, which the widget crate's generic text is
/// instantiated at, so that crate's generic items run from source.
struct Mine;

fn main() {
    let label = text::<Mine>("hello").size(3);
    println!("{}", label.describe());
}
