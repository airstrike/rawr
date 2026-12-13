// rawr
use events::pixels::{Mode, Pen};

fn main() {
    let mut pen = Pen::down(10);
    let had = false;
    let at = 100;
    if let Some(at) = Some(at + 1) {
        // A pattern over a `&mut` a crate method returns binds its parts
        // `ref mut`, as iced's scrollable `let InputMethod::Enabled {
        // cursor, .. } = shell.input_method_mut()` does in a let chain.
        if !had && let Mode::Down { at, .. } = pen.mode_mut() {
            *at -= 3;
        }
        println!("{at}");
    }
    if let Mode::Down { width, .. } = pen.mode_mut() {
        *width += 2;
    }
    println!("{:?}", pen.mode());
}
