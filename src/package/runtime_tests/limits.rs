//! api::limits's test, which compiles a deep builder chain.

use rawr_runtime::Engine;

#[test]
fn deeply_nested_builder_chains_compile() {
    // Deep parses need a main-thread-sized stack, not the 2 MiB test-thread default.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(deeply_nested_builder_chains)
        .unwrap()
        .join()
        .unwrap();
}

fn deeply_nested_builder_chains() {
    let mut view = String::from("Node::new(0)");
    for _ in 0..40 {
        view = format!("Node::new(1).child({view}).pad(1).width(1)");
    }
    let source = format!(
        "struct Node {{ size: i64 }}
         impl Node {{
             fn new(size: i64) -> Node {{ Node {{ size }} }}
             fn child(&self, child: Node) -> Node {{ Node {{ size: self.size + child.size }} }}
             fn pad(&self, by: i64) -> Node {{ Node {{ size: self.size + by }} }}
             fn width(&self, by: i64) -> Node {{ Node {{ size: self.size + by }} }}
             fn view() -> Node {{ {view} }}
         }}
         Node::view().size"
    );
    let engine = Engine::new();
    let ast = crate::package::Compiler::new(&engine)
        .compile(&source)
        .unwrap();
    assert_eq!(engine.eval_ast::<i64>(&ast).unwrap(), 120);
}
