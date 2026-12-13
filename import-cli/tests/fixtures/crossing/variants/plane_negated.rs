// rawr
// iced's scrollable: `renderer.with_translation(-translation, ..)`, a
// unary minus on a crate's generic `Vector` through its `impl Neg`.

use events::plane::{Point, Vector};

fn main() {
    let translation = Vector::new(1.5_f32, -2.0);
    let back = -translation;
    let point = Point::new(3.0_f32, 4.0) + -translation;
    println!("{back:?} {point:?}");
}
