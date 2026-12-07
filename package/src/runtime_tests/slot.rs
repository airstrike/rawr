//! eval::slot's tests, which compile the programs whose functions they
//! see the slot engine or the tree-walker run.

use crate::Compiler;
use rawr_runtime::{Engine, Scope};

/// Which engine each of `source`'s functions that ran was given, by name,
/// after `run()` returned what it returns.
fn engines(source: &str) -> (i64, Vec<(String, String)>) {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(source)
        .unwrap_or_else(|error| panic!("{error}"));
    let value = engine
        .call_fn::<i64>(&mut Scope::new(), &ast, "run", ())
        .unwrap_or_else(|error| panic!("{error}"));
    let chosen = ast
        .iter_fn_def()
        .map(|fn_def| {
            let name = fn_def.name.trim_start_matches('\0').to_string();
            (name, format!("{:?}", fn_def.slot))
        })
        .filter(|(_, choice)| choice != "Choice(undecided)")
        .collect();
    (value, chosen)
}

/// Loops, a `match` with a guard, a field written through `&mut self`, an
/// early `return` and a `break` with a value run in the slot engine, and
/// give what Rust gives.
#[test]
fn a_plain_body_runs_in_the_slot_engine() {
    let (value, chosen) = engines(
        r#"
        #[derive(Clone, Copy)]
        pub struct Size { pub width: i64, pub height: i64 }
        #[derive(Clone, Copy)]
        pub enum Length { Fill, Portion(i64), Fixed(i64) }
        impl Size {
            pub fn grow(&mut self, by: i64) { self.width += by; self.height = self.height * 2; }
        }
        fn factor(length: Length, cap: i64) -> i64 {
            match length {
                Length::Fill => 1,
                Length::Portion(n) if n > cap => cap,
                Length::Portion(n) => n,
                Length::Fixed(_) => 0,
            }
        }
        fn first_over(values: &Vec<i64>, limit: i64) -> i64 {
            for v in values {
                if *v > limit { return *v; }
            }
            -1
        }
        pub fn run() -> i64 {
            let mut size = Size { width: 1, height: 2 };
            size.grow(3);
            let mut total = 0;
            for i in 0..10 {
                if i % 2 == 0 { continue; }
                total += factor(Length::Portion(i), 5) + factor(Length::Fill, 5);
            }
            let mut n = 0;
            let found = loop { n += 1; if n * n > 30 { break n; } };
            let values = vec![3, 9, 4];
            total * 1000 + size.width * 100 + size.height * 10 + found + first_over(&values, 5) * 10000
        }
        "#,
    );
    let total = [1, 3, 5, 5, 5].iter().map(|n| n + 1).sum::<i64>();
    assert_eq!(value, total * 1000 + 4 * 100 + 4 * 10 + 6 + 9 * 10000);
    // `RAWR_TREE_WALK` set and not `0` runs every function in the
    // tree-walker.
    let walk_forced =
        std::env::var_os("RAWR_TREE_WALK").is_some_and(|value| !value.is_empty() && value != "0");
    let expected = if walk_forced {
        "Choice(tree-walker)"
    } else {
        "Choice(slot engine)"
    };
    assert_eq!(chosen.len(), 4, "{chosen:?}");
    for (name, choice) in &chosen {
        assert_eq!(choice, expected, "{name}");
    }
}

/// A body that reads a property, `str::len`'s `bytes`, runs in the slot
/// engine: on a parameter, on a field of `self`, and at a chain's end
/// after a call.
#[test]
fn a_property_runs_in_the_slot_engine() {
    let (value, chosen) = engines(
        r#"
        pub struct Text { pub content: String }
        impl Text {
            fn width(&self) -> usize {
                self.content.len()
            }
        }
        fn measure(content: &str) -> usize {
            content.len() + content.trim().len() * 10
        }
        pub fn run() -> i64 {
            let text = Text { content: String::from("four") };
            (measure(" seven ") + text.width() * 100) as i64
        }
        "#,
    );
    assert_eq!(value, 7 + 50 + 400);
    let walk_forced =
        std::env::var_os("RAWR_TREE_WALK").is_some_and(|value| !value.is_empty() && value != "0");
    for name in ["measure", "width"] {
        assert!(
            chosen.iter().any(|(ran, choice)| ran.ends_with(name)
                && (walk_forced || choice == "Choice(slot engine)")),
            "{name}: {chosen:?}"
        );
    }
}

/// A slot body's call of a script function its site resolved enters it
/// directly: a local passed by value stays the caller's, a method changes
/// its receiver through `&mut self`, and a callee's failure comes back
/// wrapped in the call that failed, from the second call on as from the
/// first.
#[test]
fn a_resolved_script_call_is_entered_directly() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
            pub struct Counter { pub count: i64 }
            impl Counter {
                pub fn bump(&mut self, by: i64) { self.count += by; }
            }
            fn grown(mut n: i64) -> i64 { n += 1; n }
            fn fail(n: i64) -> i64 { if n > 2 { panic!("too far") } n }
            pub fn run() -> i64 {
                let n = 5;
                let mut counter = Counter { count: 0 };
                let mut total = 0;
                for i in 0..3 {
                    total += grown(n);
                    counter.bump(i);
                }
                total * 100 + n * 10 + counter.count
            }
            pub fn failing() -> i64 {
                let mut total = 0;
                for i in 0..5 { total += fail(i); }
                total
            }
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    for _ in 0..2 {
        let value = engine
            .call_fn::<i64>(&mut Scope::new(), &ast, "run", ())
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(value, 18 * 100 + 5 * 10 + 3);
        let error = engine
            .call_fn::<i64>(&mut Scope::new(), &ast, "failing", ())
            .expect_err("a panic in the callee");
        let text = error.to_string();
        assert!(text.contains("too far"), "{text}");
        assert!(text.contains("fail"), "{text}");
    }
}

/// A trait method called round after round on each element of a field's
/// `&mut` slice, beside another field's borrow, changes the element
/// where it is and leaves the other parts as Rust's disjoint borrows do
/// (D591.3, D1113), its call site's later calls as its first.
#[test]
fn a_method_on_a_lent_element_changes_it_where_it_is() {
    let (value, chosen) = engines(
        r#"
        pub trait Grow { fn grow(&mut self, by: i64) -> i64; }
        pub struct Counter { pub count: i64 }
        impl Grow for Counter {
            fn grow(&mut self, by: i64) -> i64 { self.count += by; self.count }
        }
        pub struct Holder { pub counters: Vec<Counter>, pub rounds: i64 }
        fn grow_all<W: Grow>(items: &mut [W], rounds: &mut i64) -> i64 {
            *rounds += 1;
            let mut total = 0;
            for (i, item) in items.iter_mut().enumerate() {
                total += item.grow(i as i64 + 1);
            }
            total
        }
        impl Holder {
            fn grow(&mut self) -> i64 { grow_all(&mut self.counters, &mut self.rounds) }
        }
        pub fn run() -> i64 {
            let mut holder = Holder {
                counters: vec![Counter { count: 0 }, Counter { count: 10 }],
                rounds: 0,
            };
            let mut last = 0;
            for _ in 0..3 {
                last = holder.grow();
            }
            last + holder.counters[0].count * 1000 + holder.counters[1].count * 100_000
                + holder.rounds * 10_000_000
        }
        "#,
    );
    // After three rounds the counters are 3 and 16.
    assert_eq!(value, (3 + 16) + 3 * 1000 + 16 * 100_000 + 3 * 10_000_000);
    let walk_forced =
        std::env::var_os("RAWR_TREE_WALK").is_some_and(|value| !value.is_empty() && value != "0");
    assert!(
        chosen.iter().any(|(ran, choice)| ran.contains("grow_all")
            && (walk_forced || choice == "Choice(slot engine)")),
        "{chosen:?}"
    );
}

/// A receiver's entry check and a match subject's, which a site passes
/// again for a value of the schema it last passed, give what they gave
/// the first time: each variant matches its own arm, call after call.
#[test]
fn a_repeated_check_matches_each_variant_as_the_first_did() {
    let (value, _) = engines(
        r#"
        #[derive(Clone, Copy)]
        pub enum Step { Up(i64), Down(i64), Stay }
        pub struct Walker { pub at: i64 }
        impl Walker {
            fn take(&mut self, step: Step) -> i64 {
                match step {
                    Step::Up(by) => self.at += by,
                    Step::Down(by) => self.at -= by,
                    Step::Stay => {}
                }
                self.at
            }
        }
        pub fn run() -> i64 {
            let mut walker = Walker { at: 0 };
            let steps = [Step::Up(5), Step::Stay, Step::Down(2), Step::Up(10), Step::Down(1)];
            let mut trail = 0;
            for round in 0..4 {
                for step in steps {
                    trail = trail * 3 % 1_000_003 + walker.take(step) + round;
                }
            }
            trail * 1000 + walker.at
        }
        "#,
    );
    let steps = [(1, 5), (0, 0), (-1, 2), (1, 10), (-1, 1)];
    let (mut at, mut trail) = (0i64, 0i64);
    for round in 0..4 {
        for (sign, by) in steps {
            at += sign * by;
            trail = trail * 3 % 1_000_003 + at + round;
        }
    }
    assert_eq!(value, trail * 1000 + at);
}

/// A `u64` and an `f32` passed to a generic parameter keep their kinds
/// there, as their `Debug` text shows: the slot engine tags each where
/// it is passed.
#[test]
fn a_value_passed_to_a_generic_parameter_keeps_its_kind() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
            fn show<T: std::fmt::Debug>(value: T) -> String {
                format!("{value:?}")
            }
            pub fn run() -> String {
                let big = u64::MAX;
                let tenth = 0.1f32;
                format!("{} {} {}", show(big), show(tenth), show((tenth, big)))
            }
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let text = engine
        .call_fn::<rawr_runtime::ImmutableString>(&mut Scope::new(), &ast, "run", ())
        .unwrap_or_else(|error| panic!("{error}"));
    let tenth = 0.1f32;
    let expected = format!("{:?} {tenth:?} {:?}", u64::MAX, (tenth, u64::MAX));
    assert_eq!(text.as_str(), expected);
}

/// Integer and float operators, and the narrowing that wraps a narrow
/// kind's or an `f32`'s result, give what Rust gives, their overflow and
/// division panics included.
#[test]
fn scalar_operators_and_narrowing_give_what_rust_gives() {
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
            fn add(a: u8, b: u8) -> u8 { a + b }
            fn wide(a: i64, b: i64) -> i64 { a * b }
            fn share(a: i64, b: i64) -> i64 { a / b }
            fn mean(a: f32, b: f32) -> f32 { (a + b) / 2.0 }
            pub fn run() -> i64 {
                let third = 1.0f32 / 3.0;
                let rounded = third * 3.0 == 1.0;
                let small = 0.1f32 + 0.2f32;
                let mut total = add(200, 55) as i64;
                total += wide(-4, 5) + share(-7, 2) * 1000 + (7 % -3) * 100000;
                if rounded { total += 1_000_000; }
                if small == 0.3f32 { total += 10_000_000; }
                if mean(1.0, 2.0) > 1.4 && mean(1.0, 2.0) < 1.6 { total += 100_000_000; }
                if 3 <= 3 && 2 != 3 && 2.5 >= 2.5 { total += 1_000_000_000; }
                total
            }
            pub fn overflow() -> i64 { add(200, 56) as i64 }
            pub fn wide_overflow() -> i64 { wide(i64::MAX, 2) }
            pub fn by_zero() -> i64 { share(1, 0) }
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let third = 1.0f32 / 3.0;
    // `7 % -3` is 1, as Rust gives it.
    let mut expected = 255 + -20 + (-7 / 2) * 1000 + 100_000;
    if third * 3.0 == 1.0 {
        expected += 1_000_000;
    }
    if 0.1f32 + 0.2f32 == 0.3f32 {
        expected += 10_000_000;
    }
    expected += 100_000_000 + 1_000_000_000;
    for _ in 0..2 {
        let value = engine
            .call_fn::<i64>(&mut Scope::new(), &ast, "run", ())
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(value, expected);
        for (name, message) in [
            ("overflow", "attempt to add with overflow"),
            ("wide_overflow", "overflow"),
            ("by_zero", "attempt to divide by zero"),
        ] {
            let error = engine
                .call_fn::<i64>(&mut Scope::new(), &ast, name, ())
                .expect_err(name);
            assert!(error.to_string().contains(message), "{name}: {error}");
        }
    }
}

/// A slot body calls the native function or method its site settled on
/// directly: the same site gives what Rust gives on every call, with a
/// receiver it changes in place, and another type's arguments resolve
/// their own function.
#[test]
fn a_settled_native_call_runs_directly_with_rusts_values() {
    let (value, chosen) = engines(
        r#"
        fn widest(widths: &Vec<f64>) -> f64 {
            let mut widest = 0.0;
            for w in widths {
                widest = widest.max(*w);
            }
            widest
        }
        fn pushed(values: &mut Vec<i64>, n: i64) -> usize {
            for i in 0..n { values.push(i.abs()); }
            values.len()
        }
        pub fn run() -> i64 {
            let widths = vec![1.5, 4.0, 2.5];
            let mut values = Vec::new();
            let count = pushed(&mut values, 3) + pushed(&mut values, 2);
            let total: i64 = values.iter().sum();
            (widest(&widths) * 10.0) as i64 + count as i64 * 100 + total * 1000
        }
        "#,
    );
    assert_eq!(value, 40 + 800 + 4000);
    assert!(
        chosen
            .iter()
            .any(|(name, choice)| name.ends_with("::pushed") && choice.contains("slot")),
        "{chosen:?}"
    );
}

/// A slot body lends a local's field to a call and moves another out,
/// reaching each by the local's slot: the call changes the field where it
/// is, a copy taken between calls keeps its own value, and the local is
/// plain again after each call.
#[test]
fn a_lent_or_moved_field_is_reached_by_its_locals_slot() {
    let (value, chosen) = engines(
        r#"
        #[derive(Clone, Copy)]
        pub struct Size { pub w: i64 }
        pub struct Tag { pub n: i64 }
        pub struct Layout { pub pos: i64, pub size: Size, pub tag: Tag }
        fn grow(size: &mut Size, by: i64) { size.w += by; }
        fn read(size: &Size) -> i64 { size.w }
        pub fn run() -> i64 {
            let mut l = Layout { pos: 1, size: Size { w: 2 }, tag: Tag { n: 3 } };
            grow(&mut l.size, 3);
            let seen = read(&l.size);
            let mut other = l.size;
            other.w = 100;
            grow(&mut l.size, 10);
            let taken = l.tag;
            l.size.w * 1000 + seen * 10 + l.pos + taken.n * 100000 + other.w * 1000000
        }
        "#,
    );
    assert_eq!(value, 100_000_000 + 300_000 + 15_000 + 50 + 1);
    assert!(
        chosen
            .iter()
            .any(|(name, choice)| name == "run" && choice.contains("slot")),
        "{chosen:?}"
    );
}

/// A call's arguments stay on the slot stack while the call takes them:
/// a captured local passed first by value, a receiver's method with
/// arguments, and nested calls each get their own, in order.
#[test]
fn a_calls_arguments_are_taken_in_order_from_the_stack() {
    let (value, chosen) = engines(
        r#"
        pub struct Acc { pub n: i64 }
        impl Acc {
            pub fn add(&mut self, a: i64, b: i64) -> i64 { self.n = self.n * 100 + a * 10 + b; self.n }
        }
        fn digits(a: i64, b: i64, c: i64) -> i64 { a * 100 + b * 10 + c }
        pub fn run() -> i64 {
            let x = 1;
            let next = || x + 1;
            let mut acc = Acc { n: 0 };
            let first = digits(x, next(), digits(0, 0, 3));
            let second = acc.add(digits(0, 0, 4), 5) + acc.add(6, x);
            first * 1_000_000 + second
        }
        "#,
    );
    assert_eq!(value, 123 * 1_000_000 + 45 + 4561);
    assert!(
        chosen
            .iter()
            .any(|(name, choice)| name == "run" && choice.contains("slot")),
        "{chosen:?}"
    );
}

/// A field read through a copy's shared fields gives the field, and a
/// later write to one copy leaves the other as it was.
#[test]
fn reading_a_field_of_a_copy_leaves_both_copies_whole() {
    let (value, _) = engines(
        r#"
        #[derive(Clone, Copy)]
        pub struct Size { pub width: i64, pub height: i64 }
        #[derive(Clone, Copy)]
        pub struct Limits { pub min: Size, pub max: Size }
        impl Limits {
            pub fn span(&self) -> i64 { self.max.width - self.min.width }
        }
        pub fn run() -> i64 {
            let limits = Limits { min: Size { width: 1, height: 2 }, max: Size { width: 10, height: 20 } };
            let mut copy = limits;
            let read = copy.max.height + limits.min.height;
            copy.max.width = 50;
            let mut whole = copy.max;
            whole.height = 7;
            read * 10000 + limits.span() * 100 + copy.span() + copy.max.height + whole.height * 1000
        }
        "#,
    );
    assert_eq!(value, 22 * 10000 + 9 * 100 + 49 + 20 + 7 * 1000);
}

/// A call's parameters bind in order, each its own writable local, past
/// the room a fresh scope starts with.
#[test]
fn many_parameters_bind_in_order_and_can_change() {
    let (value, _) = engines(
        r#"
        fn digits(mut a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64, i: i64, mut j: i64) -> i64 {
            a += 0; j *= 1;
            ((((((((a * 10 + b) * 10 + c) * 10 + d) * 10 + e) * 10 + f) * 10 + g) * 10 + h) * 10 + i) * 10 + j
        }
        pub fn run() -> i64 { digits(1, 2, 3, 4, 5, 6, 7, 8, 9, 0) }
        "#,
    );
    assert_eq!(value, 1_234_567_890);
}

/// Each frame keeps its own operands while the calls its arguments make
/// run, recursion included.
#[test]
fn operands_survive_the_calls_between_them() {
    let (value, _) = engines(
        r#"
        fn pair(a: i64, b: i64) -> i64 { a * 100 + b }
        fn depth(n: i64) -> i64 { if n == 0 { 0 } else { pair(n, depth(n - 1) % 100) % 10000 } }
        pub fn run() -> i64 { pair(depth(3), pair(depth(2), 7)) }
        "#,
    );
    let depth = |n: i64| (1..=n).fold(0, |acc, n| (n * 100 + acc % 100) % 10000);
    assert_eq!(value, depth(3) * 100 + depth(2) * 100 + 7);
}

/// A local a closure captured reads what the closure left in it, and a
/// plain local reads its own value.
#[test]
fn a_captured_local_reads_what_the_closure_left() {
    let (value, _) = engines(
        r#"
        pub fn run() -> i64 {
            let mut count = 1;
            let plain = 5;
            let mut bump = |by: i64| count += by;
            bump(2);
            bump(3);
            count * 10 + plain
        }
        "#,
    );
    assert_eq!(value, 65);
}
