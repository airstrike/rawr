use crate::{Engine, Scope};

/// Which engine each of `source`'s functions that ran was given, by name,
/// after `run()` returned what it returns.
fn engines(source: &str) -> (i64, Vec<(String, String)>) {
    let engine = Engine::new();
    let ast = engine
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
    let expected = if super::choice::walk_forced() {
        "Choice(tree-walker)"
    } else {
        "Choice(slot engine)"
    };
    assert_eq!(chosen.len(), 4, "{chosen:?}");
    for (name, choice) in &chosen {
        assert_eq!(choice, expected, "{name}");
    }
}

/// A body that reads a property, `str::len`'s `bytes`, stays whole in the
/// tree-walker.
#[test]
fn a_property_keeps_its_body_in_the_tree_walker() {
    let (value, chosen) = engines(
        r#"
        fn measure(content: &str) -> usize {
            content.len()
        }
        pub fn run() -> i64 {
            measure("seven!!") as i64
        }
        "#,
    );
    assert_eq!(value, 7);
    assert!(
        chosen
            .iter()
            .any(|(name, choice)| name.ends_with("measure") && choice == "Choice(tree-walker)"),
        "{chosen:?}"
    );
}

/// A slot body's call of a script function its site resolved enters it
/// directly: a local passed by value stays the caller's, a method changes
/// its receiver through `&mut self`, and a callee's failure comes back
/// wrapped in the call that failed, from the second call on as from the
/// first.
#[test]
fn a_resolved_script_call_is_entered_directly() {
    let engine = Engine::new();
    let ast = engine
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
