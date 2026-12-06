//! std items crate code names, which rawr reads as rustc does: std's
//! iterator structs as rawr's iterators of their items, and a primitive's
//! name a `use` binds to std's module of that name as the primitive.

use crate::package::Compiler;
use rawr_runtime::Engine;

/// What `source` prints.
fn printed(source: &str) -> String {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    Compiler::new(&engine)
        .run(source)
        .unwrap_or_else(|error| panic!("{error}"));
    lines.lock().unwrap().clone()
}

#[test]
fn btree_map_iterator_structs_are_iterators_of_entries() {
    // `btree_map::Iter<'a, K, V>` and `Range<'a, K, V>` are iterators of
    // `(&'a K, &'a V)`, and `IntoIter<K, V>` one of `(K, V)`, in a field
    // and in a local.
    let output = printed(
        r#"
use std::collections::{btree_map, BTreeMap};
struct Walk<'a> { rest: btree_map::Iter<'a, u8, char> }
struct Span<'a> { rest: btree_map::Range<'a, u8, char> }
fn main() {
    let map = BTreeMap::from([(1u8, 'a'), (2, 'b'), (3, 'c')]);
    let mut walk = Walk { rest: map.iter() };
    let mut span = Span { rest: map.range(2..) };
    println!("{:?} {:?}", walk.rest.next(), span.rest.next());
    let mut owned: btree_map::IntoIter<u8, char> = map.clone().into_iter();
    let first: Option<(u8, char)> = owned.next();
    println!("{first:?} {:?}", owned.next());
}
main();
"#,
    );
    assert_eq!(
        output,
        "Some((1, 'a')) Some((2, 'b'))\nSome((1, 'a')) Some((2, 'b'))\n"
    );
}

#[test]
fn enumerate_iter_mut_and_drain_structs_are_iterators_of_their_items() {
    // `Enumerate<I>` is an iterator of `(usize, I::Item)`, `slice::IterMut<'a,
    // T>` one of `&'a mut T` and `vec::Drain<'a, T>` one of `T`.
    let output = printed(
        r#"
use std::iter::Enumerate;
struct Counted<'a> { rest: Enumerate<std::slice::Iter<'a, char>> }
fn bump(rest: std::slice::IterMut<'_, i32>) {
    for value in rest { *value += 10; }
}
fn main() {
    let letters = ['x', 'y'];
    let mut counted = Counted { rest: letters.iter().enumerate() };
    println!("{:?} {:?}", counted.rest.next(), counted.rest.next());
    let mut values = vec![1, 2, 3];
    bump(values.iter_mut());
    let drained: std::vec::Drain<'_, i32> = values.drain(..2);
    let taken: Vec<i32> = drained.collect();
    println!("{taken:?} {values:?}");
}
main();
"#,
    );
    assert_eq!(output, "Some((0, 'x')) Some((1, 'y'))\n[11, 12] [13]\n");
}

#[test]
fn a_primitive_module_a_use_binds_is_the_primitive_in_a_type() {
    // rustc reads `isize` beside `use core::isize;` as the primitive in a
    // type, and `isize::MAX` through the module, as num-traits writes.
    let output = printed(
        r#"
use core::{isize, u8};
fn widest(small: u8) -> Option<isize> {
    let wide: isize = small as isize;
    if wide < isize::MAX { Some(wide) } else { None }
}
fn main() {
    println!("{:?} {}", widest(7), u8::MAX);
}
main();
"#,
    );
    assert_eq!(output, "Some(7) 255\n");
}
