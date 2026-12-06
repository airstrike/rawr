use rawr::package::Compiler;
use rawr_runtime::Engine;

fn main() -> Result<(), rawr::package::eval::Error> {
    let value =
        Compiler::new(&Engine::new()).eval::<i64>(include_str!("scripts/nominal_counter.rs"))?;

    println!("Rawr nominal counter: {value}");
    Ok(())
}
