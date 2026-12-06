use rawr_runtime::plugin::*;

#[export_module]
pub mod test_module {
    #[rawr_fn(name = "test")]
    #[rawr_fn(pure)]
    pub fn test_fn(input: Point) -> bool {
        input.x > input.y
    }
}

fn main() {
    if test_module::test_fn(n) {
        println!("yes");
    } else {
        println!("no");
    }
}
