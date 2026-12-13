// rawr
use events::pixels::{Buffer, Pixel};

/// A brush that paints a pixel and records what it did, as iced's
/// scrollable `Action::perform(self, state, bounds, content, shell)`
/// takes its state and its shell `&mut`.
struct Brush<M> {
    by: u8,
    message: M,
}

impl<M> Brush<M> {
    fn paint(self, pixel: &mut Pixel, at: usize, shell: &mut Vec<M>) {
        pixel.0[at] += self.by;
        shell.push(self.message);
    }
}

/// The same as a function, whose first `&mut` is its receiver place.
fn touch<M>(pixel: &mut Pixel, at: usize, shell: &mut Vec<M>, message: M) {
    pixel.0[at] += 1;
    shell.push(message);
}

fn main() {
    let mut buffer = Buffer::new(2);
    let mut shell = Vec::new();
    let pixel = buffer.get_mut(1);
    Brush {
        by: 3,
        message: "painted",
    }
    .paint(pixel, 0, &mut shell);
    pixel.0[1] = 4;
    touch(pixel, 2, &mut shell, "touched");
    println!("{shell:?} {:?} lent {}", buffer.get(1), buffer.lent());
}
