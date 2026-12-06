use rawr_runtime::plugin::*;

#[derive(Clone)]
pub struct Point {
    x: f32,
    y: f32,
}

#[export_module]
pub mod test_module {
    pub use super::Point;
    #[rawr_fn(name = "foo", get = "bar")]
    pub fn test_fn(input: Point) -> bool {
        input.x > input.y
    }

    #[rawr_fn(get = "bar")]
    pub fn foo(input: Point) -> bool {
        input.x < input.y
    }
}

fn main() {
    let n = Point { x: 0.0, y: 10.0 };
    if test_module::test_fn(n) {
        println!("yes");
    } else {
        println!("no");
    }
}
