// rawr
// iced_core's `impl<T> Add<Vector<T>> for Point<T>` when `Point` runs from
// source and `Vector` stays native: the program's generic point adds the
// crate's vector, and the impl's body reads the native vector's fields at
// the impl's own `T`.

use std::ops::Add;

use events::plane::Vector;

#[derive(Debug, Clone, Copy)]
struct Point<T = f32> {
    x: T,
    y: T,
}

impl<T> Add<Vector<T>> for Point<T>
where
    T: Add<Output = T>,
{
    type Output = Self;

    fn add(self, vector: Vector<T>) -> Self {
        Self {
            x: self.x + vector.x,
            y: self.y + vector.y,
        }
    }
}

fn main() {
    let point = Point { x: 1.0_f32, y: 2.0 };
    let moved = point + Vector::new(10.0_f32, 20.0);
    let counted = Point { x: 1_u32, y: 2 } + Vector::new(3_u32, 4);
    println!("{moved:?} {counted:?}");
}
