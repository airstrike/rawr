//! Code Rust accepts runs with Rust's meaning (D494.6): each test's
//! expected text is what the same program prints when rustc builds it in
//! debug, where overflow panics.

use crate::Compiler;
use rawr_runtime::Engine;

/// The `String` a program evaluates to.
fn text(source: &str) -> String {
    Compiler::new(&Engine::new())
        .eval::<String>(source)
        .unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn language_rust_meaning_float_comparison_is_ieee() {
    let value = text(
        r#"
        let nan = 0.0_f64 / 0.0;
        format!(
            "{} {} {} {} {} {} {} {} {} {:?} {} {}",
            0.0 < 1e-16,
            1e-300 > 0.0,
            0.1 + 0.2 == 0.3,
            nan == nan,
            nan != nan,
            nan < 1.0,
            nan >= 1.0,
            -0.0 == 0.0,
            5e-324 > 0.0,
            1.0_f64.partial_cmp(&nan),
            1.0_f64.max(nan),
            (0.1 + 0.2) != 0.3,
        )
        "#,
    );
    assert_eq!(
        value,
        "true true false false true false false true true None 1 true"
    );
}

#[test]
fn language_rust_meaning_f32_holds_f32_values() {
    // Literals and arithmetic whose `{float}` becomes an `f32` hold the
    // nearest `f32`, so exact comparison agrees with Rust's.
    let value = text(
        r#"
        let a = 0.1_f32 + 0.2_f32;
        let b: f32 = 1.0 / 3.0;
        let x: f32 = 0.1;
        let v: Vec<f32> = vec![0.1, 0.2];
        let mut acc = 0.0_f32;
        for _ in 0..10 { acc += 0.1; }
        format!(
            "{} {} {} {} {} {} {}",
            a == 0.3_f32,
            b * 3.0 == 1.0,
            (b as f64) == 1.0 / 3.0,
            x as f64,
            v[0] + v[1] == 0.3,
            acc,
            acc == 1.0,
        )
        "#,
    );
    assert_eq!(
        value,
        "true true false 0.10000000149011612 true 1.0000001 false"
    );
}

#[test]
fn language_rust_meaning_method_calls_never_reach_a_same_named_fn() {
    // rustc resolves `x.abs()` to `i64::abs` and `s.len()` to `str::len`;
    // a free `fn abs` or `fn len` is reached only by a free call.
    let value = text(
        r#"
        fn abs(x: i64) -> i64 { x + 1000 }
        fn len() -> usize { 99 }
        fn sqrt(x: f64) -> f64 { x + 1000.0 }
        fn sign(x: i64) -> i64 { 55 }
        fn to_string() -> String { String::from("mine") }
        fn push(x: i64) {}
        fn contains(x: i64) -> bool { true }
        let a: i64 = -5;
        let s = String::from("hey");
        let mut v = vec![1];
        v.push(2);
        format!(
            "{} {} {} {} {} {} {:?} {} {} {}",
            a.abs(),
            abs(a),
            s.len(),
            len(),
            16.0_f64.sqrt(),
            (-3_i64).signum(),
            v,
            v.contains(&7),
            5.to_string(),
            to_string(),
        )
        "#,
    );
    assert_eq!(value, "5 995 3 99 4 -1 [1, 2] false 5 mine");
}

#[test]
fn language_rust_meaning_step_by_steps() {
    // Walking every item of these ranges takes millions of operations;
    // stepping takes a few, as Rust's `StepBy` of a range does.
    let mut engine = Engine::new();
    engine.set_max_operations(20_000);
    let value = Compiler::new(&engine)
        .eval::<String>(
            r#"
            let a = vec![10, 20, 30, 40, 50];
            let b: Vec<i64> = a.iter().step_by(2).map(|x| *x + 1).collect();
            let c: Vec<i64> = (5..).step_by(10).take(3).collect();
            let mut s = 0;
            for i in (0..1_000_000_000_000i64).step_by(100_000_000_000) { s += i; }
            format!(
                "{:?} {:?} {} {:?} {} {:?} {:?} {} {} {:?}",
                (0..10).step_by(3).collect::<Vec<i64>>(),
                (1..=10).step_by(3).collect::<Vec<i64>>(),
                (0..i64::MAX).step_by(1 << 61).count(),
                (i64::MAX - 5..=i64::MAX).step_by(2).collect::<Vec<i64>>(),
                (0..u64::MAX).step_by(1 << 62).count(),
                (u64::MAX - 4..=u64::MAX).step_by(2).collect::<Vec<u64>>(),
                b,
                (0..10_000_000).step_by(1_000_000).len(),
                s,
                c,
            )
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        value,
        "[0, 3, 6, 9] [1, 4, 7, 10] 4 [9223372036854775802, 9223372036854775804, \
         9223372036854775806] 4 [18446744073709551611, 18446744073709551613, \
         18446744073709551615] [11, 31, 51] 10 4500000000000 [5, 15, 25]"
    );
    for source in [
        "(0..3).step_by(0).count()",
        "vec![1, 2].iter().step_by(0).count()",
    ] {
        let error = Compiler::new(&Engine::new())
            .eval::<usize>(source)
            .expect_err("a zero step panics");
        assert!(
            error.to_string().contains("assertion failed: step != 0"),
            "{error}"
        );
    }
}

#[test]
fn language_rust_meaning_host_reads_integer_kinds() {
    // A `u64` result is Rust's `u64`, not the `-1` its bits read as.
    let engine = Engine::new();
    assert_eq!(
        Compiler::new(&engine).eval::<u64>("-1_i64 as u64").unwrap(),
        u64::MAX
    );
    assert_eq!(
        Compiler::new(&engine)
            .eval::<u64>("(1_u64 << 63) + 5")
            .unwrap(),
        (1 << 63) + 5
    );
    assert_eq!(
        Compiler::new(&engine)
            .eval::<usize>("vec![1, 2].len()")
            .unwrap(),
        2
    );
    assert_eq!(Compiler::new(&engine).eval::<u8>("200_u8").unwrap(), 200);
    assert_eq!(Compiler::new(&engine).eval::<i32>("-7_i32").unwrap(), -7);
    let ast = Compiler::new(&engine)
        .compile(
            "pub fn big(x: u64) -> u64 { x * 2 } pub fn count(v: Vec<i64>) -> usize { v.len() }",
        )
        .unwrap();
    let mut scope = rawr_runtime::Scope::new();
    assert_eq!(
        engine
            .call_fn::<u64>(&mut scope, &ast, "big", (1_i64 << 62,))
            .unwrap(),
        1 << 63
    );
    assert_eq!(
        engine
            .call_fn::<usize>(
                &mut scope,
                &ast,
                "count",
                (vec![rawr_runtime::Dynamic::from(1_i64)],)
            )
            .unwrap(),
        1
    );
}

#[test]
fn language_rust_meaning_byte_literals() {
    let value = text(
        r#"
        let c = 'd';
        let s = b"hey";
        let t: u8 = b'z';
        let kind = match t { b'a'..=b'y' => "early", b'z' => "last", _ => "other" };
        format!("{} {:?} {} {} {} {} {}", c as u8 - b'a', s, b'\n', b'\x7f', b'\\', t, kind)
        "#,
    );
    assert_eq!(value, "3 [104, 101, 121] 10 127 92 122 last");
}

#[test]
fn language_rust_meaning_collect_into_a_tuple_struct_pattern() {
    let value = text(
        r#"
        struct Histogram([usize; 26]);
        impl FromIterator<char> for Histogram {
            fn from_iter<I: IntoIterator<Item = char>>(iter: I) -> Self {
                let mut counts = [0; 26];
                for c in iter {
                    if c.is_ascii_lowercase() {
                        counts[(c as u8 - b'a') as usize] += 1;
                    }
                }
                Histogram(counts)
            }
        }
        let text = "hello world";
        let Histogram(counts) = text.chars().collect();
        let h: Histogram = text.chars().collect();
        let Histogram(again) = h;
        format!("{} {:?}", counts[11], &again[..5])
        "#,
    );
    assert_eq!(value, "3 [0, 0, 0, 1, 1]");
}

#[test]
fn language_rust_meaning_runtime_errors_point_at_the_script() {
    // Line 4, column 13 is `v[3]` in the script; the lowered program the
    // evaluator runs has other lines and columns.
    let script = "fn main_part() {}\nlet v: Vec<i64> = vec![1, 2, 3];\nlet n = 3;\nlet x = v[n] + 1;\nprintln!(\"{x}\");\n";
    let error = Compiler::new(&Engine::new())
        .run(script)
        .expect_err("the index is out of bounds");
    let position = deepest(error.evaluation().expect("the run fails")).position();
    assert_eq!(
        (position.line(), position.position()),
        (Some(4), Some(9)),
        "{error}"
    );
    let ast = Compiler::new(&Engine::new())
        .compile("pub fn get(v: Vec<i64>) -> i64 {\n    v[5]\n}")
        .unwrap();
    let error = Engine::new()
        .call_fn::<i64>(
            &mut rawr_runtime::Scope::new(),
            &ast,
            "get",
            (rawr_runtime::Array::new(),),
        )
        .expect_err("the index is out of bounds");
    assert_eq!(deepest(&error).position().line(), Some(2), "{error}");
}

fn deepest(error: &rawr_runtime::EvalAltResult) -> &rawr_runtime::EvalAltResult {
    match error {
        rawr_runtime::EvalAltResult::ErrorInFunctionCall(_, _, inner, _) => deepest(inner),
        leaf => leaf,
    }
}

/// `Ci` is equal by absolute value and ordered by descending absolute
/// value, through hand-written impls Rust calls wherever a `Ci` sits.
const HAND_WRITTEN: &str = r#"
    use std::cmp::Ordering;
    use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
    #[derive(Debug, Clone, Copy)]
    struct Ci(i64);
    impl PartialEq for Ci { fn eq(&self, o: &Self) -> bool { self.0.abs() == o.0.abs() } }
    impl Eq for Ci {}
    impl PartialOrd for Ci { fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) } }
    impl Ord for Ci { fn cmp(&self, o: &Self) -> Ordering { o.0.abs().cmp(&self.0.abs()) } }
    impl std::hash::Hash for Ci { fn hash<H: std::hash::Hasher>(&self, h: &mut H) { self.0.abs().hash(h) } }
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
    struct W { a: Ci, b: i64 }
    #[derive(Debug, PartialEq, PartialOrd)]
    enum E { One(Ci), Two }
"#;

#[test]
fn language_rust_meaning_hand_written_eq_and_ord_inside_values() {
    let value = text(&format!(
        r#"{HAND_WRITTEN}
        let mut v = vec![(Ci(1), 'a'), (Ci(-7), 'b'), (Ci(3), 'c')];
        v.sort();
        let mut ws = vec![W {{ a: Ci(1), b: 0 }}, W {{ a: Ci(9), b: 0 }}];
        ws.sort();
        let mut m = BTreeMap::new();
        m.insert(Ci(1), "one"); m.insert(Ci(5), "five"); m.insert(Ci(-1), "minus one");
        let s: BTreeSet<Ci> = vec![Ci(2), Ci(-2), Ci(8)].into_iter().collect();
        let mut h = HashMap::new();
        h.insert(Ci(4), 1); h.insert(Ci(-4), 2);
        let hs: HashSet<Ci> = vec![Ci(2), Ci(-2)].into_iter().collect();
        format!(
            "{{}} {{}} {{}} {{}} {{}} {{}} {{}} {{}} {{}} {{}} {{}} {{}} {{:?}} {{:?}} {{:?}} {{:?}} {{}} {{}} {{}} {{}}",
            (Ci(3), 1) == (Ci(-3), 1),
            (Ci(1), 1) < (Ci(5), 1),
            Some(Ci(3)) == Some(Ci(-3)),
            Some(Ci(1)) < Some(Ci(5)),
            vec![Ci(3)] == vec![Ci(-3)],
            vec![Ci(1)] < vec![Ci(5)],
            W {{ a: Ci(3), b: 1 }} == W {{ a: Ci(-3), b: 1 }},
            W {{ a: Ci(1), b: 1 }} < W {{ a: Ci(5), b: 1 }},
            E::One(Ci(3)) == E::One(Ci(-3)),
            E::One(Ci(1)) < E::One(Ci(5)),
            vec![Ci(3), Ci(4)].contains(&Ci(-4)),
            [Ci(1)] == [Ci(-1)],
            v,
            ws,
            m,
            s,
            h.len(),
            hs.len(),
            h[&Ci(-4)],
            hs.contains(&Ci(-2)),
        )
        "#
    ));
    // rustc 1.9x, debug: the same program's output.
    assert_eq!(
        value,
        "true false true false true false true false true false true true \
         [(Ci(-7), 'b'), (Ci(3), 'c'), (Ci(1), 'a')] \
         [W { a: Ci(9), b: 0 }, W { a: Ci(1), b: 0 }] \
         {Ci(5): \"five\", Ci(1): \"minus one\"} {Ci(8), Ci(-2)} 1 1 2 true"
    );
}

#[test]
fn language_rust_meaning_u64_orders_as_unsigned_everywhere() {
    let value = text(
        r#"
        use std::collections::{BTreeMap, BTreeSet};
        use std::fmt::{Debug, Display};
        #[derive(Debug, PartialEq, PartialOrd)]
        struct W { v: Vec<u64> }
        #[derive(Debug, PartialEq, PartialOrd, Eq, Ord)]
        enum K { A(Option<u64>), B }
        fn bigger<T: PartialOrd>(a: T, b: T) -> bool { a > b }
        fn show<T: Debug>(v: &[T]) -> String { format!("{:?}", v) }
        fn shown(x: impl Display) -> String { x.to_string() }
        let x = -1_i64 as u64;
        let mut m = BTreeMap::new();
        m.insert(x, "max"); m.insert(3_u64, "three"); m.insert(1 << 63, "half");
        let s: BTreeSet<u64> = vec![x, 2, 1 << 63].into_iter().collect();
        let mut v = vec![(x, 'a'), (3, 'b')];
        v.sort();
        let mut ks = vec![K::A(Some(x)), K::A(Some(1)), K::B, K::A(None)];
        ks.sort();
        let total: u64 = vec![1u64 << 62, 1u64 << 62, 1u64 << 62].iter().sum();
        format!(
            "{:?} {:?} {:?} {} {} {} {} {:?} {:?} {:?} {} {} {} {} {}",
            m,
            s,
            s.range(5..).collect::<Vec<_>>(),
            W { v: vec![x] } > W { v: vec![1] },
            (x, 1) > (1, 1),
            Some(x) > Some(1),
            vec![x] > vec![1],
            v,
            ks,
            vec![(1, x), (1, 5)].iter().max(),
            total,
            bigger(x, 1),
            show(&[x, 1]),
            shown(x),
            bigger(Some(x), Some(1)),
        )
        "#,
    );
    assert_eq!(
        value,
        "{3: \"three\", 9223372036854775808: \"half\", 18446744073709551615: \"max\"} \
         {2, 9223372036854775808, 18446744073709551615} \
         [9223372036854775808, 18446744073709551615] true true true true \
         [(3, 'b'), (18446744073709551615, 'a')] \
         [A(None), A(Some(1)), A(Some(18446744073709551615)), B] \
         Some((1, 18446744073709551615)) 13835058055282163712 true \
         [18446744073709551615, 1] 18446744073709551615 true"
    );
    // A narrower kind's sum overflows as debug Rust's does.
    let error = Compiler::new(&Engine::new())
        .eval::<u8>("vec![200_u8, 100].iter().sum::<u8>()")
        .expect_err("200 + 100 overflows a u8");
    assert!(
        error.to_string().contains("attempt to add with overflow"),
        "{error}"
    );
}

#[test]
fn language_rust_meaning_rc_clone_shares_its_value() {
    // `Rc::clone` is another handle to one value: a change through either
    // shows through both, where the value's own `clone` would copy it.
    let value = text(
        r#"
        use std::cell::RefCell;
        use std::rc::Rc;
        #[derive(Clone)]
        struct Node { val: Rc<RefCell<i64>> }
        let a = Rc::new(RefCell::new(1));
        let b = a.clone();
        *b.borrow_mut() += 1;
        let shared = Rc::new(RefCell::new(vec![1]));
        let h2 = Rc::clone(&shared);
        h2.borrow_mut().push(2);
        let c = RefCell::new(5);
        let d = c.clone();
        *d.borrow_mut() = 6;
        let r = &a;
        let e = r.clone();
        *e.borrow_mut() += 10;
        let n1 = Node { val: Rc::new(RefCell::new(1)) };
        let n2 = n1.clone();
        *n2.val.borrow_mut() = 9;
        format!("{} {:?} {} {} {}", a.borrow(), shared.borrow(), c.borrow(), d.borrow(), n1.val.borrow())
        "#,
    );
    assert_eq!(value, "12 [1, 2] 5 6 9");
}

#[test]
fn language_rust_meaning_moved_parts_are_not_observable() {
    // Each of these reads a value Rust moved out, which rustc rejects; a
    // copy would let the old value show.
    let cases = [
        (
            r#"let a = vec![String::from("x")]; let b = a[0]; b.len()"#,
            "cannot move out of index",
        ),
        (
            r#"struct S { v: Vec<i64> } fn f(p: &S) -> usize { let x = p.v; x.len() } f(&S { v: vec![1] })"#,
            "behind a shared reference",
        ),
        (
            r#"struct S { v: Vec<i64> } let s = S { v: vec![1] }; let S { v } = s; s.v.len() + v.len()"#,
            "moved value 's.v'",
        ),
        (
            r#"let t = (String::from("a"), 1); let (x, _) = t; t.0.len() + x.len()"#,
            "moved value 't.0'",
        ),
        (
            r#"let v = vec![String::from("a")]; for s in v { } v.len()"#,
            "moved value 'v'",
        ),
    ];
    for (source, message) in cases {
        let error = Compiler::new(&Engine::new())
            .eval::<usize>(source)
            .expect_err("rustc rejects this program");
        assert!(error.to_string().contains(message), "{source}: {error}");
    }
    // What Rust accepts still runs: a Copy part, a borrow, a clone.
    let value = text(
        r#"
        let t = (String::from("a"), 1);
        let (x, _) = t;
        let a = vec![String::from("x")];
        let b = a[0].clone();
        let c = &a[0];
        let v = vec![String::from("y")];
        for s in &v { }
        format!("{} {} {} {} {} {}", x, t.1, b, c, a[0].len(), v.len())
        "#,
    );
    assert_eq!(value, "a 1 x x 1 1");
}

#[test]
fn language_rust_meaning_option_as_deref_borrows_through_deref() {
    // `Option<String>::as_deref` is an `Option<&str>`, as fount's picker
    // compares it with `Some(name.as_str())`.
    let value = text(
        r#"
        let loaded: Option<String> = Some(String::from("Inter"));
        let none: Option<String> = None;
        let name = String::from("Inter");
        let boxed: Option<Box<i64>> = Some(Box::new(7));
        format!(
            "{} {} {:?} {:?}",
            loaded.as_deref() == Some(name.as_str()),
            none.as_deref() == Some("Inter"),
            loaded.as_deref(),
            boxed.as_deref(),
        )
        "#,
    );
    assert_eq!(value, "true false Some(\"Inter\") Some(7)");
}

#[test]
fn a_block_whose_last_statement_ends_in_a_semicolon_is_unit() {
    // Native code calling a unit function gets `()`, whatever value the
    // body's last statement leaves (#2316).
    let engine = Engine::new();
    let ast = Compiler::new(&engine)
        .compile(
            r#"
            use std::collections::HashMap;
            fn main() {
                let mut players = HashMap::new();
                players.insert("al", 1);
                players.insert("bo", 2);
            }
            fn tail_block(c: bool) {
                if c { 1; } else { 2; }
            }
            fn count() -> i64 {
                let n = { 1; 2 };
                let unit = { n; };
                if unit == () { n } else { 0 }
            }
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let mut scope = rawr_runtime::Scope::new();
    engine
        .call_fn::<()>(&mut scope, &ast, "main", ())
        .unwrap_or_else(|error| panic!("{error}"));
    engine
        .call_fn::<()>(&mut scope, &ast, "tail_block", (true,))
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        engine
            .call_fn::<i64>(&mut scope, &ast, "count", ())
            .unwrap_or_else(|error| panic!("{error}")),
        2
    );
}

/// A parameter bounded by `IntoIterator` takes any value whose type
/// implements it, as rustc's does: an `Option` and a `Result` by std's
/// impls for them, each its payload if it holds one, where `chain`, `zip`,
/// `extend` and a function's `impl IntoIterator` take them.
#[test]
fn language_rust_meaning_into_iterator_takes_options_and_results() {
    let value = text(
        r#"
        fn total(items: impl IntoIterator<Item = i64>) -> i64 {
            let mut sum = 0;
            for item in items {
                sum += item;
            }
            sum
        }
        let some: Option<i64> = Some(2);
        let none: Option<i64> = None;
        let ok: Result<i64, String> = Ok(5);
        let err: Result<i64, String> = Err("no".to_string());
        let chained: Vec<i64> = vec![1]
            .into_iter()
            .chain(some)
            .chain(none)
            .chain(ok.clone())
            .chain(err.clone())
            .collect();
        let zipped: Vec<(i64, i64)> = vec![10, 20].into_iter().zip(Some(3)).collect();
        let zipped_ok: Vec<(i64, i64)> = vec![10].into_iter().zip(ok.clone()).collect();
        let mut extended = vec![0];
        extended.extend(Some(4));
        extended.extend(ok.clone());
        extended.extend(err);
        format!(
            "{:?} {:?} {:?} {} {} {:?}",
            chained,
            zipped,
            zipped_ok,
            total(Some(7)),
            total(ok),
            extended
        )
        "#,
    );
    assert_eq!(value, "[1, 2, 5] [(10, 3)] [(10, 5)] 7 5 [0, 4, 5]");
}

/// `str::split` of a char predicate splits where the predicate holds, as
/// rustc's `Pattern` impl for `FnMut(char) -> bool` does, as iced_widget's
/// combo_box splits its query with `|c: char| !c.is_ascii_alphanumeric()`;
/// a closure without its parameter's type takes `char`, and one in a
/// function's body, a function item there, is a predicate too.
#[test]
fn language_rust_meaning_str_split_takes_a_char_predicate() {
    let value = text(
        r#"
        fn words(query: &str) -> Vec<String> {
            query
                .to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .map(String::from)
                .collect()
        }
        let query = words("Red apple-pie");
        let digits: Vec<&str> = "a1b22c".split(|c| c == '1' || c == '2').collect();
        format!("{:?} {:?}", query, digits)
    "#,
    );
    assert_eq!(
        value,
        "[\"red\", \"apple\", \"pie\"] [\"a\", \"b\", \"\", \"c\"]"
    );
}

/// A trait impl's `&mut self` method passes its `self`, a `&mut`
/// reference, to an inherent method of the same name by its type's path,
/// as rustc reborrows it, as iced_widget's `impl operation::Scrollable for
/// State` calls `State::snap_to(self, ..)`.
#[test]
fn language_rust_meaning_a_mut_self_passes_itself_to_a_path_call() {
    let value = text(
        r#"
        struct State {
            offset: i64,
        }
        impl State {
            fn snap_to(&mut self, by: i64) {
                self.offset += by;
            }
        }
        trait Scrollable {
            fn snap_to(&mut self, by: i64);
        }
        impl Scrollable for State {
            fn snap_to(&mut self, by: i64) {
                State::snap_to(self, by);
                State::snap_to(self, 1);
            }
        }
        let mut state = State { offset: 1 };
        Scrollable::snap_to(&mut state, 2);
        format!("{}", state.offset)
    "#,
    );
    assert_eq!(value, "4");
}

/// A float's `signum` is Rust's: `1.0` for a positive number and `+0.0`,
/// `-1.0` for a negative one and `-0.0`, at `f32` and `f64`, as
/// iced_widget's scrollable reads `(stop - offset).signum()`.
#[test]
fn language_rust_meaning_a_float_signum_is_rusts() {
    let value = text(
        r#"
        let narrow: f32 = -2.5;
        let wide: f64 = 3.0;
        let zero: f32 = 0.0;
        let negative_zero: f64 = -0.0;
        format!(
            "{} {} {} {}",
            narrow.signum(),
            wide.signum(),
            zero.signum(),
            negative_zero.signum()
        )
    "#,
    );
    assert_eq!(value, "-1 1 1 -1");
}

/// A qualified type path names its trait by a path as well as by its name,
/// as `<Flags as core::ops::BitOr>::Output`, which rustc reads as std's
/// `BitOr`'s `Output` of the type's impl.
#[test]
fn language_rust_meaning_a_qualified_type_path_names_its_trait_by_a_path() {
    let value = text(
        r#"
        #[derive(Clone, Copy, Debug)]
        struct Flags(u32);
        impl core::ops::BitOr for Flags {
            type Output = Flags;
            fn bitor(self, other: Flags) -> Flags {
                Flags(self.0 | other.0)
            }
        }
        let joined: <Flags as core::ops::BitOr>::Output = Flags(1) | Flags(2);
        let more: <Flags as std::ops::BitOr>::Output = joined | Flags(4);
        format!("{:?} {:?}", joined, more)
    "#,
    );
    assert_eq!(value, "Flags(3) Flags(7)");
}

/// A type alias at a lifetime is its target at the lifetime its use
/// writes, as `Key<'a>` of `type Key<'a> = &'a str` is `&'a str`, so a
/// trait impl's output that borrows at the impl's `'a` through it keeps
/// that lifetime, as log's `impl<'a> KVs<'a> for ()` writes `Option<&'a
/// [(Key<'a>, Value<'a>)]>`.
#[test]
fn language_rust_meaning_an_alias_at_a_lifetime_is_its_target_at_the_written_one() {
    let value = text(
        r#"
        type Key<'a> = &'a str;
        type Value<'a> = &'a str;
        trait Pairs<'a> {
            fn into_pairs(self) -> Option<&'a [(Key<'a>, Value<'a>)]>;
        }
        impl<'a> Pairs<'a> for &'a [(Key<'a>, Value<'a>)] {
            fn into_pairs(self) -> Option<&'a [(Key<'a>, Value<'a>)]> {
                Some(self)
            }
        }
        impl<'a> Pairs<'a> for () {
            fn into_pairs(self) -> Option<&'a [(Key<'a>, Value<'a>)]> {
                None
            }
        }
        fn sized<'a, P: Pairs<'a>>(given: P) -> usize {
            given.into_pairs().map_or(0, |all| all.len())
        }
        let list = [("a", "1"), ("b", "2")];
        format!("{} {}", sized(()), sized(&list[..]))
    "#,
    );
    assert_eq!(value, "0 2");
}
