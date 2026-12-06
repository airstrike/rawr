//! rawr embedded: a Rust program that loads a script written in Rust.
use rawr_package::Compiler;
use rawr_runtime::{Engine, Scope};

fn main() -> Result<(), rawr_package::eval::Error> {
    let engine = Engine::new();
    let ast = Compiler::new(&engine).compile(include_str!("scripts/cart.rs"))?;
    Ok(engine.call_fn::<()>(&mut Scope::new(), &ast, "main", ())?)
}
