//! Rust-shaped core language in checked Rawr functions: each snippet
//! type-checks as Rust would and evaluates to the Rust result.

use crate::Compiler;
use rawr_runtime::Engine;

fn run(source: &str) -> i64 {
    Compiler::new(&Engine::new())
        .eval::<i64>(source)
        .unwrap_or_else(|error| panic!("{error}"))
}

fn rejected(source: &str) -> String {
    match Compiler::new(&Engine::new()).eval::<i64>(source) {
        Ok(value) => panic!("Rust rejects this program, but it evaluated to {value}: {source}"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn language_comparison_and_logic() {
    let value = run(r#"
        pub fn run(n: i64) -> i64 {
            let a = n > 2 && n < 10;
            let b = n >= 3 || !(n <= 4);
            let c = n != 2;
            if a && b && c { 1 } else { 0 }
        }
        run(5)
    "#);
    assert_eq!(value, 1);
    rejected("pub fn run(n: i64) -> bool { n > 2.0 } run(1)");
    rejected("pub fn run(n: i64) -> bool { 1 < n < 3 } run(1)");
}

#[test]
fn language_integer_arithmetic() {
    let value = run(r#"
        pub fn run(n: i64) -> i64 {
            let mut x = n * 3 / 2 % 5 - -n;
            x *= 4;
            x /= 3;
            x %= 7;
            x
        }
        run(7)
    "#);
    assert_eq!(value, 7 * 4 / 3 % 7);
    rejected("pub fn run(n: i64) -> i64 { n * 2.0 } run(1)");
    let float = Compiler::new(&Engine::new())
        .eval::<f64>("pub fn run(x: f64) -> f64 { x * 3.0 / 2.0 % 4.0 - -x } run(5.0)")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(float, 5.0 * 3.0 / 2.0 % 4.0 + 5.0);
}

#[test]
fn language_private_free_functions_are_typed() {
    let value = run(r#"
        fn double(n: i64) -> i64 { n * 2 }
        fn seven() -> i64 { 7 }
        pub fn run() -> i64 { double(seven()) + 1 }
        run()
    "#);
    assert_eq!(value, 15);
    rejected(
        r#"
        fn name(n: i64) -> String { "x" }
        pub fn run() -> i64 { name(1) }
        run()
    "#,
    );
}

struct UiElement;
struct UiText;
struct UiButton;

/// An iced-shaped facade: `Text` and `Button<M>` project to `Element<M>`.
fn ui_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_def, type_ref};
    let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .type_::<UiElement>("Element", &["Message"], &[])
        .unwrap();
    builder.type_::<UiText>("Text", &[], &[]).unwrap();
    builder
        .type_::<UiButton>("Button", &["Message"], &[])
        .unwrap();
    builder
        .project_with("Text", "Element", &[type_def::Argument::fresh()])
        .unwrap();
    builder.project("Button", "Element", &["Message"]).unwrap();
    let message = || type_ref::Type::parameter("Message").unwrap();
    let button = || type_ref::Type::applied("Button", [message()]).unwrap();
    let mut text = signature::Builder::new();
    text.output(type_ref::Type::registered("Text").unwrap());
    builder
        .item(item::Definition::function("text", text.finish()).unwrap())
        .unwrap();
    let mut new = signature::Builder::new();
    new.type_parameter("Message", &[]).unwrap();
    new.output(button());
    builder
        .item(item::Definition::function("button", new.finish()).unwrap())
        .unwrap();
    let mut on_press = signature::Builder::new();
    on_press.type_parameter("Message", &[]).unwrap();
    on_press.parameter(message()).output(button());
    builder
        .item(
            item::Definition::method(
                "Button::on_press",
                rawr_runtime::receiver::Mode::Owned,
                on_press.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn language_if_else_widget_arms_meet_at_element() {
    let mut engine = Engine::new();
    engine.register_host_facade(ui_facade()).unwrap();
    Compiler::new(&engine)
        .compile_executable(
            r#"
use ui::{Element, button, text};
#[derive(Clone)]
enum Message { Go }
pub fn same(flag: bool) -> Element<'static, Message> {
    let b = if flag { button() } else { button().on_press(Message::Go) };
    b
}
pub fn mixed(flag: bool) -> Element<'static, Message> {
    let e: Element<'_, _> = if flag { text() } else { button().on_press(Message::Go) };
    e
}
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
}

struct UiShell;

/// iced's `Shell<'_, Message>` names a lifetime and then its one type
/// parameter, which counts as one type argument, as rustc counts it
/// (#566).
#[test]
fn language_a_lifetime_then_a_type_argument_count_as_one_type_argument() {
    let mut builder = rawr_runtime::host::facade::Builder::new(
        "iced",
        rawr_runtime::host::facade::Abi::new(1).unwrap(),
    )
    .unwrap();
    builder.module("advanced").unwrap();
    builder
        .type_::<UiShell>("advanced::Shell", &["Message"], &[])
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    Compiler::new(&engine)
        .compile_executable(
            r#"
use iced::advanced::Shell;
enum Message { Go }
pub fn publish(shell: &mut Shell<'_, Message>) {}
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
}

struct UiPath;
struct UiPathBuilder;

/// iced's `canvas::Path::new(f: impl FnOnce(&mut Builder))` lends its
/// closure a `&mut Builder`, which the closure's parameter takes as the
/// facade declares it: once, not `&mut &mut Builder` (#583).
#[cfg(feature = "rust-import")]
#[test]
fn language_a_closure_takes_the_mut_borrow_iced_path_new_lends() {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("iced", facade::Abi::new(1).unwrap()).unwrap();
    builder.module("widget").unwrap();
    builder.module("widget::canvas").unwrap();
    builder.module("widget::canvas::path").unwrap();
    builder
        .type_::<UiPath>("widget::canvas::Path", &[], &[])
        .unwrap();
    builder
        .type_::<UiPathBuilder>("widget::canvas::path::Builder", &[], &[])
        .unwrap();
    let path_builder = || type_ref::Type::registered("widget::canvas::path::Builder").unwrap();
    let mut new = signature::Builder::new();
    new.crossing();
    new.parameter(type_ref::Type::callable(
        type_ref::Type::reference(true, path_builder()),
        type_ref::Type::unit(),
    ))
    .output(type_ref::Type::registered("widget::canvas::Path").unwrap());
    builder
        .item(
            item::Definition::associated_function("widget::canvas::Path::new", new.finish())
                .unwrap(),
        )
        .unwrap();
    let mut line_to = signature::Builder::new();
    line_to
        .parameter(type_ref::Type::builtin(type_ref::Builtin::I64))
        .output(type_ref::Type::unit());
    builder
        .item(
            item::Definition::method(
                "widget::canvas::path::Builder::line_to",
                rawr_runtime::receiver::Mode::Mutable,
                line_to.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    Compiler::new(&engine)
        .compile_executable(
            r#"
use iced::widget::canvas::Path;
pub fn traced() -> Path {
    Path::new(|p| {
        p.line_to(1);
        p.line_to(2);
    })
}
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
}

#[test]
fn language_loops() {
    let value = run(r#"
        pub fn run(n: i64) -> i64 {
            let mut total = 0;
            for i in 0..n {
                if i % 2 == 0 {
                    continue;
                }
                total += i;
            }
            for _ in 1..=2 { total += 100; }
            let mut k = 0;
            while k < 3 { k += 1; }
            loop {
                k += 1;
                if k >= 10 { break; }
            }
            total + k
        }
        run(6)
    "#);
    assert_eq!(value, (1 + 3 + 5) + 200 + 10);
    rejected("pub fn run() -> i64 { break; 1 } run()");
}

#[test]
fn language_an_array_of_functions_of_one_signature_holds_fn_pointers() {
    // rustlings' quiz2: each function item has its own type, and the array
    // coerces them to their `fn` pointer.
    let value = run(r#"
        fn double(n: i64) -> i64 { n * 2 }
        fn square(n: i64) -> i64 { n * n }
        pub fn run() -> i64 {
            let mut total = 0;
            for f in [double, square] {
                total += f(5);
            }
            let fs = [square, double, square];
            total + fs[2](3)
        }
        run()
    "#);
    assert_eq!(value, 10 + 25 + 9);
}

#[test]
fn language_for_over_an_option_or_a_result_walks_the_value_it_holds() {
    // std's `IntoIterator` for `Option`, `Result` and references to them
    // (rustlings' clippy2).
    let value = run(r#"
        pub fn run() -> i64 {
            let some: Option<i64> = Some(12);
            let none: Option<i64> = None;
            let mut total = 0;
            for x in some { total += x; }
            for x in none { total += x * 1000; }
            for x in &some { total += *x * 10; }
            for x in some.iter() { total += *x * 100; }
            let ok: Result<i64, String> = Ok(3);
            let err: Result<i64, String> = Err(String::from("no"));
            for x in &ok { total += *x; }
            for x in err.iter() { total += *x * 1000; }
            for x in ok { total += x; }
            total + some.into_iter().map(|x| x * 2).sum::<i64>()
        }
        run()
    "#);
    assert_eq!(value, 12 + 120 + 1200 + 3 + 3 + 24);
}

#[test]
fn language_integer_match() {
    let value = run(r#"
        pub fn classify(n: i64) -> i64 {
            match n {
                0 => 10,
                1 | 2 => 20,
                3..=5 => 30,
                -9..-1 => 40,
                m if m > 100 => m,
                _ => 50,
            }
        }
        pub fn run() -> i64 {
            classify(0) + classify(2) + classify(4) + classify(-3) + classify(101) + classify(7)
        }
        run()
    "#);
    assert_eq!(value, 10 + 20 + 30 + 40 + 101 + 50);
    rejected("pub fn run(n: i64) -> i64 { match n { 0 => 1, 1 => 2 } } run(0)");
}

#[test]
fn language_match_self_in_enum_impl() {
    let value = run(r#"
        enum Section { First, Second }
        impl Section {
            fn number(&self) -> i64 { match self { Section::First => 1, Section::Second => 2 } }
            fn deref(&self) -> i64 { match *self { Section::First => 3, Section::Second => 4 } }
        }
        pub fn run() -> i64 { let s = Section::Second; s.number() * 10 + s.deref() }
        run()
    "#);
    assert_eq!(value, 24);
}

#[test]
fn language_self_in_a_fn_local_impl_body() {
    let value = run(r#"
        struct App { base: i64 }
        impl App {
            fn run(&self) -> i64 {
                struct Point { x: i64 }
                impl Point {
                    fn new(x: i64) -> Self { let point: Self = Self { x }; point }
                    fn double(&self) -> Self { let next: Self = Self::new(self.x * 2); next }
                }
                Point::new(self.base).double().x
            }
        }
        pub fn run() -> i64 {
            struct Pair { a: i64 }
            impl Pair {
                fn new(a: i64) -> Self { let pair: Self = Self { a }; pair }
                fn sum(&self) -> Self { let all: Vec<Self> = vec![Self::new(self.a + 1)]; all[0].clone() }
            }
            impl Clone for Pair { fn clone(&self) -> Self { Self { a: self.a } } }
            App { base: 2 }.run() * 10 + Pair::new(5).sum().a
        }
        run()
    "#);
    assert_eq!(value, 46);
}

#[test]
fn language_string_building() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            pub fn run(n: i64) -> String {
                let unit = "px".to_string();
                let mut s = format!("{}{unit} of {total}, {{{0}}}", n, total = n * 2);
                s.push_str(" and ");
                s.push('!');
                let tail = String::new() + "x" + &unit;
                let len = s.len();
                s + &tail + &format!("{}", len) + &n.to_string().to_uppercase()
            }
            run(5)
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let s = format!("{}{unit} of {total}, {{{0}}}", 5, unit = "px", total = 10) + " and !";
    assert_eq!(value, format!("{s}xpx{}5", s.len()));
    rejected(r#"pub fn run() -> i64 { let s = format!("{}", 1, 2); 0 } run()"#);
}

#[test]
fn language_print_macros_format_like_format() {
    use std::sync::{Arc, Mutex};
    let written = Arc::new(Mutex::new(Vec::<(rawr_runtime::Output, String)>::new()));
    let mut engine = Engine::new();
    let log = written.clone();
    engine.on_output(move |output, text| log.lock().unwrap().push((output, text.to_owned())));
    Compiler::new(&engine)
        .eval::<()>(
            r#"
            fn main() {
                let n = 7;
                print!("{n:>3}|");
                println!("{}{unit}", n * 2, unit = "px");
                println!();
                eprint!("{:?}", Some("x"));
                eprintln!("{{{}}}", 1.5);
            }
            main()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let (out, err) = (rawr_runtime::Output::Stdout, rawr_runtime::Output::Stderr);
    assert_eq!(
        *written.lock().unwrap(),
        [
            (out, "  7|".to_owned()),
            (out, "14px\n".to_owned()),
            (out, "\n".to_owned()),
            (err, "Some(\"x\")".to_owned()),
            (err, "{1.5}\n".to_owned()),
        ]
    );
    // Rust's text for floats: `{}` drops a zero fraction, `{:?}` keeps it.
    let floats = Compiler::new(&Engine::new())
        .eval::<String>(r#"format!("{} {} {:?} {:?} {} {:?}", 27.0, 27.5, 27.0, 27.5, 27, "s")"#)
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        floats,
        format!("{} {} {:?} {:?} {} {:?}", 27.0, 27.5, 27.0, 27.5, 27, "s")
    );
    rejected(r#"pub fn run() -> i64 { println!("{}", 1, 2); 0 } run()"#);
    rejected(r#"pub fn run() -> i64 { print!("{}"); 0 } run()"#);
    rejected(r#"pub fn run() -> i64 { eprintln!("{:x}", "x"); 0 } run()"#);
}

#[test]
fn language_dbg_writes_the_value_where_it_is_and_returns_it() {
    use std::sync::{Arc, Mutex};
    let written = Arc::new(Mutex::new(Vec::<(rawr_runtime::Output, String)>::new()));
    let mut engine = Engine::new();
    let log = written.clone();
    engine.on_output(move |output, text| log.lock().unwrap().push((output, text.to_owned())));
    let value = Compiler::new(&engine)
        .eval::<i64>(
            r#"
            #[derive(Debug)]
            struct Tick { n: i64 }
            fn main() -> i64 {
                let a = 2;
                let doubled = dbg!(a * 2);
                dbg!(Tick { n: doubled });
                dbg!();
                dbg!(Some("x"),).map_or(0, |s| s.len() as i64) + doubled
            }
            main()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(value, 5);
    let written = written.lock().unwrap();
    assert!(written
        .iter()
        .all(|(output, _)| *output == rawr_runtime::Output::Stderr));
    // Each line starts with where the macro is: `[file:line:column]`.
    let texts = written
        .iter()
        .map(|(_, text)| {
            assert!(text.starts_with('['), "{text}");
            &text[text.find(']').unwrap() + 1..]
        })
        .collect::<Vec<_>>();
    assert_eq!(
        texts,
        [
            " a * 2 = 4\n",
            " Tick { n: doubled } = Tick {\n    n: 4,\n}\n",
            "\n",
            " Some(\"x\") = Some(\n    \"x\",\n)\n",
        ]
    );
    rejected(r#"pub fn run() -> i64 { print!(); 0 } run()"#);
    rejected(r#"pub fn run() -> i64 { let x: i64 = println!("a"); x } run()"#);
}

#[test]
fn language_constants() {
    let value = run(r#"
        pub const GAP: i64 = 4 * 2;
        const LIMIT: i64 = GAP + 1;
        pub fn run(n: i64) -> i64 { if n < LIMIT { GAP } else { 0 } }
        run(3)
    "#);
    assert_eq!(value, 8);
    rejected(r#"pub const NAME: i64 = "x"; pub fn run() -> i64 { NAME } run()"#);
}

#[test]
fn language_format_specs() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            pub fn run(n: i64) -> String {
                let s = "abc";
                format!("{:02}|{:05}|{:+04}|{:>4}|{:<4}|{:^5}|{:*^6}|{:.2}|{s:>6.1}|{:+}|{:05}|{:3}|{:x<3}", n, -n, n, n, n, n, s, s, n, s, 'c', true)
            }
            run(7)
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let (n, s) = (7, "abc");
    assert_eq!(
        value,
        format!(
            "{:02}|{:05}|{:+04}|{:>4}|{:<4}|{:^5}|{:*^6}|{:.2}|{s:>6.1}|{:+}|{:05}|{:3}|{:x<3}",
            n, -n, n, n, n, n, s, s, n, s, 'c', true
        )
    );
    rejected(r#"pub fn run() -> i64 { let s = format!("{:e}", "x"); 0 } run()"#);
}

#[test]
fn language_break_values_and_labels() {
    let value = run(r#"
        pub fn run() -> i64 {
            let mut i = 0;
            let doubled = loop {
                i += 1;
                if i == 3 { break i * 2; }
            };
            let mut t = 0;
            'outer: for a in 0..5 {
                let mut b = 0;
                while b < 5 {
                    b += 1;
                    if b == 3 { continue 'outer; }
                    if a == 3 { break 'outer; }
                    t += 1;
                }
            }
            let found = 'search: loop {
                for k in 1..10 {
                    if k * k > 30 { break 'search k; }
                }
                break 0;
            };
            doubled * 1000 + t * 10 + found
        }
        run()
    "#);
    let found = (1..10).find(|k| k * k > 30).unwrap_or(0);
    assert_eq!(value, 6 * 1000 + 3 * 2 * 10 + found);
    rejected("pub fn run() -> i64 { let mut i = 0; while i < 3 { i += 1; break 5; } i } run()");
    rejected("pub fn run() -> i64 { loop { break 'nowhere; } 1 } run()");
    // rustc's E0590: an unlabeled jump in a `while` condition.
    for source in [
        "pub fn run() -> i64 { let mut n = 0; loop { while { n += 1; if n > 2 { break; } true } {} \
         break; } n } run()",
        "pub fn run() -> i64 { let mut n = 0; while continue { n += 1; } n } run()",
    ] {
        let error = rejected(source);
        assert!(
            error.contains("`break` or `continue` with no label in the condition of a `while` loop"),
            "{error}"
        );
    }
    rejected("pub fn run() -> i64 { loop { if true { break 1; } break true; } } run()");
}

#[test]
fn language_wildcard_arm_with_guard() {
    let value = run(r#"
        enum Mode { Plain, Strong, Soft }
        fn score(mode: Mode, mains: bool) -> i64 {
            match mode {
                Mode::Plain => 1,
                _ if !mains => 2,
                Mode::Strong => 3,
                _ => 4,
            }
        }
        pub fn run() -> i64 {
            score(Mode::Plain, false) * 1000 + score(Mode::Strong, false) * 100
                + score(Mode::Strong, true) * 10 + score(Mode::Soft, true)
        }
        run()
    "#);
    assert_eq!(value, 1234);
    rejected(
        r#"
        enum Mode { Plain, Strong }
        pub fn run() -> i64 { let m = Mode::Plain; match m { Mode::Plain => 1, _ if true => 2 } }
        run()
    "#,
    );
}

#[test]
fn language_local_shadows_function() {
    let value = run(r#"
        fn lamp() -> i64 { 1 }
        const GAP: i64 = 10;
        pub fn run() -> i64 {
            let x = lamp();
            let lamp = 5;
            let GAP = 7;
            lamp * 100 + GAP * 10 + x
        }
        run()
    "#);
    assert_eq!(value, 571);
    rejected("fn lamp() -> i64 { 1 } pub fn run() -> i64 { let lamp = 5; lamp() } run()");
}

#[test]
fn language_struct_update_syntax() {
    let value = run(r#"
        struct Style { width: i64, height: i64, depth: i64 }
        fn base() -> Style { Style { width: 1, height: 2, depth: 3 } }
        pub fn run() -> i64 {
            let height = 20;
            let s = Style { depth: 30, height, ..base() };
            let t = Style { width: 400, ..s };
            t.width * 1000 + t.height * 10 + t.depth
        }
        run()
    "#);
    assert_eq!(value, 400 * 1000 + 20 * 10 + 30);
    rejected(
        r#"
        struct Style { width: i64, height: i64 }
        struct Other { width: i64, height: i64 }
        pub fn run() -> i64 { let o = Other { width: 1, height: 2 }; let s = Style { width: 3, ..o }; s.width }
        run()
    "#,
    );
    rejected("struct P { x: i64, y: i64 } pub fn run() -> i64 { let p = P { x: 1 }; p.x } run()");
}

#[test]
fn language_str_parameters() {
    let value = run(r#"
        fn width(label: &str) -> i64 { label.len() as i64 }
        fn pick(label: &'static str) -> &'static str { label }
        pub fn run() -> i64 {
            let owned = String::from("four");
            let s: &str = "ab";
            width("abc") * 100 + width(&owned) * 10 + width(pick(s)) + width(owned.as_str()) * 1000
        }
        run()
    "#);
    assert_eq!(value, 3 * 100 + 4 * 10 + 2 + 4 * 1000);
    rejected("fn width(label: &str) -> i64 { label.len() as i64 } pub fn run() -> i64 { width(5) } run()");
}

#[test]
fn language_owned_self_receivers() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        struct Counter { n: i64 }
        impl Counter {
            fn bump(mut self) -> Counter { self.n += 1; self }
            fn take(self) -> i64 { self.n }
        }
        pub fn run() -> i64 {
            let c = Counter { n: 1 };
            let d = c.bump().bump();
            d.take() * 10 + c.n
        }
        run()
    "#);
    assert_eq!(value, 31);
    rejected("struct C { n: i64 } impl C { fn set(self) { self.n = 2; } } pub fn run() -> i64 { 0 } run()");
}

#[test]
fn language_closures_and_function_values() {
    let value = run(r#"
        fn add(a: i64, b: i64) -> i64 { a + b }
        fn twice(n: i64) -> i64 { n * 2 }
        pub fn run(flag: bool) -> i64 {
            let k = 10;
            let plus = |a: i64, b: i64| a + b + k;
            let mut count = 0;
            let mut bump = || count += 1;
            bump();
            bump();
            let mut base = 1;
            let frozen = move |x| x + base;
            base = 100;
            let f: fn(i64, i64) -> i64 = add;
            let pick = if flag { twice } else { |n: i64| n + 1 };
            let block = |n: i64| -> i64 { let m = n * 3; m + 1 };
            plus(1, 2) * 1000 + f(3, 4) * 100 + count * 10 + frozen(0) + pick(base) + block(1)
        }
        run(true)
    "#);
    let k = 10;
    let plus = |a: i64, b: i64| a + b + k;
    let frozen = move |x: i64| x + 1;
    assert_eq!(
        value,
        plus(1, 2) * 1000 + 7 * 100 + 2 * 10 + frozen(0) + 200 + 4
    );
    rejected("pub fn run() -> i64 { let f = |a: i64| a; f(1, 2) } run()");
    rejected("pub fn run() -> i64 { let f = |a: i64| a; f(true) } run()");
}

#[test]
fn language_closures_in_variables_are_values() {
    // A closure in a local is a value: passed to a function or an adaptor,
    // copied to another local, and called from inside another closure.
    let value = run(r#"
        struct Db(i64);
        impl From<i64> for Db {
            fn from(r: i64) -> Db { Db(r * 2) }
        }
        fn apply(f: impl Fn(i64) -> i64, x: i64) -> i64 { f(x) }
        pub fn run() -> i64 {
            let sq = |x: i64| x * x;
            let g = sq;
            let loud = |r: i64| Db::from(r);
            let v: Vec<i64> = vec![1, 2, 3].into_iter().map(sq).collect();
            let w: Vec<i64> = v.iter().map(|x| loud(*x).0).collect();
            apply(sq, 4) + g(5) * 100 + w[2] * 10000
        }
        run()
    "#);
    assert_eq!(value, 16 + 25 * 100 + 18 * 10000);
}

#[test]
fn language_a_boxed_or_borrowed_function_fills_an_fn_bound() {
    // std's `impl Fn for Box<F>` and `impl Fn for &F`: a `Box<dyn Fn>`, a
    // `&dyn Fn` and a `&Box<dyn Fn>` each fill `impl Fn` and `F: Fn`
    // parameters, and the box is still the caller's to call after a
    // borrowed use.
    let value = run(r#"
        fn apply(f: impl Fn(i64) -> i64, x: i64) -> i64 { f(x) }
        fn twice<F: Fn(i64) -> i64>(f: F, x: i64) -> i64 { f(f(x)) }
        pub fn run() -> i64 {
            let step = 3;
            let boxed: Box<dyn Fn(i64) -> i64> = if step > 1 {
                Box::new(move |x| x + step)
            } else {
                Box::new(|x| x)
            };
            let borrowed: &dyn Fn(i64) -> i64 = &|x| x * 2;
            let first = apply(&boxed, 1) + twice(borrowed, 1) * 10;
            first + boxed(0) * 100 + apply(boxed, 10) * 1000
        }
        run()
    "#);
    assert_eq!(value, 4 + 40 + 300 + 13000);
}

#[test]
fn language_a_counted_function_does_not_fill_an_fn_bound() {
    // std has no `impl Fn for Rc<F>`: rustc's E0277 says the `Rc` is no
    // closure, and rawr rejects it too.
    let message = rejected(
        "use std::rc::Rc;
         fn apply(f: impl Fn(i64) -> i64) -> i64 { f(1) }
         pub fn run() -> i64 { let shared: Rc<dyn Fn(i64) -> i64> = Rc::new(|x| x); apply(shared) }
         run()",
    );
    assert!(message.contains("Rc<dyn Fn(i64) -> i64>"), "{message}");
}

#[test]
fn language_a_blocks_tail_closure_takes_the_parameter_types_its_place_gives() {
    // The closure a block gives where a function takes `impl FnMut(Key)`
    // has a `Key` parameter, which the `match` reads at once, after the
    // block's own statements made calls of their own (#1450).
    let value = run(r#"
        enum Key { Char(i64), Enter }
        fn feed(f: impl Fn(Key) -> i64) -> i64 { f(Key::Char(2)) * 10 + f(Key::Enter) }
        pub fn run() -> i64 {
            feed({
                let scale = i64::max(1, 3);
                move |key| match key {
                    Key::Char(n) => n * scale,
                    Key::Enter => 1,
                }
            })
        }
        run()
    "#);
    assert_eq!(value, 61);
}

#[test]
fn language_associated_functions_are_values() {
    // `Db::from` of a user `From` impl and an inherent `Db::new` are
    // function values: passed to `map`, bound to a local, and coerced to
    // a `fn` pointer.
    let value = run(r#"
        #[derive(Clone, Copy)]
        enum Roar { Squeak = 3, Growl = 7 }
        struct Db(i64);
        impl From<Roar> for Db {
            fn from(r: Roar) -> Db { Db(r as i64 * 2) }
        }
        impl Db { fn new(n: i64) -> Db { Db(n) } }
        pub fn run() -> i64 {
            let v: Vec<i64> = [Roar::Squeak, Roar::Growl].iter().copied().map(Db::from).map(|d| d.0).collect();
            let loud = Db::from;
            let f: fn(Roar) -> Db = Db::from;
            let n = Db::new;
            v[0] + v[1] * 100 + loud(Roar::Growl).0 * 10000 + f(Roar::Squeak).0 * 1000000 + n(5).0 * 100000000
        }
        run()
    "#);
    assert_eq!(
        value,
        6 + 14 * 100 + 14 * 10000 + 6 * 1000000 + 5 * 100000000
    );
}

#[test]
fn language_vec_repeat_takes_any_count() {
    // `vec![x; n]` takes any `usize` expression; the value comes first.
    let value = run(r#"
        pub fn run() -> i64 {
            let code = vec![1, 2, 3];
            let a = 4;
            let jump = vec![0usize; code.len()];
            let more = vec![a; code.len() * 2];
            let fixed = [7; 2];
            (jump.len() + more.len() * 10) as i64 + more[5] * 100 + fixed[1] * 1000
        }
        run()
    "#);
    assert_eq!(value, 3 + 60 + 400 + 7000);
    rejected("pub fn run() -> i64 { let n = 2; let a = [0; n]; a[0] } run()");
}

#[test]
fn language_from_impls_for_sized_numbers() {
    // `impl From<Local> for u32`, also through an alias, is a trait impl
    // with a local type argument, which Rust's orphan rule allows.
    let value = run(r#"
        type Decibels = u32;
        #[derive(Clone, Copy)]
        enum Roar { Squeak = 3, Growl = 7 }
        impl From<Roar> for Decibels {
            fn from(r: Roar) -> Decibels { r as u32 * 10 }
        }
        impl From<Roar> for f32 {
            fn from(r: Roar) -> f32 { r as u8 as f32 / 2.0 }
        }
        pub fn run() -> i64 {
            let d: Decibels = Roar::Growl.into();
            let e = u32::from(Roar::Squeak);
            let h: f32 = Roar::Growl.into();
            (d + e * 1000) as i64 + (h * 2.0) as i64 * 1000000
        }
        run()
    "#);
    assert_eq!(value, 70 + 30 * 1000 + 7 * 1000000);
}

#[test]
fn language_fixed_array_map() {
    // `[T; N]::map` is `[U; N]`; a `Vec` has no `map`.
    let value = run(r#"
        pub fn run() -> i64 {
            let a = [1, 2, 3];
            let b: [i64; 3] = a.map(|x| x * 10);
            let c = ["a", "bc"].map(|s| s.len());
            b[2] + (c[1] * 100) as i64 + b.len() as i64 * 1000
        }
        run()
    "#);
    assert_eq!(value, 30 + 200 + 3000);
    rejected("pub fn run() -> i64 { let v = vec![1]; let w = v.map(|x| x); w[0] } run()");
}

#[test]
fn language_float_trigonometry() {
    // `f32` and `f64` have Rust's trig, exponential and log methods.
    let value = run(r#"
        pub fn run() -> i64 {
            let angle: f32 = std::f32::consts::PI / 2.0;
            let x = 3.0_f64;
            let total = angle.sin() * 1000.0
                + (angle.cos().abs() < 0.001) as i64 as f32 * 100.0
                + (1.0_f32).atan2(1.0).to_degrees();
            (total as f64 + x.hypot(4.0) * 10000.0 + x.ln().exp() * 100000.0 + 100.0_f64.log10() * 1000000.0) as i64
        }
        run()
    "#);
    assert_eq!(value, 1000 + 100 + 45 + 50000 + 300000 + 2000000);
}

#[test]
fn language_iter_once_and_empty() {
    // `std::iter::once(x)` is an iterator of one item, `empty()` of none.
    let value = run(r#"
        use std::iter;
        pub fn run() -> i64 {
            let all: Vec<i64> = std::iter::once(1).chain(vec![2, 3]).collect();
            let none: Vec<i64> = iter::empty().collect();
            let one = iter::once(7).count() as i64;
            all.iter().sum::<i64>() * 100 + none.len() as i64 * 10 + one
        }
        run()
    "#);
    assert_eq!(value, 600 + 1);
}

#[test]
fn language_std_function_named_as_a_value() {
    // `std::convert::identity` called, and a std function named as a value
    // is the closure that calls it, as iced's tour passes
    // `std::convert::identity` to `on_link_click` (#1944).
    let value = run(r#"
        use std::convert::identity;
        fn apply(f: impl Fn(i64) -> i64, x: i64) -> i64 { f(x) }
        pub fn run() -> i64 {
            let text = String::from("ab");
            let moved = std::convert::identity(text);
            let mapped: Vec<i64> = vec![1, 2, 3].into_iter().map(identity).collect();
            let ones: Vec<i64> = std::iter::once(4).map(std::convert::identity).collect();
            apply(std::convert::identity, 7) * 1000
                + mapped.iter().sum::<i64>() * 100
                + ones[0] * 10
                + moved.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 7000 + 600 + 40 + 2);
    let error = rejected("pub fn run() -> i64 { std::convert::identity(1, 2) } run()");
    assert!(error.contains("takes 1 argument"), "{error}");
}

#[test]
fn language_trailing_comma_after_a_one_argument_call() {
    // iced's tour: `Self::ALL.get(position + 1,)`, as rustfmt writes a long
    // argument, and `drain`'s range.
    let value = run(r#"
        pub fn run() -> i64 {
            let all = [10, 20, 30];
            let mut v = vec![1, 2, 3];
            let drained: Vec<i64> = v.drain(
                0..2,
            ).collect();
            *all.get(
                all.iter().position(|x| *x == 10).expect("there") + 1,
            ).unwrap() + drained.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 22);
}

#[test]
fn language_std_time_in_plain_programs() {
    // `std::time::Duration` and `Instant` without iced: Rust's values, with
    // their constructors, readers and operators.
    let value = run(r#"
        use std::time::{Duration, Instant};
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        struct Lap { best: Duration }
        fn total(laps: &[Duration]) -> Duration {
            let mut sum = Duration::ZERO;
            for lap in laps {
                sum += *lap;
            }
            sum
        }
        pub fn run() -> i64 {
            let start = Instant::now();
            let laps = vec![Duration::from_millis(1500), Duration::from_secs(2), Duration::from_secs_f64(0.25)];
            let sum = total(&laps);
            let half = sum / 2;
            let later = start + Duration::from_millis(10);
            let lap = Lap::default();
            let shown = format!("{:?} {:?} {:?}", sum, half * 3, lap);
            assert_eq!(shown, "3.75s 5.625s Lap { best: 0ns }");
            assert!(sum > half && later > start && start.elapsed() < Duration::from_secs(5));
            assert_eq!(Duration::from_secs(1).checked_sub(Duration::from_secs(2)), None);
            (sum.as_millis() + (later - start).as_millis()) as i64 + sum.subsec_millis() as i64 * 10000
        }
        run()
    "#);
    assert_eq!(value, 3750 + 10 + 750 * 10000);
}

#[test]
fn language_std_types_imported_under_another_name() {
    // `use .. as ..` of a std type, as iced re-exports `Infallible` as
    // `Never`: the new name is the std type in signatures and fields.
    let value = run(r#"
        use std::convert::Infallible as Never;
        use std::time::Duration as Span;
        struct Lap { span: Span }
        fn checked(millis: u64) -> Result<Span, Never> {
            Ok(std::time::Duration::from_millis(millis))
        }
        pub fn run() -> i64 {
            let lap = Lap { span: checked(1500).unwrap() };
            lap.span.as_millis() as i64
        }
        run()
    "#);
    assert_eq!(value, 1500);
}

/// `Button::style` takes a two-parameter host callable, as iced's
/// `fn(&Theme, Status) -> Style`.
fn style_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<UiButton>("Button", &[], &[]).unwrap();
    let mut new = signature::Builder::new();
    new.output(type_ref::Type::registered("Button").unwrap());
    builder
        .item(item::Definition::function("button", new.finish()).unwrap())
        .unwrap();
    let int = || type_ref::Type::builtin(type_ref::Builtin::I64);
    let mut style = signature::Builder::new();
    style
        .parameter(type_ref::Type::callable(
            type_ref::Type::tuple([int(), type_ref::Type::builtin(type_ref::Builtin::Bool)])
                .unwrap(),
            int(),
        ))
        .output(type_ref::Type::registered("Button").unwrap());
    builder
        .item(
            item::Definition::method(
                "Button::style",
                rawr_runtime::receiver::Mode::Owned,
                style.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn language_multi_parameter_function_values() {
    let compile = |source: &str| {
        let mut engine = Engine::new();
        engine.register_host_facade(style_facade()).unwrap();
        Compiler::new(&engine)
            .compile_executable(source)
            .map(|_| ())
    };
    compile(
        r#"
use ui::{Button, button};
fn shade(base: i64, pressed: bool) -> i64 { if pressed { base * 2 } else { base } }
pub fn view() -> Button { button().style(shade) }
"#,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let _ = compile(
        r#"
use ui::{Button, button};
fn shade(base: i64) -> i64 { base }
pub fn view() -> Button { button().style(shade) }
"#,
    )
    .expect_err("Rust rejects a one-parameter function for a two-parameter callable");
}

#[test]
fn language_closures_passed_to_the_host() {
    let mut engine = Engine::new();
    engine.register_host_facade(style_facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let executable = Compiler::new(&engine)
        .compile_executable(
            r#"
use ui::{Button, button};
fn shade(base: i64, pressed: bool) -> i64 { if pressed { base * 2 } else { base } }
pub fn view() -> Button { button().style(|base, pressed| shade(base, pressed) + base.to_string().len() as i64) }
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let authority = crate::program::Authority::new(&engine, executable).unwrap();
    let closure = authority
        .items()
        .find(|value| value.key().name().contains("{closure#"))
        .expect("the closure is an item the host can invoke")
        .clone();
    let result = authority
        .invoke(
            &closure,
            &mut [
                rawr_runtime::Dynamic::from(5_i64),
                rawr_runtime::Dynamic::from(true),
            ],
        )
        .unwrap();
    assert_eq!(result.as_int().unwrap(), 10 + 1);

    let mut engine = Engine::new();
    engine.register_host_facade(style_facade()).unwrap();
    let _ = Compiler::new(&engine)
        .compile_executable(
            r#"
use ui::{Button, button};
pub fn view() -> Button { button().style(|base: i64| base) }
"#,
        )
        .expect_err("Rust rejects a one-parameter closure for a two-parameter callable");
}

/// A method and a function of one name each write a closure: two
/// closures, each its own function's.
#[test]
fn closures_of_a_method_and_a_function_of_one_name_are_two() {
    let mut engine = Engine::new();
    engine.register_host_facade(style_facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let executable = Compiler::new(&engine)
        .compile_executable(
            r#"
use ui::{Button, button};
struct Panel;
impl Panel {
    fn view(&self) -> Button { button().style(|base: i64, _pressed: bool| base + 1) }
}
pub fn view() -> Button { button().style(|base: i64, _pressed: bool| base + 2) }
pub fn both() -> (Button, Button) { (Panel.view(), view()) }
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let authority = crate::program::Authority::new(&engine, executable).unwrap();
    let mut results = authority
        .items()
        .filter(|value| value.key().name().contains("{closure#"))
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .map(|closure| {
            authority
                .invoke(
                    &closure,
                    &mut [
                        rawr_runtime::Dynamic::from(5_i64),
                        rawr_runtime::Dynamic::from(true),
                    ],
                )
                .unwrap()
                .as_int()
                .unwrap()
        })
        .collect::<Vec<_>>();
    results.sort_unstable();
    assert_eq!(results, [6, 7]);
}

struct UiStyle;

/// A facade `Style` with iced-shaped field builders and `default()`.
fn struct_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<UiStyle>("Style", &[], &[]).unwrap();
    let style = || type_ref::Type::registered("Style").unwrap();
    let mut default = signature::Builder::new();
    default.output(style());
    builder
        .item(item::Definition::associated_function("Style::default", default.finish()).unwrap())
        .unwrap();
    for field in ["width", "border"] {
        let mut set = signature::Builder::new();
        set.parameter(type_ref::Type::builtin(type_ref::Builtin::I64))
            .output(style());
        builder
            .item(
                item::Definition::method(
                    format!("Style::{field}"),
                    rawr_runtime::receiver::Mode::Owned,
                    set.finish(),
                )
                .unwrap(),
            )
            .unwrap();
    }
    builder.finish().unwrap()
}

#[test]
fn language_facade_struct_literals() {
    let compile = |source: &str| {
        let mut engine = Engine::new();
        engine.register_host_facade(struct_facade()).unwrap();
        Compiler::new(&engine)
            .compile_executable(source)
            .map(|_| ())
    };
    compile(
        r#"
use ui::Style;
pub fn update(base: Style) -> Style { let border = 3; Style { border, width: 4, ..base } }
"#,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let _ = compile("use ui::Style;\npub fn bad() -> Style { Style { width: 2 } }\n")
        .expect_err("Rust rejects missing fields without `..base`");
    let _ = compile("use ui::Style;\npub fn bad() -> Style { Style { height: 2 } }\n")
        .expect_err("Rust rejects an unknown field");
    let _ = compile("use ui::Style;\npub fn bad() -> Style { Style { width: true } }\n")
        .expect_err("Rust rejects a field of the wrong type");
}

#[test]
fn language_arrays_vectors_and_for() {
    let value = run(r#"
        pub fn run() -> i64 {
            let gaps = [8, 16];
            let mut ticks = Vec::new();
            for i in 0..3 { ticks.push(i * 10); }
            let mut more = vec![1, 2, 3];
            more[1] = 20;
            let zeros: [i64; 3] = [0; 3];
            let mut total = 0;
            for g in gaps { total += g; }
            for t in &ticks { total += t; }
            for m in more.iter() { total += *m; }
            total * 100 + ticks.len() as i64 * 10 + zeros.len() as i64 + gaps[1] * 1000
        }
        run()
    "#);
    let gaps = [8, 16];
    let ticks: Vec<i64> = (0..3).map(|i| i * 10).collect();
    let more = [1, 20, 3];
    let total: i64 =
        gaps.iter().sum::<i64>() + ticks.iter().sum::<i64>() + more.iter().sum::<i64>();
    assert_eq!(value, total * 100 + 3 * 10 + 3 + 16 * 1000);
    rejected("pub fn run() -> i64 { let a = [1, true]; 0 } run()");
    rejected("pub fn run() -> i64 { let a = vec![1]; a.push(2); 0 } run()");
    rejected("pub fn run() -> i64 { let a: [i64; 2] = [1, 2, 3]; 0 } run()");
}

#[test]
fn language_default_and_switch_are_names() {
    let value = run(r#"
        fn default(n: i64) -> i64 { n + 1 }
        fn switch(n: i64) -> i64 { n * 2 }
        pub fn run() -> i64 {
            let total = default(3) + switch(5);
            let default = total;
            let switch = default * 10;
            switch
        }
        run()
    "#);
    assert_eq!(value, 140);
}

#[test]
fn language_tuple_destructuring() {
    let value = run(r#"
        fn split(n: i64) -> (i64, bool) { (n / 10, n % 2 == 0) }
        pub fn run(n: i64) -> i64 {
            let (edge, wide) = match n { 0 => (1, true), _ if n > 5 => (n, false), _ => (2, true) };
            let (mut tens, even): (i64, bool) = split(n * 7);
            let (_, last) = split(4);
            tens += 1;
            let pair = (edge, tens);
            let score = if !wide && even && last { 100 } else { 0 };
            pair.0 * 1000 + pair.1 + score
        }
        run(6)
    "#);
    assert_eq!(value, 6 * 1000 + 5 + 100);
    rejected("pub fn run() -> i64 { let (a, b) = (1, 2, 3); a } run()");
    rejected("pub fn run() -> i64 { let (a, b) = (1, true); a + b } run()");
}

fn run_string(source: &str) -> String {
    Compiler::new(&Engine::new())
        .eval::<String>(source)
        .unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn language_option_types_and_inference() {
    let value = run(r#"
        struct Slot { value: Option<i64>, label: Option<String> }
        enum Event { Picked(Option<i64>), Cleared }
        fn find(n: i64) -> Option<i64> { if n > 0 { Some(n * 2) } else { None } }
        fn or_minus(x: Option<i64>) -> i64 { match x { Some(v) => v, None => -1 } }
        fn event(e: Event) -> i64 {
            match e { Event::Picked(Some(v)) => v, Event::Picked(None) => 0, Event::Cleared => -5 }
        }
        pub fn run() -> i64 {
            let none: Option<i64> = None;
            let mut later = None;
            later = Some(5);
            let nested: Option<Option<i64>> = Some(None);
            let deeper: Option<Option<i64>> = Some(Some(2));
            let slot = Slot { value: find(4), label: None };
            let words = Option::Some(String::from("w"));
            or_minus(none) + or_minus(later) * 10 + or_minus(slot.value) * 100
                + event(Event::Picked(Some(7))) * 1000 + event(Event::Cleared)
                + if nested.is_some() && deeper.is_some() && slot.label.is_none() && words.is_some() { 0 } else { 1 }
        }
        run()
    "#);
    assert_eq!(value, -1 + 50 + 800 + 7000 - 5);
    rejected("pub fn run() -> i64 { let x: Option<i64> = Some(true); 0 } run()");
    rejected("pub fn run() -> i64 { let x: i64 = Some(1); x } run()");
    rejected("fn f() -> Option<i64> { Some(\"s\") } pub fn run() -> i64 { 0 } run()");
    rejected("struct S { v: Option<i64, bool> } pub fn run() -> i64 { 0 } run()");
}

#[test]
fn language_option_patterns_and_exhaustiveness() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        enum Shape { Dot, Circle(Option<i64>) }
        fn area(s: Shape) -> i64 {
            match s { Shape::Dot => 0, Shape::Circle(Some(r)) => r * r, Shape::Circle(None) => -1 }
        }
        fn depth(x: Option<Option<i64>>) -> i64 {
            match x { Some(Some(v)) => v, Some(None) => 1, None => 0 }
        }
        fn kind(x: Option<Shape>) -> i64 {
            match x { Some(Shape::Dot) => 1, Some(_) => 2, Option::None => 3 }
        }
        fn guarded(x: Option<i64>) -> i64 {
            match x { Some(v) if v > 10 => 2, Some(_) => 1, None => 0 }
        }
        pub fn run() -> i64 {
            area(Shape::Circle(Some(3))) + area(Shape::Circle(None)) * 10
                + depth(Some(Some(4))) * 100 + depth(Some(None)) * 1000 + depth(None)
                + kind(Some(Shape::Dot)) * 10000 + kind(Some(Shape::Circle(None))) * 100000
                + kind(None) * 1000000 + guarded(Some(11)) * 10000000 + guarded(Some(1))
        }
        run()
    "#);
    assert_eq!(
        value,
        9 - 10 + 400 + 1000 + 10000 + 200000 + 3000000 + 20000000 + 1
    );
    let missing = rejected(
        "fn f(x: Option<i64>) -> i64 { match x { Some(v) => v } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing.contains("`None` not covered"), "{missing}");
    let nested = rejected(
        "fn f(x: Option<Option<i64>>) -> i64 { match x { Some(Some(v)) => v, None => 0 } } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(nested.contains("`Some(None)` not covered"), "{nested}");
    // An arm the arms before it cover is checked, never runs and is no
    // error, as rustc only warns of it.
    let unreachable = run(
        "fn f(x: Option<i64>) -> i64 { match x { Some(_) => 1, None => 0, Some(v) => v } } \
         pub fn run() -> i64 { f(Some(5)) * 10 + f(None) } run()",
    );
    assert_eq!(unreachable, 10);
    rejected(
        "fn f(x: Option<i64>) -> i64 { match x { Some(_) => 1, None => 0, Some(v) => v + true } } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "#[derive(Clone)] enum E { A } \
         fn f(x: i64) -> i64 { match Some(x) { Some(E::A) => 1, _ => 0 } } \
         pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_option_if_let_and_while_let() {
    let value = run(r#"
        enum Shape { Dot, Circle(Option<i64>) }
        fn find(n: i64) -> Option<i64> { if n > 0 { Some(n) } else { None } }
        fn radius(s: Shape) -> i64 {
            if let Shape::Circle(Some(r)) = s { r } else { 0 }
        }
        pub fn run() -> i64 {
            let mut total = 0;
            if let Some(v) = find(4) { total += v; } else { total -= 100; }
            if let Some(v) = find(0) { total += v; } else if let None = find(-1) { total += 10; }
            let mut next = Some(3);
            while let Some(k) = next {
                total += k * 100;
                next = if k > 1 { Some(k - 1) } else { None };
            }
            total + radius(Shape::Circle(Some(7))) * 10000 + radius(Shape::Dot)
        }
        run()
    "#);
    assert_eq!(value, 4 + 10 + 600 + 70000);
    rejected("pub fn run() -> i64 { if let Some(v) = Some(1) { v } else { 0 }; v } run()");
}

#[test]
fn language_option_methods() {
    let value = run(r#"
        struct Picker { selected: Option<i64> }
        impl Picker {
            fn clear(&mut self) -> Option<i64> { self.selected.take() }
        }
        fn big(x: i64) -> Option<i64> { if x > 3 { Some(x) } else { None } }
        pub fn run() -> i64 {
            let a = Some(4);
            let n: Option<i64> = None;
            let mut t = Some(9);
            let got = t.take();
            let mut r = Some(1);
            let old = r.replace(5);
            let mut picker = Picker { selected: Some(8) };
            let cleared = picker.clear();
            let checks = a.is_some() && n.is_none() && a.filter(|x| *x > 10).is_none()
                && t.is_none() && picker.selected.is_none() && a.is_some_and(|x| x == 4)
                && Some(4) == a && n == None && a != n && Some(Some(1)) != Some(None);
            a.unwrap() + n.unwrap_or(10) + n.unwrap_or_else(|| 20) + n.unwrap_or_default()
                + a.map(|x| x * 3).unwrap() * 10 + a.and_then(big).unwrap_or(0) * 100
                + n.or(Some(6)).unwrap() * 1000 + n.or_else(|| Some(7)).unwrap() * 10000
                + a.as_ref().copied().unwrap() * 100000 + a.expect("present")
                + got.unwrap() + old.unwrap() + r.unwrap() + cleared.unwrap()
                + a.map_or(0, |x| x + 1) + n.map_or(50, |x| x)
                + if checks { 1000000 } else { 0 }
        }
        run()
    "#);
    assert_eq!(
        value,
        4 + 10 + 20 + 120 + 400 + 6000 + 70000 + 400000 + 4 + 9 + 1 + 5 + 8 + 5 + 50 + 1000000
    );
    let shown = run_string(
        r#"
        #[derive(Debug)]
        enum Tone { Warm }
        pub fn run() -> String {
            let a = Some(4);
            let n: Option<String> = None;
            format!("{:?} {:?} {:?} {:?} {a:?}", Some("x"), n, Some(Some(Tone::Warm)), Some((1, 'c')))
        }
        run()
    "#,
    );
    // Rawr's derived enum `Debug` keeps the enum name (`Tone::Warm`).
    assert_eq!(
        shown,
        r#"Some("x") None Some(Some(Warm)) Some((1, 'c')) Some(4)"#
    );
    let unwrapped = rejected("pub fn run() -> i64 { let n: Option<i64> = None; n.unwrap() } run()");
    assert!(
        unwrapped.contains("called `Option::unwrap()` on a `None` value"),
        "{unwrapped}"
    );
    let expected =
        rejected("pub fn run() -> i64 { let n: Option<i64> = None; n.expect(\"gone\") } run()");
    assert!(expected.contains("gone"), "{expected}");
    rejected("pub fn run() -> i64 { let a = Some(1); a.take(); 0 } run()");
    rejected("pub fn run() -> i64 { Some(1).unwrap_or(true) } run()");
    rejected("pub fn run() -> i64 { Some(1).ok_or(); 0 } run()");
}

#[test]
fn language_option_question_mark() {
    let value = run(r#"
        fn half(n: i64) -> Option<i64> { if n % 2 == 0 { Some(n / 2) } else { None } }
        fn quarter(n: i64) -> Option<i64> {
            let h = half(n)?;
            Some(half(h)?)
        }
        pub fn run() -> i64 {
            let plus = |n: i64| -> Option<i64> { Some(half(n)? + 1) };
            quarter(12).unwrap_or(-1) * 10 + quarter(6).unwrap_or(-1)
                + plus(8).unwrap() * 100 + plus(3).unwrap_or(0)
        }
        run()
    "#);
    assert_eq!(value, 30 - 1 + 500);
    rejected(
        "fn half(n: i64) -> Option<i64> { Some(n) } fn f() -> i64 { half(2)? } \
         pub fn run() -> i64 { f() } run()",
    );
    rejected("fn f(n: i64) -> Option<i64> { Some(n?) } pub fn run() -> i64 { 0 } run()");
}

#[derive(Clone)]
struct OptShade(i64);

/// A facade taking and returning Rust's `Option<T>`.
fn option_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("opt", facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<OptShade>("Shade", &[], &[]).unwrap();
    let int = || type_ref::Type::option(type_ref::Type::builtin(type_ref::Builtin::I64));
    let shade = || type_ref::Type::option(type_ref::Type::registered("Shade").unwrap());
    let mut bump = signature::Builder::new();
    bump.parameter(int()).output(int());
    builder
        .item(item::Definition::function("bump", bump.finish()).unwrap())
        .unwrap();
    let mut darker = signature::Builder::new();
    darker.parameter(shade()).output(shade());
    builder
        .item(item::Definition::function("darker", darker.finish()).unwrap())
        .unwrap();
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::registered("Shade").unwrap());
    builder
        .item(item::Definition::function("make", make.finish()).unwrap())
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn language_option_round_trips_through_the_host() {
    let mut engine = Engine::new();
    engine.register_host_facade(option_facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let authority = crate::program::compile::authority(
        &engine,
        r#"
use opt::{bump, darker, make, Shade};
pub fn run() -> i64 {
    let none: Option<i64> = None;
    let shade: Option<Shade> = darker(Some(make()));
    bump(Some(4)).unwrap() * 10 + if bump(none).is_none() { 1 } else { 0 }
        + if shade.is_some() && darker(None).is_none() { 100 } else { 0 }
}
"#,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let mut runtime = rawr_runtime::host::runtime::Builder::new(option_facade());
    runtime
        .bind("opt::bump", |args| {
            let value = rawr_runtime::option::cast::<i64>(args[0].take()).expect("an i64 option");
            Ok(rawr_runtime::option::from(value.map(|value| value + 1)))
        })
        .unwrap();
    runtime
        .bind("opt::darker", |args| {
            let value =
                rawr_runtime::option::cast::<OptShade>(args[0].take()).expect("a shade option");
            Ok(rawr_runtime::option::from(
                value.map(|shade| OptShade(shade.0 - 1)),
            ))
        })
        .unwrap();
    runtime
        .bind("opt::make", |_| {
            Ok(rawr_runtime::Dynamic::from(OptShade(9)))
        })
        .unwrap();
    let mut registry = rawr_runtime::host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    let output = authority
        .invoke_bound(&run, &mut [], rawr_runtime::Shared::new(registry))
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(output.as_int().unwrap(), 50 + 1 + 100);

    let mut engine = Engine::new();
    engine.register_host_facade(option_facade()).unwrap();
    let _ = Compiler::new(&engine)
        .compile_executable("use opt::bump; pub fn run() -> i64 { bump(Some(true)).unwrap() }")
        .expect_err("Rust rejects `Option<bool>` where `Option<i64>` is expected");
}

#[test]
fn language_result_types_and_inference() {
    let value = run(r#"
        struct Slot { value: Result<i64, String> }
        enum Event { Parsed(Result<i64, bool>), Cleared }
        fn parse(n: i64) -> Result<i64, String> {
            if n > 0 { Ok(n * 2) } else { Err(String::from("negative")) }
        }
        fn or_minus(x: Result<i64, String>) -> i64 { match x { Ok(v) => v, Err(_) => -1 } }
        fn event(e: Event) -> i64 {
            match e {
                Event::Parsed(Ok(v)) => v,
                Event::Parsed(Err(_)) => 0,
                Event::Cleared => -5,
            }
        }
        pub fn run() -> i64 {
            let failed: Result<i64, String> = Err(String::from("x"));
            let mut later = Err(String::from("y"));
            later = Ok(5);
            let nested: Result<Option<i64>, String> = Ok(None);
            let slot = Slot { value: parse(4) };
            let qualified: Result<i64, String> = Result::Ok(3);
            or_minus(failed) + or_minus(later) * 10 + or_minus(slot.value) * 100
                + event(Event::Parsed(Ok(7))) * 1000 + event(Event::Cleared)
                + or_minus(qualified) * 10000
                + if nested.is_ok() { 0 } else { 1 }
        }
        run()
    "#);
    assert_eq!(value, -1 + 50 + 800 + 7000 - 5 + 30000);
    rejected("pub fn run() -> i64 { let x: Result<i64, String> = Ok(true); 0 } run()");
    rejected("pub fn run() -> i64 { let x: Result<i64, String> = Err(1); 0 } run()");
    rejected("pub fn run() -> i64 { let x: i64 = Ok(1); x } run()");
    rejected("struct S { v: Result<i64> } pub fn run() -> i64 { 0 } run()");
}

#[test]
fn language_result_patterns_and_exhaustiveness() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        enum Shape { Dot, Circle(i64) }
        fn depth(x: Result<Option<i64>, i64>) -> i64 {
            match x { Ok(Some(v)) => v, Ok(None) => 1, Err(e) => e * 10 }
        }
        fn kind(x: Result<Shape, Shape>) -> i64 {
            match x { Ok(Shape::Dot) => 1, Ok(_) => 2, Result::Err(_) => 3 }
        }
        fn guarded(x: Result<i64, i64>) -> i64 {
            match x { Ok(v) if v > 10 => 2, Ok(_) => 1, Err(_) => 0 }
        }
        pub fn run() -> i64 {
            let mut total = depth(Ok(Some(4))) + depth(Ok(None)) * 100 + depth(Err(5)) * 1000
                + kind(Ok(Shape::Dot)) * 100000 + kind(Ok(Shape::Circle(1))) * 1000000
                + kind(Err(Shape::Dot)) * 10000000 + guarded(Ok(11)) * 100000000 + guarded(Ok(1));
            let parsed: Result<i64, String> = Ok(2);
            if let Ok(v) = parsed { total += v * 1000000000; } else { total -= 1; }
            let mut next: Result<i64, String> = Ok(3);
            while let Ok(k) = next {
                total += k * 10000000000;
                next = if k > 1 { Ok(k - 1) } else { Err(String::from("done")) };
            }
            total
        }
        run()
    "#);
    assert_eq!(
        value,
        4 + 100 + 50000 + 100000 + 2000000 + 30000000 + 200000000 + 1 + 2000000000 + 60000000000
    );
    let missing = rejected(
        "fn f(x: Result<i64, i64>) -> i64 { match x { Ok(v) => v } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing.contains("`Err(_)` not covered"), "{missing}");
    let nested = rejected(
        "fn f(x: Result<Option<i64>, i64>) -> i64 { match x { Ok(Some(v)) => v, Err(e) => e } } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(nested.contains("`Ok(None)` not covered"), "{nested}");
    let unreachable = run(
        "fn f(x: Result<i64, i64>) -> i64 { match x { Ok(_) => 1, Err(_) => 0, Ok(v) => v } } \
         pub fn run() -> i64 { f(Ok(5)) * 10 + f(Err(2)) } run()",
    );
    assert_eq!(unreachable, 10);
    rejected(
        "fn f(x: Option<i64>) -> i64 { match x { Ok(v) => v, _ => 0 } } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected("pub fn run() -> i64 { if let Ok(v) = Ok::<i64, i64>(1) { v } else { 0 }; v } run()");
}

#[test]
fn language_result_methods() {
    let value = run(r#"
        fn big(x: i64) -> Result<i64, String> {
            if x > 3 { Ok(x) } else { Err(String::from("small")) }
        }
        pub fn run() -> i64 {
            let a: Result<i64, String> = Ok(4);
            let e: Result<i64, String> = Err(String::from("bad"));
            let none: Option<i64> = None;
            // Each method that takes the value is given a clone, as rustc
            // requires of a value used again.
            let checks = a.is_ok() && e.is_err() && a.clone().is_ok_and(|x| x == 4)
                && e.clone().is_err_and(|m| m.len() == 3) && !e.clone().is_ok_and(|x| x == 4)
                && a.clone().ok() == Some(4) && e.clone().ok().is_none()
                && a.clone().err().is_none() && e.clone().err().unwrap() == "bad"
                && a.clone() == Ok(4) && a != e && e == Err(String::from("bad"));
            a.clone().unwrap() + e.clone().unwrap_or(10)
                + e.clone().unwrap_or_else(|m| m.len() as i64 * 10)
                + e.clone().unwrap_or_default() + a.clone().map(|x| x * 3).unwrap() * 10
                + a.clone().and_then(big).unwrap_or(0) * 100
                + e.clone().and_then(big).unwrap_or(5) * 1000
                + e.clone().map_err(|m| m.len() as i64).unwrap_err() * 10000
                + e.clone().or_else(|_m| -> Result<i64, i64> { Ok(6) }).unwrap() * 100000
                + if a.as_ref().is_ok() { 1 } else { 0 } + a.expect("present")
                + e.unwrap_err().len() as i64
                + Some(9).ok_or(String::from("none")).unwrap()
                + none.ok_or_else(|| 7).unwrap_err()
                + if checks { 1000000 } else { 0 }
        }
        run()
    "#);
    assert_eq!(
        value,
        (4 + 10 + 30) + 120 + 400 + 5000 + 30000 + 600000 + 1 + 4 + 3 + 9 + 7 + 1000000
    );
    let shown = run_string(
        r#"
        #[derive(Debug)]
        enum Tone { Warm }
        pub fn run() -> String {
            let a: Result<i64, String> = Ok(4);
            let e: Result<i64, String> = Err(String::from("x"));
            let n: Result<Option<Tone>, (i64, char)> = Err((1, 'c'));
            let t: Result<Option<Tone>, (i64, char)> = Ok(Some(Tone::Warm));
            format!("{:?} {:?} {:?} {t:?}", a, e, n)
        }
        run()
    "#,
    );
    assert_eq!(shown, r#"Ok(4) Err("x") Err((1, 'c')) Ok(Some(Warm))"#);
    let unwrapped = rejected(
        "pub fn run() -> i64 { let e: Result<i64, String> = Err(String::from(\"boom\")); e.unwrap() } run()",
    );
    assert!(
        unwrapped.contains(r#"called `Result::unwrap()` on an `Err` value: "boom""#),
        "{unwrapped}"
    );
    let expected = rejected(
        "pub fn run() -> i64 { let e: Result<i64, i64> = Err(3); e.expect(\"gone\") } run()",
    );
    assert!(expected.contains("gone: 3"), "{expected}");
    let unwrapped_err =
        rejected("pub fn run() -> i64 { let a: Result<i64, i64> = Ok(3); a.unwrap_err() } run()");
    assert!(
        unwrapped_err.contains("called `Result::unwrap_err()` on an `Ok` value: 3"),
        "{unwrapped_err}"
    );
    rejected("pub fn run() -> i64 { let a: Result<i64, i64> = Ok(1); a.unwrap_or(true) } run()");
    rejected(
        "pub fn run() -> i64 { let a: Result<i64, i64> = Ok(1); a.map_err(|e: bool| e); 0 } run()",
    );
    rejected("pub fn run() -> i64 { let a: Result<i64, i64> = Ok(1); a.missing() } run()");
}

#[test]
fn language_result_question_mark() {
    let value = run(r#"
        fn half(n: i64) -> Result<i64, String> {
            if n % 2 == 0 { Ok(n / 2) } else { Err(format!("{n} is odd")) }
        }
        fn quarter(n: i64) -> Result<i64, String> {
            let h = half(n)?;
            Ok(half(h)?)
        }
        fn length(n: i64) -> i64 {
            match quarter(n) { Ok(v) => v, Err(message) => -(message.len() as i64) }
        }
        pub fn run() -> i64 {
            let plus = |n: i64| -> Result<i64, String> { Ok(half(n)? + 1) };
            let inferred = |n: i64| { let h = half(n)?; Ok::<_, String>(h * 2) };
            length(12) * 10 + length(6)
                + plus(8).unwrap() * 100 + plus(3).unwrap_or(0)
                + inferred(4).unwrap() * 1000
        }
        run()
    "#);
    assert_eq!(value, 30 - 8 + 500 + 4000);
    // A closure's `?` converts into the error its tail gives; a tail that
    // names none leaves rustc no `From` impl to pick (E0282).
    let unfixed = rejected(
        "fn half(n: i64) -> Result<i64, String> { Ok(n) } \
         pub fn run() -> i64 { let f = |n: i64| { let h = half(n)?; Ok(h) }; f(2).unwrap() } run()",
    );
    assert!(
        unfixed.to_lowercase().contains("type annotations needed"),
        "{unfixed}"
    );
    // `?` on a `Result` needs a body returning a `Result`.
    let mixed = rejected(
        "fn half(n: i64) -> Result<i64, String> { Ok(n) } \
         fn f() -> Option<i64> { Some(half(2)?) } pub fn run() -> i64 { 0 } run()",
    );
    assert!(
        mixed.contains("the `?` operator can only be used on `Option`s, not `Result`s"),
        "{mixed}"
    );
    rejected(
        "fn half(n: i64) -> Option<i64> { Some(n) } \
         fn f() -> Result<i64, String> { Ok(half(2)?) } pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "fn half(n: i64) -> Result<i64, i64> { Ok(n) } \
         fn f() -> Result<i64, String> { Ok(half(2)?) } pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "fn half(n: i64) -> Result<i64, i64> { Ok(n) } fn f() -> i64 { half(2)? } \
         pub fn run() -> i64 { f() } run()",
    );
}

#[derive(Clone)]
struct ResShade(i64);

/// A facade taking and returning Rust's `Result<T, E>`.
fn result_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("res", facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<ResShade>("Shade", &[], &[]).unwrap();
    let parsed = || {
        type_ref::Type::result(
            type_ref::Type::builtin(type_ref::Builtin::I64),
            type_ref::Type::builtin(type_ref::Builtin::String),
        )
    };
    let shade = || {
        type_ref::Type::result(
            type_ref::Type::registered("Shade").unwrap(),
            type_ref::Type::builtin(type_ref::Builtin::Bool),
        )
    };
    let mut bump = signature::Builder::new();
    bump.parameter(parsed()).output(parsed());
    builder
        .item(item::Definition::function("bump", bump.finish()).unwrap())
        .unwrap();
    let mut darker = signature::Builder::new();
    darker.parameter(shade()).output(shade());
    builder
        .item(item::Definition::function("darker", darker.finish()).unwrap())
        .unwrap();
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::registered("Shade").unwrap());
    builder
        .item(item::Definition::function("make", make.finish()).unwrap())
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn language_result_round_trips_through_the_host() {
    let mut engine = Engine::new();
    engine.register_host_facade(result_facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let authority = crate::program::compile::authority(
        &engine,
        r#"
use res::{bump, darker, make, Shade};
pub fn run() -> i64 {
    let failed: Result<i64, String> = Err(String::from("abc"));
    let shade: Result<Shade, bool> = darker(Ok(make()));
    bump(Ok(4)).unwrap() * 10 + bump(failed).unwrap_err().len() as i64
        + if shade.is_ok() && darker(Err(true)).err() == Some(false) { 100 } else { 0 }
}
"#,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let mut runtime = rawr_runtime::host::runtime::Builder::new(result_facade());
    runtime
        .bind("res::bump", |args| {
            let value =
                rawr_runtime::result::cast::<i64, rawr_runtime::ImmutableString>(args[0].take())
                    .expect("an i64 result");
            Ok(rawr_runtime::result::from(
                value
                    .map(|value| value + 1)
                    .map_err(|error| format!("{error}!")),
            ))
        })
        .unwrap();
    runtime
        .bind("res::darker", |args| {
            let value = rawr_runtime::result::cast::<ResShade, bool>(args[0].take())
                .expect("a shade result");
            Ok(rawr_runtime::result::from(
                value
                    .map(|shade| ResShade(shade.0 - 1))
                    .map_err(|flag| !flag),
            ))
        })
        .unwrap();
    runtime
        .bind("res::make", |_| {
            Ok(rawr_runtime::Dynamic::from(ResShade(9)))
        })
        .unwrap();
    let mut registry = rawr_runtime::host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    let output = authority
        .invoke_bound(&run, &mut [], rawr_runtime::Shared::new(registry))
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(output.as_int().unwrap(), 50 + 4 + 100);

    let mut engine = Engine::new();
    engine.register_host_facade(result_facade()).unwrap();
    let _ = Compiler::new(&engine)
        .compile_executable("use res::bump; pub fn run() -> i64 { bump(Ok(true)).unwrap() }")
        .expect_err("Rust rejects `Result<bool, _>` where `Result<i64, String>` is expected");
}

/// An assignment in parentheses is an expression of type `()`, as an
/// `expr` fragment a macro transcribes is: `1 => (sum += v)`.
#[test]
fn language_parenthesized_assignment_is_unit() {
    let value = run(r#"
        pub fn run() -> i64 {
            let mut sum = 0;
            let v = 3;
            match 1 { 1 => (sum += v), _ => {} }
            let unit: () = (sum *= 2);
            let _ = unit;
            let mut x = 0;
            (x = 5);
            sum * 10 + x
        }
        run()
    "#);
    assert_eq!(value, 65);
}

#[test]
fn language_match_catch_all_binding_arm() {
    let value = run(r#"
        #[derive(Clone, Copy, PartialEq)]
        enum Shape { Dot, Circle(i64), Square(i64) }
        fn area(s: Shape) -> i64 {
            match s {
                Shape::Dot => 0,
                other if other == Shape::Circle(2) => 12,
                other => match other { Shape::Circle(r) => r * r * 3, Shape::Square(w) => w * w, Shape::Dot => -1 },
            }
        }
        fn first(x: Option<i64>) -> i64 {
            match x { Some(v) if v > 10 => v, rest => rest.unwrap_or(0) + 1 }
        }
        fn shown(x: Result<i64, String>) -> String {
            match x { Err(_) => String::from("failed"), whole => format!("{whole:?}") }
        }
        pub fn run() -> i64 {
            area(Shape::Dot) + area(Shape::Circle(2)) * 10 + area(Shape::Circle(1)) * 100
                + area(Shape::Square(3)) * 1000 + first(Some(11)) * 100000 + first(Some(4))
                + first(None) + shown(Ok(5)).len() as i64 * 10000000
        }
        run()
    "#);
    assert_eq!(value, 120 + 300 + 9000 + 1100000 + 5 + 1 + 50000000);
    // Arms after a catch-all never run, and rustc only warns of them.
    let after = run("#[derive(Clone)] enum E { A, B } \
         fn f(e: E) -> i64 { match e { other => 1, E::A => 2 } } \
         fn g(n: i32) -> i64 { match n { v => v as i64, _ => 9 } } \
         pub fn run() -> i64 { f(E::A) * 100 + f(E::B) * 10 + g(4) } run()");
    assert_eq!(after, 114);
    rejected(
        "#[derive(Clone)] enum E { A, B } \
         fn f(e: E) -> i64 { match e { E::A => 1, other => 2 }; other } pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_patterns_literals_ranges_tuples_and_bindings() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        enum Shape { Dot, Circle(f64), Square(i64) }
        fn code(x: Result<i64, i64>) -> i64 {
            match x { Ok(0) => 1, Ok(1 | 2) => 2, Ok(n @ 3..=9) => n * 10, Ok(_) => 3, Err(-1) => 4, Err(_) => 5 }
        }
        fn letter(c: Option<char>) -> i64 {
            match c { Some('a') => 1, Some('b'..='z') => 2, Some(_) => 3, None => 0 }
        }
        fn word(w: Option<&str>) -> i64 {
            match w { Some("x") => 1, Some(other) => other.len() as i64, None => 0 }
        }
        fn owned(w: Option<String>) -> i64 {
            if let Some("hi") = w.as_deref() { 1 } else { 0 }
        }
        fn shape(s: Shape) -> i64 {
            match s { Shape::Circle(1.0) => 1, Shape::Circle(_) => 2, Shape::Square(n @ (4 | 9)) => n, Shape::Square(..=0) => -1, Shape::Square(_) | Shape::Dot => 0 }
        }
        fn pair(p: (i64, Option<i64>)) -> i64 {
            match p { (0, _) => 1, (n, Some(m)) if n == m => 2, (n, Some(m)) => n + m, (_, None) => 3 }
        }
        fn nested(p: ((i64, bool), char)) -> i64 {
            match p { ((a, true), 'y') => a, ((a, false), _) => -a, ((_, true), _) => 0 }
        }
        fn swap((x, y): (i64, i64)) -> (i64, i64) { (y, x) }
        fn digit(n: i64) -> i64 {
            match n { d @ 0..=9 => d, 10..100 => 2, 100.. => 3, _ => -1 }
        }
        pub fn run() -> i64 {
            let ((a, b), mut c) = ((1, 2), 3);
            c += a + b;
            let pairs = vec![(1, 10), (2, 20)];
            let mut total = 0;
            for (i, x) in pairs { total += i * x; }
            let add = |(l, r): (i64, i64)| l + r;
            let firsts = [(5, 'a'), (6, 'b')];
            let mut sum = 0;
            for &(n, _) in firsts.iter() { sum += n; }
            let whole @ (p, q) = (7, 8);
            let (s0, s1) = swap((1, 2));
            code(Ok(0)) + code(Ok(2)) * 10 + code(Ok(5)) * 100 + code(Ok(50)) + code(Err(-1)) + code(Err(7))
                + letter(Some('a')) + letter(Some('q')) * 10 + letter(Some('!')) * 100 + letter(None)
                + word(Some("x")) + word(Some("abcd")) * 10 + word(None) + owned(Some(String::from("hi")))
                + shape(Shape::Circle(1.0)) + shape(Shape::Circle(2.5)) * 10 + shape(Shape::Square(9)) * 100
                + shape(Shape::Square(-3)) + shape(Shape::Dot)
                + pair((0, None)) + pair((4, Some(4))) * 10 + pair((1, Some(5))) * 100 + pair((1, None))
                + nested(((5, true), 'y')) + nested(((6, false), 'n')) + nested(((7, true), 'n'))
                + c + total + add((3, 4)) + sum + whole.0 + p + q + s0 * 10 + s1
                + digit(7) + digit(42) * 10 + digit(500) * 100 + digit(-4)
        }
        run()
    "#);
    let expected = (1 + 2 * 10 + 50 * 100 + 3 + 4 + 5)
        + (1 + 2 * 10 + 3 * 100)
        + (1 + 4 * 10 + 1)
        + (1 + 2 * 10 + 9 * 100 - 1)
        + (1 + 2 * 10 + 6 * 100 + 3)
        + (5 - 6)
        + 6
        + 50
        + 7
        + 11
        + 7
        + 7
        + 8
        + 21
        + (7 + 2 * 10 + 3 * 100 - 1);
    assert_eq!(value, expected);
    // Rust's rules: exhaustiveness, refutability, one type per pattern.
    let missing = rejected(
        "fn f(x: Option<i64>) -> i64 { match x { Some(0) => 0, None => 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(
        missing.contains("`Some(i64::MIN..=-1_i64)` and `Some(1_i64..=i64::MAX)` not covered"),
        "{missing}"
    );
    let tuple = rejected(
        "fn f(p: (bool, bool)) -> i64 { match p { (true, _) => 0, (false, true) => 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(tuple.contains("`(false, false)` not covered"), "{tuple}");
    rejected("pub fn run() -> i64 { let Some(x) = Some(1); x } run()");
    rejected("fn f(x: Option<i64>) -> i64 { match x { Some('a') => 0, _ => 1 } } pub fn run() -> i64 { 0 } run()");
    rejected("fn f(x: Option<i64>) -> i64 { match x { Some(a) | None => 0 } } pub fn run() -> i64 { 0 } run()");
    rejected(
        "fn f(x: i64) -> i64 { match x { 9..=1 => 0, _ => 1 } } pub fn run() -> i64 { 0 } run()",
    );
    rejected("pub fn run() -> i64 { let (a, b) = (1, 2, 3); a } run()");
    rejected("pub fn run() -> i64 { let &x = 1; x } run()");
    // A string literal is a `&str`, never a `String`: rustc's E0308,
    // expected `String`, found `&str`.
    let owned = rejected(
        r#"fn f(w: Option<String>) -> i64 { if let Some("hi") = w { 1 } else { 0 } } pub fn run() -> i64 { 0 } run()"#,
    );
    assert!(owned.contains("expected `String`, found `&str`"), "{owned}");
}

#[test]
fn language_constructors_as_values_and_turbofish() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        enum Shape { Dot, Circle(i64), Rect(i64, i64) }
        fn area(s: Shape) -> i64 {
            match s { Shape::Dot => 0, Shape::Circle(r) => r * r, Shape::Rect(w, h) => w * h }
        }
        fn double(n: i64) -> i64 { n * 2 }
        pub fn run() -> i64 {
            let some = Some(3).map(Some);
            let circle = Some(4).map(Shape::Circle);
            let rect = Shape::Rect;
            let ok: Result<i64, String> = Some(5).ok_or(String::from("none")).map(double);
            let wrapped = Ok::<i64, String>(6);
            let none = None::<i64>;
            let err = Err::<i64, i64>(7);
            let wrap: fn(i64) -> Option<i64> = Some;
            let made = wrap(8);
            let e = Some(9).map(Err).unwrap();
            let failed: Result<i64, i64> = e;
            let shapes = vec![Shape::Dot, Shape::Circle(2)];
            some.unwrap().unwrap() + area(circle.unwrap()) * 10 + area(rect(2, 3)) * 100
                + ok.unwrap() * 1000 + wrapped.unwrap() * 10000 + none.unwrap_or(1)
                + err.unwrap_err() + made.unwrap() + failed.unwrap_err() + area(shapes[1])
        }
        run()
    "#);
    assert_eq!(value, 3 + 160 + 600 + 10000 + 60000 + 1 + 7 + 8 + 9 + 4);
    rejected("pub fn run() -> i64 { let x = Ok::<i64, String>(true); 0 } run()");
    rejected("pub fn run() -> i64 { let x = None::<i64, i64>; 0 } run()");
    rejected("pub fn run() -> i64 { Some(1).map(Some).unwrap() } run()");
}

#[test]
fn language_from_into_and_question_mark() {
    let value = run(r#"
        #[derive(Debug, PartialEq)]
        enum AppError { Parse(String), Range(i64), Empty }
        impl From<String> for AppError {
            fn from(message: String) -> Self { AppError::Parse(message) }
        }
        impl From<i64> for AppError {
            fn from(n: i64) -> AppError { AppError::Range(n) }
        }
        struct Meters { value: i64 }
        impl From<i64> for Meters {
            fn from(value: i64) -> Self { Meters { value } }
        }
        impl Meters {
            fn double(&self) -> i64 { self.value * 2 }
        }
        fn parse(text: &str) -> Result<i64, String> {
            if text.len() > 2 { Err(String::from("long")) } else { Ok(text.len() as i64) }
        }
        fn check(n: i64) -> Result<i64, i64> { if n > 5 { Err(n) } else { Ok(n) } }
        fn run_all(text: &str) -> Result<i64, AppError> {
            let n = parse(text)?;
            let m = check(n * 3)?;
            if m == 0 { Err(AppError::Empty) } else { Ok(m) }
        }
        fn code(r: Result<i64, AppError>) -> i64 {
            match r {
                Ok(v) => v,
                Err(AppError::Parse(m)) => 100 + m.len() as i64,
                Err(AppError::Range(n)) => 200 + n,
                Err(AppError::Empty) => 300,
            }
        }
        fn length(m: Meters) -> i64 { m.value }
        pub fn run() -> i64 {
            let meters: Meters = 5.into();
            let direct = Meters::from(7);
            let error: AppError = String::from("x").into();
            let wrapped: Result<i64, AppError> = Err(4.into());
            let same: i64 = 3.into();
            code(run_all("a")) + code(run_all("abc")) * 10 + code(run_all("ab")) * 1000
                + meters.double() * 100000 + direct.value * 1000000 + length(9.into()) * 10000000
                + if error == AppError::Parse(String::from("x")) { 100000000 } else { 0 }
                + code(wrapped) + same
        }
        run()
    "#);
    assert_eq!(
        value,
        3 + 1040 + 206000 + 1000000 + 7000000 + 90000000 + 100000000 + 204 + 3
    );
    // Rust's rules: a conversion needs its `impl From`.
    rejected("struct M { v: i64 } pub fn run() -> i64 { let m: M = 5.into(); m.v } run()");
    rejected(
        "struct M { v: i64 } impl From<i64> for M { fn from(v: i64) -> M { M { v } } } \
         pub fn run() -> i64 { let m: M = true.into(); m.v } run()",
    );
    rejected(
        "struct M { v: i64 } impl From<i64> for M { fn from(v: bool) -> M { M { v: 1 } } } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "struct M { v: i64 } impl Hash for M { fn hash(&self) -> i64 { 1 } } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "fn f() -> Result<i64, bool> { Ok(1) } fn g() -> Result<i64, String> { Ok(f()?) } \
         pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_vec_in_signatures_fields_and_payloads() {
    let value = run(r#"
        #[derive(Clone, Debug, Default, PartialEq)]
        struct Bag { items: Vec<i64>, names: Vec<String> }
        #[derive(Clone)]
        enum Event { Batch(Vec<i64>), Nothing }
        fn total(v: &Vec<i64>) -> i64 {
            let mut t = 0;
            for x in v.iter() { t += *x; }
            t
        }
        fn first(v: Vec<i64>) -> Option<i64> { if v.is_empty() { None } else { Some(v[0]) } }
        fn evens(n: i64) -> Vec<i64> {
            let mut out = Vec::new();
            for i in 0..n { if i % 2 == 0 { out.push(i); } }
            out
        }
        fn size(e: Event) -> i64 { match e { Event::Batch(v) => v.len() as i64, Event::Nothing => 0 } }
        pub fn run() -> i64 {
            let bag = Bag { items: vec![1, 2, 3], names: vec![String::from("a")] };
            let empty = Bag::default();
            let copy = bag.clone();
            total(&bag.items) + first(evens(5)).unwrap() * 10 + evens(7).len() as i64 * 100
                + size(Event::Batch(vec![4, 5])) * 1000 + size(Event::Nothing)
                + empty.items.len() as i64 * 10000 + if copy == bag { 100000 } else { 0 }
                + bag.names.len() as i64 * 1000000
        }
        run()
    "#);
    assert_eq!(value, (6 + 400 + 2000) + 100000 + 1000000);
    rejected("fn f(v: Vec<i64>) -> i64 { v.len() } pub fn run() -> i64 { f(vec![true]) } run()");
    rejected("struct S { v: Vec<i64, i64> } pub fn run() -> i64 { 0 } run()");
}

#[test]
fn language_generic_functions() {
    let value = run(r#"
        #[derive(Clone, Debug, PartialEq)]
        enum Tone { Warm, Cool }
        fn first<T: Clone>(v: &Vec<T>) -> Option<T> {
            if v.is_empty() { None } else { Some(v[0].clone()) }
        }
        fn same<T: PartialEq>(a: T, b: T) -> bool { a == b }
        fn show<T: std::fmt::Debug>(x: T) -> String { format!("<{:?}>", x) }
        fn swap<A, B>((a, b): (A, B)) -> (B, A) { (b, a) }
        fn id<T>(x: T) -> T { x }
        fn count<T>(v: Vec<T>) -> i64 where T: Clone { v.len() as i64 }
        fn wrap<T>(x: T) -> Vec<T> { vec![x] }
        pub fn run() -> i64 {
            let a = first(&vec![3, 4]).unwrap();
            let s = first(&vec![String::from("xy")]).unwrap();
            let none: Option<i64> = first(&Vec::new());
            let (n, t) = swap((true, 5));
            let f = id::<i64>(7);
            let tone = first(&vec![Tone::Cool]).unwrap();
            let shown = show(Some(Tone::Warm));
            a + s.len() as i64 * 10 + n * 100 + f * 1000 + count(vec![1, 2, 3]) * 10000
                + wrap(4)[0] * 2 * 100000
                + if same(1, 1) && !same(String::from("a"), String::from("b")) && t
                    && same(tone, Tone::Cool) && none.is_none() { 1000000 } else { 0 }
                + shown.len() as i64 * 10000000
        }
        run()
    "#);
    assert_eq!(
        value,
        3 + 20 + 500 + 7000 + 30000 + 800000 + 1000000 + "<Some(Warm)>".len() as i64 * 10000000
    );
    // Rust's rules: bounds hold at each use and limit the body.
    let unbounded =
        rejected("fn eq<T>(a: T, b: T) -> bool { a == b } pub fn run() -> i64 { 0 } run()");
    assert!(
        unbounded.contains("binary operation `==` cannot be applied to type `T`"),
        "{unbounded}"
    );
    rejected("fn dup<T>(a: &T) -> T { a.clone() } pub fn run() -> i64 { 0 } run()");
    let missing = rejected(
        "struct Plain { v: i64 } fn dup<T: Clone>(a: &T) -> T { a.clone() } \
         pub fn run() -> i64 { dup(&Plain { v: 1 }).v } run()",
    );
    assert!(missing.contains("Clone"), "{missing}");
    rejected("fn id<T>(x: T) -> i64 { x } pub fn run() -> i64 { id(1) } run()");
    rejected("fn id<T>(x: T) -> T { x } pub fn run() -> i64 { let s: String = id(1); 0 } run()");
    rejected("fn id<T>(x: T) -> T { x } pub fn run() -> i64 { id::<i64, i64>(1) } run()");
    rejected("fn f<T: Hasher>(x: T) -> i64 { 0 } pub fn run() -> i64 { 0 } run()");
}

#[test]
fn language_generic_structs_enums_and_impls() {
    let value = run(r#"
        #[derive(Clone, Debug, PartialEq)]
        struct Pair<T> { a: T, b: T }
        #[derive(Clone, Debug)]
        enum Tree<T> { Leaf(T), Node(Vec<Tree<T>>), Empty }
        impl<T: Clone> Pair<T> {
            fn new(a: T, b: T) -> Self { Pair { a, b } }
            fn first(&self) -> T { self.a.clone() }
            fn swap(self) -> Pair<T> { Pair { a: self.b, b: self.a } }
            fn paired<U>(&self, other: U) -> (T, U) { (self.b.clone(), other) }
        }
        fn sum(t: &Tree<i64>) -> i64 {
            match t {
                Tree::Leaf(v) => *v,
                Tree::Node(children) => { let mut s = 0; for c in children.iter() { s += sum(c); } s }
                Tree::Empty => 0,
            }
        }
        fn leaves<T>(t: Tree<T>) -> i64 { match t { Tree::Leaf(_) => 1, Tree::Node(c) => c.len() as i64, Tree::Empty => 0 } }
        fn opt(o: &Option<i64>) -> i64 { match o { Some(v) => *v, None => 0 } }
        pub fn run() -> i64 {
            let p = Pair { a: 1, b: 2 };
            let q = Pair::new(String::from("x"), String::from("yy"));
            let t = Tree::Node(vec![Tree::Leaf(3), Tree::Leaf(4), Tree::Empty]);
            let r: Pair<i64> = p.clone().swap();
            let (_, lengths) = q.paired(2);
            let shown = format!("{:?}", p);
            let leaf = Some(5).map(Tree::Leaf);
            p.a + p.first() * 10 + q.swap().a.len() as i64 * 100 + sum(&t) * 1000 + leaves(t) * 10000
                + r.a * 100000 + if p == (Pair { a: 1, b: 2 }) { 1000000 } else { 0 }
                + shown.len() as i64 * 10000000 + lengths * 1000000000 + leaves(leaf.unwrap())
                + opt(&Some(6)) * 10000000000
        }
        run()
    "#);
    assert_eq!(
        value,
        1 + 10 + 200 + 7000 + 30000 + 200000 + 1000000 + 190000000 + 2000000000 + 1 + 60000000000
    );
    // Rust's rules: arity, one type per parameter, bounds on derives.
    let arity = rejected(
        "struct Pair<T> { a: T } struct S { p: Pair<i64, i64> } pub fn run() -> i64 { 0 } run()",
    );
    assert!(arity.contains("Pair"), "{arity}");
    rejected("struct Pair<T> { a: T } fn f(p: Pair) -> i64 { 0 } pub fn run() -> i64 { 0 } run()");
    rejected("struct Pair<T> { a: T, b: T } pub fn run() -> i64 { let p = Pair { a: 1, b: true }; 0 } run()");
    rejected("struct Pair<T> { a: T } pub fn run() -> i64 { let p: Pair<i64> = Pair { a: true }; 0 } run()");
    let derive = rejected(
        "#[derive(PartialEq)] struct Pair<T> { a: T } struct Plain { v: i64 } \
         pub fn run() -> i64 { if Pair { a: Plain { v: 1 } } == Pair { a: Plain { v: 1 } } { 1 } else { 0 } } run()",
    );
    let _ = derive;
    // An inherent method whose impl bound the receiver misses is rustc's
    // E0599, with the unmet bound in its labels and note (#2504).
    let source = "struct Pair<T> { a: T } impl<T: Clone> Pair<T> { fn get(&self) -> T { self.a.clone() } } \
         struct Plain { v: i64 } pub fn run() -> i64 { let p = Pair { a: Plain { v: 1 } }; p.get().v } run()";
    let error = Compiler::new(&Engine::new())
        .compile(source)
        .map(|_| ())
        .expect_err("Rust rejects this program");
    let evidence = rawr_runtime::diagnostic::Source::new("main.rs", source)
        .expect("a test source has an identity");
    let bound = rawr_runtime::diagnostic::render(
        &error.report(evidence).expect("the error is in the source"),
    );
    assert!(bound.contains("error[E0599]"), "{bound}");
    assert!(bound.contains("`Plain: Clone`"), "{bound}");
}

#[test]
fn language_explicit_return() {
    let value = run(r#"
        struct Counter { n: i64 }
        impl Counter {
            fn capped(&self, cap: i64) -> i64 {
                if self.n > cap { return cap; }
                self.n
            }
        }
        fn first_even(values: Vec<i64>) -> Option<i64> {
            for v in values {
                if v % 2 == 0 { return Some(v); }
            }
            None
        }
        fn sign(n: i64) -> i64 {
            match n {
                0 => return 0,
                n if n < 0 => { return -1; }
                _ => {}
            }
            loop { return 1; }
        }
        fn nothing(n: i64) {
            if n > 0 { return; }
            return
        }
        pub fn run() -> i64 {
            let early = |x: i64| { if x > 10 { return 10; } x * 2 };
            let annotated = |x: i64| -> i64 { return x + 1; };
            nothing(3);
            let c = Counter { n: 50 };
            c.capped(20) + first_even(vec![3, 5, 8, 9]).unwrap() + sign(-4) + sign(0)
                + sign(9) + early(3) + early(30) + annotated(1)
        }
        run()
    "#);
    assert_eq!(value, (20 + 8 - 1) + 1 + 6 + 10 + 2);
    rejected("pub fn run() -> i64 { return \"no\"; } run()");
    rejected("pub fn run() -> i64 { if true { return; } 1 } run()");
    rejected("fn f(n: i64) { return n; } pub fn run() -> i64 { f(1); 0 } run()");
    rejected("pub fn run() -> i64 { let f = |x: i64| -> i64 { return true; }; f(1) } run()");
}

/// A function type whose output closes its generic list by `>>` in an
/// item header, as harfrust's `Option<fn(&T) -> Box<dyn Any>>` field, a
/// `dyn Fn` and an `Fn` bound in a generic list do.
#[test]
fn language_fn_types_whose_output_closes_a_generic_list() {
    let value = run(r#"
        struct Shaper { create: Option<fn(i64) -> Box<i64>>, each: Vec<Box<dyn Fn(i64) -> Option<i64>>> }
        fn made<F: Fn(i64) -> Option<i64>>(f: F) -> i64 { f(1).unwrap() }
        fn boxed(x: i64) -> Box<i64> { Box::new(x + 1) }
        pub fn run() -> i64 {
            let shaper = Shaper { create: Some(boxed), each: vec![Box::new(|x| Some(x * 2))] };
            let created = (shaper.create.unwrap())(1);
            *created + (shaper.each[0])(3).unwrap() + made(|x| Some(x + 9))
        }
        run()
    "#);
    assert_eq!(value, 2 + 6 + 10);
}

#[test]
fn language_fn_types_in_item_headers() {
    let value = run(r#"
        struct Op { name: String, f: fn(i64) -> i64 }
        enum Step { Map(fn(i64) -> i64), Stop }
        fn apply<T, U>(x: T, f: fn(T) -> U) -> U { f(x) }
        fn twice(f: impl Fn(i64) -> i64, x: i64) -> i64 { f(f(x)) }
        fn compose<F>(f: F, x: i64) -> i64 where F: Fn(i64) -> i64 { f(x) + 1 }
        fn by_ref(f: &dyn Fn(i64) -> i64, x: i64) -> i64 { f(x) }
        fn adder() -> fn(i64) -> i64 { |x| x + 100 }
        fn inc(x: i64) -> i64 { x + 1 }
        impl Op {
            fn run(&self, x: i64) -> i64 { (self.f)(x) }
        }
        pub fn run() -> i64 {
            let op = Op { name: "inc".to_string(), f: inc };
            let step = Step::Map(|x| x * 3);
            let mapped = match step { Step::Map(g) => g(2), Step::Stop => 0 };
            let len = apply(true, |b: bool| if b { 3 } else { 0 });
            let k = 5;
            op.run(1) + mapped + len + apply(4, inc) + twice(|x| x * k, 1)
                + compose(inc, 1) + by_ref(&inc, 10) + adder()(1)
        }
        run()
    "#);
    assert_eq!(value, 2 + 6 + 3 + 5 + 25 + 3 + 11 + 101);
    rejected(
        "fn apply(f: fn(i64) -> i64) -> i64 { f(true) } pub fn run() -> i64 { apply(|x| x) } run()",
    );
    rejected("fn apply(f: fn(i64) -> i64) -> i64 { f(1) } pub fn run() -> i64 { apply(|x: bool| 1) } run()");
    rejected("#[derive(PartialEq)] struct S { f: fn() } pub fn run() -> i64 { 0 } run()");
    // `impl Clone` is an anonymous generic parameter, as in Rust; its
    // bound still holds at each call.
    assert_eq!(
        run("fn apply(f: impl Clone) -> i64 { 0 } pub fn run() -> i64 { apply(1) } run()"),
        0
    );
    rejected(
        "struct S; fn apply(f: impl Clone) -> i64 { 0 } pub fn run() -> i64 { apply(S) } run()",
    );
}

#[test]
fn language_script_only_reserved_words_are_names() {
    let value = run(r#"
        struct Config { with: i64, module: i64, public: bool }
        fn with(n: i64) -> i64 { n + 1 }
        fn module(n: i64) -> i64 { n * 2 }
        fn spawn(case: i64, var: i64) -> i64 { case - var }
        pub fn run() -> i64 {
            let config = Config { with: 3, module: 4, public: true };
            let is = with(config.with) + module(config.module);
            let null = spawn(10, 4);
            let (shared, sync, thread, void, nil, package, protected) = (1, 2, 3, 4, 5, 6, 7);
            let total = is + null + shared + sync + thread + void + nil + package + protected;
            if config.public { total } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 4 + 8 + 6 + 28);
}

#[test]
fn language_traits_declarations_and_impls() {
    let value = run(r#"
        trait Shape {
            fn area(&self) -> i64;
            fn name(&self) -> String { "shape".to_string() }
            fn describe(&self) -> String { format!("{} {}", self.name(), self.area()) }
        }
        trait Grow { fn grow(&mut self, by: i64); fn unit() -> Self; }
        struct Circle { r: i64 }
        struct Square { side: i64 }
        enum Blob { Small, Big(i64) }
        impl Circle {
            fn name(&self) -> String { "inherent".to_string() }
        }
        impl Shape for Circle {
            fn area(&self) -> i64 { 3 * self.r * self.r }
        }
        impl Shape for Square {
            fn area(&self) -> i64 { self.side * self.side }
            fn name(&self) -> String { "square".to_string() }
        }
        impl Shape for Blob {
            fn area(&self) -> i64 { match self { Blob::Small => 1, Blob::Big(a) => *a } }
        }
        impl Grow for Square {
            fn grow(&mut self, by: i64) { self.side += by; }
            fn unit() -> Self { Square { side: 1 } }
        }
        pub fn run() -> i64 {
            let c = Circle { r: 2 };
            let mut s = Square { side: 3 };
            s.grow(1);
            let u = Square::unit();
            let shown = c.describe();
            (c.area()) + (s.area()) * 100 + (u.area()) * 10000
                + (Blob::Big(7).area()) * 100000
                + c.name().len() as i64 * 1000000 + s.name().len() as i64 * 100000000
                + Blob::Small.name().len() as i64 * 10000000000
                + shown.len() as i64 * 1000000000000
        }
        run()
    "#);
    assert_eq!(
        value,
        12 + 1600
            + 10000
            + 700000
            + 8000000
            + 600000000
            + 50000000000
            + "shape 12".len() as i64 * 1000000000000
    );
    // Rust's rules: every required item, nothing extra, the trait's signatures.
    let missing = rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } impl Shape for C {} \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing.contains("area"), "{missing}");
    let extra = rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } \
         impl Shape for C { fn area(&self) -> i64 { 1 } fn more(&self) -> i64 { 2 } } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(extra.contains("not a member"), "{extra}");
    let signature = rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } \
         impl Shape for C { fn area(&self) -> bool { true } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(signature.contains("incompatible"), "{signature}");
    rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } \
         impl Shape for C { fn area(self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    rejected("struct C { r: i64 } impl Missing for C {} pub fn run() -> i64 { 0 } run()");
    rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } struct D { r: i64 } \
         impl Shape for C { fn area(&self) -> i64 { 1 } } \
         pub fn run() -> i64 { let d = D { r: 1 }; d.area() } run()",
    );
}

#[test]
fn language_traits_as_generic_bounds() {
    let value = run(r#"
        trait Shape {
            fn area(&self) -> i64;
            fn name(&self) -> String { "shape".to_string() }
            fn scale(&mut self, by: i64);
        }
        trait Label { fn label(&self) -> String; }
        #[derive(Clone)]
        struct Circle { r: i64 }
        #[derive(Clone)]
        struct Square { side: i64 }
        impl Shape for Circle {
            fn area(&self) -> i64 { 3 * self.r * self.r }
            fn scale(&mut self, by: i64) { self.r *= by; }
        }
        impl Shape for Square {
            fn area(&self) -> i64 { self.side * self.side }
            fn name(&self) -> String { "square".to_string() }
            fn scale(&mut self, by: i64) { self.side *= by; }
        }
        impl Label for Square { fn label(&self) -> String { format!("[{}]", self.name()) } }
        fn total<T: Shape>(xs: &Vec<T>) -> i64 {
            let mut sum = 0;
            for x in xs.iter() { sum += x.area(); }
            sum
        }
        fn names<T>(xs: &Vec<T>) -> i64 where T: Shape {
            let mut n = 0;
            for x in xs.iter() { n += x.name().len() as i64; }
            n
        }
        fn grown<T: Shape + Clone>(x: &T, by: i64) -> T { let mut y = x.clone(); y.scale(by); y }
        fn both<T: Shape + Label>(x: T) -> String { format!("{}{}", x.label(), x.area()) }
        fn twice<T: Shape>(x: &T) -> i64 { inner(x) * 2 }
        fn inner<T: Shape>(x: &T) -> i64 { x.area() }
        struct Holder<T: Shape> { item: T }
        impl<T: Shape> Holder<T> { fn area(&self) -> i64 { self.item.area() + 1 } }
        pub fn run() -> i64 {
            let circles = vec![Circle { r: 1 }, Circle { r: 2 }];
            let squares = vec![Square { side: 3 }];
            let big = grown(&Square { side: 2 }, 5);
            let held = Holder { item: Circle { r: 1 } };
            total(&circles) + total(&squares) * 100 + names(&circles) * 10000
                + names(&squares) * 1000000 + big.side * 100000000
                + both(Square { side: 4 }).len() as i64 * 10000000000
                + twice(&Circle { r: 1 }) * 1000000000000
                + held.area() * 100000000000000
        }
        run()
    "#);
    assert_eq!(
        value,
        15 + 900
            + 100000
            + 6000000
            + 1000000000
            + 10 * 10000000000
            + 6 * 1000000000000
            + 4 * 100000000000000
    );
    // Rust's rules: the bound holds at each use, and limits the body.
    let unbound = rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } \
         fn total<T: Shape>(x: &T) -> i64 { x.area() } \
         pub fn run() -> i64 { total(&C { r: 1 }) } run()",
    );
    assert!(unbound.contains("Shape"), "{unbound}");
    rejected(
        "trait Shape { fn area(&self) -> i64; } fn total<T: Shape>(x: &T) -> i64 { x.area() } \
         pub fn run() -> i64 { total(&1) } run()",
    );
    rejected(
        "trait Shape { fn area(&self) -> i64; } fn f<T>(x: &T) -> i64 { x.area() } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "trait Shape { fn area(&self) -> i64; } fn f<T: Shape>(x: &T) -> String { x.area() } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected("fn f<T: Missing>(x: T) -> i64 { 0 } pub fn run() -> i64 { 0 } run()");
}

/// A method of a trait a bound names through a module's path, `update:
/// impl m::UpdateFn<State, Message>`, called on a function item that
/// fills it through the trait's blanket impl over `Fn`, as `iced::run`
/// calls `update.update(&mut state, message)`: rustc finds the method by
/// the bound, so its trait needs no `use`.
#[test]
fn language_a_module_paths_trait_bound_gives_its_method_to_a_function_item() {
    let value = run(r#"
        mod m {
            pub trait UpdateFn<State, Message> {
                fn update(&self, state: &mut State, message: Message);
            }
            impl<T, State, Message> UpdateFn<State, Message> for T
            where
                T: Fn(&mut State, Message),
            {
                fn update(&self, state: &mut State, message: Message) {
                    self(state, message)
                }
            }
        }
        fn fold<State: Default, Message>(
            update: impl m::UpdateFn<State, Message>,
            messages: Vec<Message>,
        ) -> State {
            let mut state = State::default();
            for message in messages {
                update.update(&mut state, message);
            }
            state
        }
        fn bump(value: &mut i64, by: i64) {
            *value += by;
        }
        pub fn run() -> i64 {
            fold(bump, vec![4, 5])
        }
        run()
    "#);
    assert_eq!(value, 9);
}

#[test]
fn language_hand_written_std_trait_impls() {
    let value = run_string(
        r#"
        use std::fmt;
        struct Point { x: i64, y: i64 }
        impl Clone for Point {
            fn clone(&self) -> Self { Point { x: self.x + 100, y: self.y } }
        }
        impl PartialEq for Point {
            fn eq(&self, other: &Self) -> bool { self.x == other.x }
        }
        impl Default for Point {
            fn default() -> Self { Point { x: 7, y: 8 } }
        }
        impl fmt::Debug for Point {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "P<{}", self.x)?;
                write!(f, ",{}>", self.y)
            }
        }
        impl std::fmt::Display for Point {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "({}, {})", self.x, self.y)
            }
        }
        #[derive(Clone, Debug, PartialEq)]
        enum Tag { A, B }
        impl fmt::Display for Tag {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                match self { Tag::A => write!(f, "a"), Tag::B => write!(f, "b") }
            }
        }
        fn show<T: fmt::Display>(x: &T) -> String { format!("[{}]", x) }
        fn same<T: PartialEq>(a: &T, b: &T) -> bool { a == b }
        fn dup<T: Clone>(a: &T) -> T { a.clone() }
        fn dbg<T: fmt::Debug>(a: &T) -> String { format!("{:?}", a) }
        fn shout<T: fmt::Display>(x: T) -> String { x.to_string() }
        pub fn run() -> String {
            let p = Point { x: 1, y: 2 };
            let q = p.clone();
            let d = Point::default();
            let equal = p == Point { x: 1, y: 99 };
            let unequal = p != Point { x: 2, y: 2 };
            format!(
                "{} {} {:?} {} {} {} {} {} {} {} {} {} {} {}",
                p, q, d, equal, unequal, Tag::B, show(&p), show(&Tag::A), show(&5),
                same(&p, &Point { x: 1, y: 0 }), dup(&p).x, dbg(&p), dbg(&Tag::A),
                shout(Point { x: 1, y: 2 }) + &d.to_string()
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "(1, 2) (101, 2) P<7,8> true true b [(1, 2)] [a] [5] true 101 P<1,2> A (1, 2)(7, 8)"
    );
    // Rust's rules: one impl per trait and type, the trait's signature.
    let conflict = rejected(
        "#[derive(Clone)] struct P { x: i64 } impl Clone for P { fn clone(&self) -> Self { P { x: 1 } } } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(conflict.contains("conflicting"), "{conflict}");
    rejected(
        "struct P { x: i64 } impl PartialEq for P { fn eq(&self, other: &Self) -> i64 { 1 } } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "struct P { x: i64 } pub fn run() -> i64 { let s = format!(\"{}\", P { x: 1 }); 0 } run()",
    );
    rejected(
        "fn show<T: std::fmt::Display>(x: T) -> String { format!(\"{}\", x) } struct P { x: i64 } \
         pub fn run() -> i64 { show(P { x: 1 }).len() } run()",
    );
    // `format!` borrows `p` until it has read every argument: a later one
    // that moves it is rustc's E0505.
    let moved = rejected(
        "fn shout<T: std::fmt::Display>(x: T) -> String { x.to_string() } \
         pub fn run() -> i64 { let p = String::from(\"a\"); format!(\"{} {}\", p, shout(p)).len() as i64 } \
         run()",
    );
    assert!(
        moved.contains("E0505") || moved.contains("borrowed"),
        "{moved}"
    );
}

#[test]
fn language_generic_default() {
    let value = run_string(
        r#"
        #[derive(Debug, Default)]
        struct Config { size: i64, name: String }
        #[derive(Debug)]
        struct Seed { n: i64 }
        impl Default for Seed { fn default() -> Self { Seed { n: 42 } } }
        fn fresh<T: Default>() -> T { T::default() }
        fn pair<T: Default + Clone>(x: &T) -> (T, T) { (x.clone(), T::default()) }
        fn forward<U: Default>() -> U { fresh::<U>() }
        fn or_default<T: Default>(o: Option<T>) -> T { match o { Some(v) => v, None => T::default() } }
        struct Stack<T> { items: Vec<T> }
        impl<T: Default + Clone> Stack<T> {
            fn top(&self) -> T { if self.items.is_empty() { T::default() } else { self.items[0].clone() } }
        }
        pub fn run() -> String {
            let n: i64 = fresh();
            let s: String = fresh();
            let c: Config = fresh();
            let seed = forward::<Seed>();
            let (a, b) = pair(&7);
            let v: Vec<i64> = fresh();
            let o: Option<bool> = fresh();
            let made: fn() -> Seed = fresh;
            let empty: Stack<i64> = Stack { items: Vec::new() };
            format!("{} [{}] {:?} {:?} {} {} {} {:?} {} {} {}",
                n, s, c, seed, a, b, v.len(), o, made().n, or_default::<i64>(None), empty.top())
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "0 [] Config { size: 0, name: \"\" } Seed { n: 42 } 7 0 0 None 42 0 0"
    );
    let unbounded = rejected("fn f<T>() -> T { T::default() } pub fn run() -> i64 { 0 } run()");
    assert!(unbounded.contains("Default"), "{unbounded}");
    rejected(
        "struct P { x: i64 } fn f<T: Default>() -> T { T::default() } \
         pub fn run() -> i64 { let p: P = f(); p.x } run()",
    );
}

/// `T::default` and a bound trait's `T::make` named as values, as iced's
/// `run` hands `State::default` to `application`, at `()`, a number and a
/// struct.
#[test]
fn language_generic_parameter_function_as_value() {
    let value = run_string(
        r#"
        trait Make { fn make(n: i64) -> Self; }
        #[derive(Debug, Default)]
        struct Seed { n: i64 }
        impl Make for Seed { fn make(n: i64) -> Self { Seed { n } } }
        fn take<S>(build: impl Fn() -> S) -> S { build() }
        fn fresh<S: Default + std::fmt::Debug>() -> String { format!("{:?}", take(S::default)) }
        fn made<S: Make>(n: i64) -> S { [n].map(S::make).into_iter().next().unwrap() }
        trait Built<S: Default + std::fmt::Debug> {
            fn built(&self) -> String { format!("{:?} {:?}", take(S::default), S::default()) }
        }
        struct Unit;
        impl Built<()> for Unit {}
        impl Built<(u8, bool)> for Seed {}
        pub fn run() -> String {
            let seed: Seed = made(3);
            format!("{} {} {} {} {} {}", fresh::<()>(), fresh::<i64>(), fresh::<Seed>(), seed.n,
                Unit.built(), seed.built())
        }
        run()
    "#,
    );
    assert_eq!(value, "() 0 Seed { n: 0 } 3 () () (0, false) (0, false)");
}

#[test]
fn language_box() {
    let value = run(r#"
        #[derive(Debug, Clone, PartialEq)]
        struct Point { x: i64, y: i64 }
        impl Point {
            fn sum(&self) -> i64 { self.x + self.y }
            fn bump(&mut self) { self.x += 1; }
        }
        enum List { Cons(i64, Box<List>), Nil }
        fn total(list: &List) -> i64 {
            match list { List::Cons(v, rest) => *v + total(rest), List::Nil => 0 }
        }
        fn make(n: i64) -> Box<Point> { Box::new(Point { x: n, y: 1 }) }
        struct Holder { inner: Box<Point> }
        pub fn run() -> i64 {
            let b = Box::new(5);
            let n = *b + 1;
            let mut p = make(2);
            p.bump();
            let list = List::Cons(1, Box::new(List::Cons(2, Box::new(List::Nil))));
            let h = Holder { inner: Box::new(Point { x: 7, y: 20 }) };
            let q: Box<Point> = p.clone();
            let same = q == p && format!("{:?}", q) == "Point { x: 3, y: 1 }";
            let f: Box<dyn Fn(i64) -> i64> = Box::new(|x| x * 2);
            let unboxed: Point = *h.inner;
            n + p.sum() * 10 + total(&list) * 100 + h.inner.x * 1000
                + (if same { 10000 } else { 0 }) + f(4) * 100000 + unboxed.y * 1000000
        }
        run()
    "#);
    assert_eq!(value, 6 + 40 + 300 + 7000 + 10000 + 800000 + 20000000);
    // Rust's rules: `Box<T>` is its own type.
    rejected("pub fn run() -> i64 { let b: Box<i64> = 5; 0 } run()");
    rejected("pub fn run() -> i64 { let x: i64 = Box::new(5); x } run()");
    rejected("fn f(b: Box<i64>) -> i64 { b + 1 } pub fn run() -> i64 { f(Box::new(1)) } run()");
}

#[test]
fn language_trait_objects() {
    let value = run_string(
        r#"
        trait Shape {
            fn area(&self) -> i64;
            fn name(&self) -> String { "shape".to_string() }
            fn scale(&mut self, by: i64);
        }
        struct Circle { r: i64 }
        struct Square { side: i64 }
        impl Shape for Circle {
            fn area(&self) -> i64 { 3 * self.r * self.r }
            fn scale(&mut self, by: i64) { self.r *= by; }
        }
        impl Shape for Square {
            fn area(&self) -> i64 { self.side * self.side }
            fn name(&self) -> String { "square".to_string() }
            fn scale(&mut self, by: i64) { self.side *= by; }
        }
        fn describe(s: &dyn Shape) -> String { format!("{}:{}", s.name(), s.area()) }
        fn total(shapes: &Vec<Box<dyn Shape>>) -> i64 {
            let mut sum = 0;
            for s in shapes.iter() { sum += s.area(); }
            sum
        }
        fn biggest(a: Box<dyn Shape>, b: Box<dyn Shape>) -> Box<dyn Shape> {
            if a.area() > b.area() { a } else { b }
        }
        fn pick(square: bool) -> Box<dyn Shape> {
            if square { return Box::new(Square { side: 5 }); }
            Box::new(Circle { r: 1 })
        }
        struct Scene { shapes: Vec<Box<dyn Shape>> }
        pub fn run() -> String {
            let c = Circle { r: 2 };
            let r: &dyn Shape = &c;
            let shapes: Vec<Box<dyn Shape>> = vec![Box::new(Circle { r: 1 }), Box::new(Square { side: 3 })];
            let mut b: Box<dyn Shape> = Box::new(Square { side: 2 });
            b.scale(3);
            let scene = Scene { shapes: vec![Box::new(Square { side: 2 }), pick(false)] };
            format!("{} {} {} {} {} {} {}", describe(r), describe(&Square { side: 1 }), total(&shapes),
                b.area(), biggest(Box::new(Circle { r: 3 }), pick(true)).name(),
                total(&vec![pick(false), pick(true)]), total(&scene.shapes))
        }
        run()
    "#,
    );
    assert_eq!(value, "shape:12 square:1 12 36 shape 28 7");
    // Rust's rules: the trait must be implemented and dyn compatible.
    let missing = rejected(
        "trait Shape { fn area(&self) -> i64; } struct D { x: i64 } \
         pub fn run() -> i64 { let s: &dyn Shape = &D { x: 1 }; 0 } run()",
    );
    assert!(missing.contains("Shape"), "{missing}");
    let generic = rejected(
        "trait T { fn f<U>(&self, u: U) -> i64; } fn g(x: &dyn T) -> i64 { 0 } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(generic.contains("dyn compatible"), "{generic}");
    let returns_self = rejected(
        "trait T { fn make(&self) -> Self; } \
         pub fn run() -> i64 { let v: Vec<Box<dyn T>> = Vec::new(); 0 } run()",
    );
    assert!(returns_self.contains("dyn compatible"), "{returns_self}");
    let no_self = rejected(
        "trait T { fn new() -> i64; } struct S { b: Box<dyn T> } pub fn run() -> i64 { 0 } run()",
    );
    assert!(no_self.contains("dyn compatible"), "{no_self}");
    rejected("pub fn run() -> i64 { let s: &dyn Missing = &1; 0 } run()");
    rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } \
         impl Shape for C { fn area(&self) -> i64 { 1 } } \
         fn f(b: Box<dyn Shape>) -> i64 { let c = b.clone(); 0 } pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "trait Shape { fn area(&self) -> i64; } struct C { r: i64 } \
         impl Shape for C { fn area(&self) -> i64 { 1 } } \
         fn f(b: &dyn Shape) -> i64 { b.r } pub fn run() -> i64 { f(&C { r: 1 }) } run()",
    );
}

/// A std trait's object, as rustc reads one (#1251): `Box<dyn Error>` that
/// `?` converts a `parse` error into, `&dyn Debug` of a derive and of a
/// builtin, `&dyn Display` of the program's impl, and a `Vec<Box<dyn
/// Display>>` of mixed values, without the program implementing `Error`.
#[test]
fn language_std_trait_objects() {
    let source = r##"
use std::error::Error;
use std::fmt::{self, Debug, Display};

#[derive(Debug)]
struct Point { x: i32 }
struct Tag(i32);
impl Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "#{}", self.0) }
}

fn parsed(text: &str) -> Result<i32, Box<dyn Error>> { Ok(text.parse()?) }
fn debug(value: &dyn Debug) -> String { format!("{value:?}") }
fn display(value: &dyn Display) -> String { format!("{value}") }

fn main() {
    println!("{:?}", parsed("4"));
    match parsed("x") {
        Ok(value) => println!("{value}"),
        Err(error) => println!("{error} {}", error.source().is_none()),
    }
    println!("{} {}", debug(&Point { x: 1 }), debug(&3));
    println!("{} {}", display(&Tag(2)), display(&"s"));
    let shown: Vec<Box<dyn Display>> = vec![Box::new(Tag(5)), Box::new(6), Box::new("seven")];
    for value in &shown {
        println!("{value}");
    }
    let texts: Vec<String> = shown.iter().map(|value| value.to_string()).collect();
    let debugs: Vec<Box<dyn std::fmt::Debug>> = vec![Box::new(Point { x: 8 }), Box::new(Some(9))];
    println!("{} {debugs:?}", texts.join(","));
}
main();
"##;
    assert_eq!(
        printed(source),
        "Ok(4)\ninvalid digit found in string true\nPoint { x: 1 } 3\n#2 s\n#5\n6\nseven\n\
         #5,6,seven [Point { x: 8 }, Some(9)]\n"
    );
}

/// An array or `vec!` literal coerces each element to the trait object its
/// expected element type is (#1285): `&[&A, &B]` to a `&[&dyn Named]`
/// parameter, `&[Box::new(1), Box::new("s")]` to a `&[Box<dyn Display>]`
/// one, a `vec!` to a `Vec<Box<dyn Display>>` one, `vec![Box::new(A),
/// Box::new(B)]` returned as a `Vec<Box<dyn Named>>`, and `Rc` and `&dyn`
/// elements under a `let`. rustc prints `a b`, `1 s`, `2` and `a b a b`.
#[test]
fn language_literal_elements_coerce_to_trait_objects() {
    let source = r#"
use std::fmt::Display;
use std::rc::Rc;

trait Named { fn name(&self) -> String; }
struct A;
struct B;
impl Named for A { fn name(&self) -> String { "a".to_string() } }
impl Named for B { fn name(&self) -> String { "b".to_string() } }

fn all(items: &[&dyn Named]) -> String {
    items.iter().map(|item| item.name()).collect::<Vec<_>>().join(" ")
}
fn show(items: &[Box<dyn Display>]) -> String {
    items.iter().map(|item| item.to_string()).collect::<Vec<_>>().join(" ")
}
fn owned(items: Vec<Box<dyn Display>>) -> usize { items.len() }
fn boxed() -> Vec<Box<dyn Named>> { vec![Box::new(A), Box::new(B)] }

fn main() {
    println!("{}", all(&[&A, &B]));
    println!("{}", show(&[Box::new(1), Box::new("s")]));
    println!("{}", owned(vec![Box::new(1), Box::new("s")]));
    let shared: Vec<Rc<dyn Named>> = vec![Rc::new(A), Rc::new(B)];
    let refs: [&dyn Named; 2] = [&B, &A];
    let mut names: Vec<String> = boxed().iter().map(|item| item.name()).collect();
    names.push(shared[0].name());
    names.push(refs[0].name());
    println!("{}", names.join(" "));
}
main();
"#;
    assert_eq!(printed(source), "a b\n1 s\n2\na b a b\n");
    let named = "trait Named { fn name(&self) -> String; } struct A; struct C; \
                 impl Named for A { fn name(&self) -> String { \"a\".to_string() } } \
                 fn all(items: &[&dyn Named]) -> usize { items.len() }";
    // An element whose type doesn't implement the trait is rustc's E0277,
    // `C: Named` is not satisfied.
    let error = rejected_run(&format!(
        "{named} fn main() {{ println!(\"{{}}\", all(&[&A, &C])); }} main();"
    ));
    assert!(
        error.contains("the trait bound `C: Named` is not satisfied"),
        "{error}"
    );
    // A `&Vec` carries no element expectation through its deref to the
    // slice: rustc's E0308, the `Box<{integer}>` elements stay boxed
    // integers.
    let error = rejected_run(
        "use std::fmt::Display; fn show(items: &[Box<dyn Display>]) -> usize { items.len() } \
         fn main() { println!(\"{}\", show(&vec![Box::new(1), Box::new(\"s\")])); } main();",
    );
    assert!(
        error.contains("mismatched types: expected `Box<{integer}>`, found `Box<&str>`"),
        "{error}"
    );
}

#[test]
fn language_generic_trait_functions_without_self() {
    let value = run_string(
        r#"
        trait Shape {
            fn new(size: i64) -> Self;
            fn label() -> String;
            fn area(&self) -> i64;
        }
        struct Circle { r: i64 }
        struct Square { side: i64 }
        impl Shape for Circle {
            fn new(size: i64) -> Self { Circle { r: size } }
            fn label() -> String { "circle".to_string() }
            fn area(&self) -> i64 { 3 * self.r * self.r }
        }
        impl Shape for Square {
            fn new(size: i64) -> Self { Square { side: size } }
            fn label() -> String { "square".to_string() }
            fn area(&self) -> i64 { self.side * self.side }
        }
        fn make<T: Shape>(size: i64) -> T { T::new(size) }
        fn area_of<T: Shape>(size: i64) -> i64 { let x = T::new(size); x.area() }
        fn labels<T: Shape, U>() -> String where U: Shape { format!("{}+{}", T::label(), U::label()) }
        fn forward<T: Shape>(size: i64) -> i64 { area_of::<T>(size) }
        fn in_closure<T: Shape>(sizes: &Vec<i64>) -> i64 {
            let f = |n: i64| T::new(n).area();
            let mut sum = 0;
            for s in sizes.iter() { let n = *s; sum += f(n); }
            sum
        }
        fn defaults<T: Default>() -> Vec<T> {
            let make = || T::default();
            vec![make(), make()]
        }
        pub fn run() -> String {
            let c: Circle = make(2);
            let s = make::<Square>(3);
            let zeros: Vec<i64> = defaults();
            format!("{} {} {} {} {} {} {} {}", c.r, s.side, area_of::<Square>(4),
                labels::<Circle, Square>(), forward::<Circle>(1), in_closure::<Square>(&vec![1, 2]),
                zeros.len(), zeros[1])
        }
        run()
    "#,
    );
    assert_eq!(value, "2 3 16 circle+square 3 5 2 0");
    let unbounded = rejected(
        "trait Shape { fn new(size: i64) -> Self; } fn f<T>() -> T { T::new(1) } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(unbounded.contains("new"), "{unbounded}");
    rejected(
        "trait Shape { fn new(size: i64) -> Self; } fn f<T: Shape>() -> T { T::new() } \
         pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "trait Shape { fn new(size: i64) -> Self; } struct P { x: i64 } \
         fn f<T: Shape>() -> T { T::new(1) } pub fn run() -> i64 { let p: P = f(); p.x } run()",
    );
}

#[test]
fn language_associated_consts() {
    let value = run(r#"
        trait Shape {
            const SIDES: i64;
            const NAME_LEN: i64 = 5;
            fn sides(&self) -> i64 { Self::SIDES }
        }
        struct Triangle { a: i64 }
        struct Square { side: i64 }
        impl Shape for Triangle { const SIDES: i64 = 3; }
        impl Shape for Square { const SIDES: i64 = 4; const NAME_LEN: i64 = 6; }
        impl Square { const ORIGIN: i64 = 100; fn unit() -> Square { Square { side: Square::ORIGIN } } }
        fn corners<T: Shape>(x: &T) -> i64 { T::SIDES * 10 + x.sides() }
        fn closure_sides<T: Shape>() -> i64 { let f = || T::SIDES + T::NAME_LEN; f() }
        pub fn run() -> i64 {
            Triangle::SIDES + Square::SIDES * 10 + corners(&Triangle { a: 1 }) * 100
                + corners(&Square { side: 1 }) * 10000 + Square::unit().side * 1000000
                + closure_sides::<Triangle>() * 1000000000 + Triangle::NAME_LEN * 100000000000
        }
        run()
    "#);
    assert_eq!(
        value,
        3 + 40 + 33 * 100 + 44 * 10000 + 100 * 1000000 + 8 * 1000000000 + 5 * 100000000000
    );
    // Rust's rules: a required const must be given, with the trait's type.
    let missing = rejected(
        "trait Shape { const SIDES: i64; } struct S { x: i64 } impl Shape for S {} \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing.contains("SIDES"), "{missing}");
    rejected(
        "trait Shape { const SIDES: i64; } struct S { x: i64 } \
         impl Shape for S { const SIDES: bool = true; } pub fn run() -> i64 { 0 } run()",
    );
    let object = rejected(
        "trait Shape { const SIDES: i64; } fn f(s: &dyn Shape) -> i64 { 0 } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(object.contains("dyn compatible"), "{object}");
}

#[test]
fn language_operators_lex_as_rust() {
    // `(*`, `*)`, `**`, `--` and `<-` are Rust tokens, not Pascal comments or untyped-script operators.
    let value = run(r#"
        fn f(x: i64) -> i64 { x }
        fn g(x: Option<Option<i64>>) -> Option<i64> { let v = x??; Some(v) }
        # [derive(Clone)]
        struct P { x: i64 }
        pub fn run() -> i64 {
            let a = 3;
            let b = 4;
            let (x, y) = (&a, &b);
            let r = &x;
            let boxed = Box::new(5);
            let neg = if a<-1 { 100 } else { 0 };
            f(*x) + (*x + *y) + (*boxed) + **r + a--b + --a + neg + g(Some(Some(2))).unwrap() + P { x: 1 }.x
        }
        run()
    "#);
    assert_eq!(value, (3 + 7 + 5 + 3 + 7 + 3) + 2 + 1);
}

/// A generic associated type's lifetimes, as iced's `Catalog` declares
/// `type Class<'a>;` and its impls give `type Class<'a> = ..;`, are erased
/// as every lifetime is.
#[test]
fn language_associated_type_lifetimes() {
    let value = run(r#"
        trait Catalog {
            type Class<'a>;
            fn class<'a>(&self) -> Self::Class<'a>;
        }
        struct Theme;
        impl Catalog for Theme {
            type Class<'a> = i64;
            fn class<'a>(&self) -> i64 { 7 }
        }
        pub fn run() -> i64 { Theme.class() }
        run()
    "#);
    assert_eq!(value, 7);
}

#[test]
fn language_associated_types() {
    let shapes = r#"
        trait Shape {
            type Output;
            fn make(&self) -> Self::Output;
        }
        #[derive(Clone)]
        struct Square { side: i64 }
        #[derive(Clone)]
        struct Label { text: String }
        impl Shape for Square {
            type Output = i64;
            fn make(&self) -> Self::Output { self.side * self.side }
        }
        impl Shape for Label {
            type Output = String;
            fn make(&self) -> String { self.text.clone() }
        }
        fn made<T: Shape>(shape: &T) -> T::Output { shape.make() }
        fn qualified<T: Shape>(shape: &T) -> <T as Shape>::Output { made(shape) }
        fn total<T: Shape<Output = i64>>(shape: &T) -> i64 { shape.make() + 1 }
        fn area(square: &Square) -> <Square as Shape>::Output { square.make() }
    "#;
    let value = run(&format!(
        "{shapes}
        pub fn run() -> i64 {{
            let square = Square {{ side: 3 }};
            let label = Label {{ text: String::from(\"abcd\") }};
            let n: i64 = made(&square);
            let text: String = qualified(&label);
            let local: Square::Output = area(&square);
            let m = made(&square) * 1;
            n + total(&square) + text.len() as i64 + local + m
        }}
        run()"
    ));
    assert_eq!(value, 9 + 10 + 4 + 9 + 9);
    // `T::Output` is opaque in a generic body: it is not an i64.
    rejected(&format!(
        "{shapes}
        fn bad<T: Shape>(shape: &T) -> i64 {{ shape.make() }}
        pub fn run() -> i64 {{ bad(&Square {{ side: 1 }}) }} run()"
    ));
    // A bound's equality holds at its use.
    rejected(&format!(
        "{shapes}
        pub fn run() -> i64 {{ total(&Label {{ text: String::new() }}) }} run()"
    ));
    // An impl gives every associated type, with the trait's signature.
    rejected(
        "trait Shape { type Output; fn make(&self) -> Self::Output; }
        struct S;
        impl Shape for S { fn make(&self) -> i64 { 1 } }
        pub fn run() -> i64 { 1 } run()",
    );
    rejected(
        "trait Shape { type Output; fn make(&self) -> Self::Output; }
        struct S;
        impl Shape for S { type Output = String; fn make(&self) -> i64 { 1 } }
        pub fn run() -> i64 { 1 } run()",
    );
}

#[test]
fn language_associated_types_through_generics() {
    let shapes = r#"
        trait Shape {
            type Output;
            fn make(&self) -> Self::Output;
            fn twice(&self) -> (Self::Output, Self::Output) { (self.make(), self.make()) }
        }
        #[derive(Clone)]
        struct Square { side: i64 }
        impl Shape for Square { type Output = i64; fn make(&self) -> i64 { self.side } }
        #[derive(Clone)]
        struct Wrapper<T> { inner: T }
        impl<T: Clone> Shape for Wrapper<T> {
            type Output = T;
            fn make(&self) -> T { self.inner.clone() }
        }
        trait Named { type Name; }
        impl Named for Square { type Name = String; }
        fn made<T: Shape>(shape: &T) -> T::Output { shape.make() }
        fn total<T: Shape<Output = i64>>(shape: &T) -> i64 { shape.make() + 1 }
        fn outer<U: Shape<Output = i64>>(u: &U) -> i64 { total(u) + made(u) }
        fn outer2<U: Shape>(u: &U) -> U::Output { made(u) }
        fn pair<T: Shape>(shape: &T) -> (T::Output, T::Output) { shape.twice() }
        fn keep<T: Shape>(shape: &T) -> Vec<T::Output> { let x: T::Output = shape.make(); vec![x] }
        fn bounded<T>(shape: &T) -> i64 where T: Shape<Output = i64> { shape.make() }
    "#;
    let value = run(&format!(
        "{shapes}
        pub fn run() -> i64 {{
            let square = Square {{ side: 2 }};
            let (a, b) = pair(&square);
            let (c, d) = square.twice();
            let name: <Square as Named>::Name = String::from(\"abc\");
            let nested = Wrapper {{ inner: Square {{ side: 3 }} }};
            made(&Wrapper {{ inner: 5 }}) + outer(&square) + outer2(&square) + a + b + c + d
                + keep(&square)[0] + name.len() as i64 + bounded(&square) + made(&made(&nested))
        }}
        run()"
    ));
    assert_eq!(value, 5 + 5 + 2 + 2 + 2 + 2 + 2 + 2 + 3 + 2 + 3);
    rejected(&format!(
        "{shapes} pub fn run() -> i64 {{ total(&Wrapper {{ inner: String::new() }}) }} run()"
    ));
    // `T::Output` names an associated type of a trait bounding `T`.
    rejected(&format!(
        "{shapes} fn f<T: Clone>(x: &T) -> T::Output {{ x.clone() }} pub fn run() -> i64 {{ 1 }} run()"
    ));
    // An opaque associated type has no capabilities without bounds.
    rejected(&format!(
        "{shapes} fn f<T: Shape>(a: &T) -> bool {{ a.make() == a.make() }} pub fn run() -> i64 {{ 1 }} run()"
    ));
    // A trait with an associated type is not a `dyn` type in Rawr.
    rejected(&format!(
        "{shapes} fn f(x: &dyn Shape) -> i64 {{ 1 }} pub fn run() -> i64 {{ 1 }} run()"
    ));
}

#[test]
fn language_binary_star_star_is_multiply_deref() {
    // Rust has no power operator: `a ** b` is `a * *b`, and powers are methods.
    let value = run(r#"
        pub fn run(a: i64, b: &i64) -> i64 {
            let c = 2;
            let r = &c;
            a ** b + a**r + a.pow(3)
        }
        run(5, &3)
    "#);
    assert_eq!(value, 15 + 10 + 125);
    let float = Compiler::new(&Engine::new())
        .eval::<f64>("pub fn run(x: f64, y: &f64) -> f64 { x.powi(3) + y.powf(0.5) + x ** y } run(2.0, &4.0)")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(float, 8.0 + 2.0 + 8.0);
    rejected("pub fn run(a: i64, b: i64) -> i64 { a ** b } run(2, 3)");
    rejected("pub fn run(a: i64) -> i64 { a.pow(2.0) } run(2)");
    rejected("pub fn run(a: f64) -> f64 { a.pow(2) } run(2.0)");
    // Scripts are Rust too: `**` is never a power operator.
    rejected("let x = 2 ** 3; x");
}

#[test]
fn language_inner_attributes() {
    // Lint attributes are accepted and ignored, as rustc ignores lints it does not know.
    let value = run(r#"#![allow(dead_code, clippy::too_many_lines)]
        #![deny(warnings)]
        #![warn(unused)]
        pub fn run() -> i64 { 7 }
        run()
    "#);
    assert_eq!(value, 7);
    // A shebang on line 1 is skipped; `#![` on line 1 is an attribute.
    assert_eq!(
        run("#!/usr/bin/env rawr\npub fn run() -> i64 { 8 } run()"),
        8
    );
    let error = rejected("#![no_std]\npub fn run() -> i64 { 1 } run()");
    assert!(
        error.contains("unsupported inner attribute `#![no_std]`"),
        "{error}"
    );
    let error = rejected("pub fn run() -> i64 { 1 }\n#![allow(unused)]\nrun()");
    assert!(
        error.contains("only permitted before a file's first item"),
        "{error}"
    );
}

#[test]
fn language_crate_attributes_and_cfg_attr() {
    // The reported file: the marker, then a `cfg_attr` that does not hold
    // under `rawr run`, which builds with debug assertions.
    let value = run(r#"// rawr
        #![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
        pub fn run() -> i64 { 3 }
        run()
    "#);
    assert_eq!(value, 3);
    // Build settings and documentation are ignored; a `cfg_attr` that holds
    // applies its attributes.
    let value = run(r#"//! A crate.
        #![doc = include_str!("README.md")]
        #![windows_subsystem = "windows"]
        #![crate_name = "demo"]
        #![crate_type = "bin"]
        #![recursion_limit = "256"]
        #![type_length_limit = "1048576"]
        #![cfg_attr(debug_assertions, allow(dead_code), doc = "debug")]
        #![cfg_attr(feature = "nightly", feature(never_type))]
        pub fn run() -> i64 { 4 }
        run()
    "#);
    assert_eq!(value, 4);
    // A prelude- or language-changing attribute is refused by name, also
    // when a `cfg_attr` that holds applies it.
    let error = rejected("#![no_main]\npub fn run() -> i64 { 1 } run()");
    assert!(
        error.contains("unsupported inner attribute `#![no_main]`"),
        "{error}"
    );
    let error = rejected(
        "#![cfg_attr(debug_assertions, feature(never_type))]\npub fn run() -> i64 { 1 } run()",
    );
    assert!(
        error.contains("unsupported inner attribute `#![feature]`"),
        "{error}"
    );
    assert!(!error.contains("top of a file"), "{error}");
}

#[test]
fn language_associated_types_keyed_by_trait() {
    // Two traits each give `Square` an `Output`; each projection names its trait.
    let traits = r#"
        trait Shape { type Output; fn make(&self) -> Self::Output; }
        trait Size { type Output; fn size(&self) -> Self::Output; }
        #[derive(Clone)]
        struct Square { side: i64 }
        impl Shape for Square { type Output = i64; fn make(&self) -> Self::Output { self.side } }
        impl Size for Square {
            type Output = String;
            fn size(&self) -> Self::Output { String::from("big") }
        }
        fn made<T: Shape>(shape: &T) -> T::Output { shape.make() }
        fn sized<T: Size>(shape: &T) -> <T as Size>::Output { shape.size() }
        fn both<T: Shape<Output = i64> + Size>(shape: &T) -> i64 { shape.make() + 1 }
    "#;
    let value = run(&format!(
        "{traits}
        pub fn run() -> i64 {{
            let square = Square {{ side: 4 }};
            let text: <Square as Size>::Output = sized(&square);
            let n: <Square as Shape>::Output = made(&square);
            n + text.len() as i64 + both(&square) + square.make()
        }}
        run()"
    ));
    assert_eq!(value, 4 + 3 + 5 + 4);
    // Both bounds declare `Output`: `T::Output` is ambiguous, as in Rust.
    let error = rejected(&format!(
        "{traits} fn f<T: Shape + Size>(x: &T) -> T::Output {{ x.make() }}
        pub fn run() -> i64 {{ 1 }} run()"
    ));
    assert!(
        error.contains("ambiguous") && error.contains("`Shape`") && error.contains("`Size`"),
        "{error}"
    );
    let error = rejected(&format!(
        "{traits} pub fn run() -> i64 {{ let x: Square::Output = 1; x }} run()"
    ));
    assert!(error.contains("ambiguous"), "{error}");
    // `<T as Trait>::Name` names a trait bounding `T`.
    rejected(&format!(
        "{traits} fn f<T: Shape>(x: &T) -> <T as Size>::Output {{ x.make() }}
        pub fn run() -> i64 {{ 1 }} run()"
    ));
}

#[test]
fn language_associated_type_bounds() {
    let shapes = r#"
        trait Area { fn area(&self) -> i64; }
        #[derive(Clone, PartialEq)]
        struct Square { side: i64 }
        impl Area for Square { fn area(&self) -> i64 { self.side * self.side } }
        trait Maker {
            type Output: Clone + PartialEq + Area;
            fn make(&self) -> Self::Output;
        }
        struct Factory { side: i64 }
        impl Maker for Factory {
            type Output = Square;
            fn make(&self) -> Square { Square { side: self.side } }
        }
        fn twice<M: Maker>(maker: &M) -> i64 {
            let made = maker.make();
            let copy = made.clone();
            if copy == made { made.area() + copy.area() } else { 0 }
        }
    "#;
    let value = run(&format!(
        "{shapes} pub fn run() -> i64 {{ twice(&Factory {{ side: 3 }}) }} run()"
    ));
    assert_eq!(value, 18);
    // The impl's type must meet the bounds.
    let error = rejected(
        "trait Maker { type Output: Clone; fn make(&self) -> Self::Output; }
        struct Plain;
        struct Factory;
        impl Maker for Factory { type Output = Plain; fn make(&self) -> Plain { Plain } }
        pub fn run() -> i64 { 1 } run()",
    );
    assert!(error.contains("Clone"), "{error}");
    rejected(&format!(
        "{shapes} struct Bare {{ n: i64 }}
        impl Maker for Bare {{ type Output = i64; fn make(&self) -> i64 {{ 1 }} }}
        pub fn run() -> i64 {{ 1 }} run()"
    ));
    // Without a bound, an associated type has no methods.
    rejected(
        "trait Maker { type Output; fn make(&self) -> Self::Output; }
        fn f<M: Maker>(m: &M) -> bool { let a = m.make(); a.clone() == a }
        pub fn run() -> i64 { 1 } run()",
    );
}

#[test]
fn language_trait_objects_with_auto_traits() {
    // `dyn Shape + Send + Sync + 'static`: auto traits and lifetimes are
    // accepted after the trait, as in Rust.
    let shapes = r#"
        trait Shape { fn area(&self) -> i64; }
        trait Named { fn name(&self) -> String; }
        #[derive(Clone)]
        struct Square { side: i64 }
        impl Shape for Square { fn area(&self) -> i64 { self.side * self.side } }
        impl Named for Square { fn name(&self) -> String { String::from("square") } }
        fn total(shapes: &Vec<Box<dyn Shape + Send + Sync>>) -> i64 {
            let mut sum = 0;
            for shape in shapes { sum += shape.area(); }
            sum
        }
        fn one(shape: &(dyn Shape + Send + 'static)) -> i64 { shape.area() }
    "#;
    let value = run(&format!(
        "{shapes}
        pub fn run() -> i64 {{
            let square = Square {{ side: 3 }};
            let shapes: Vec<Box<dyn Shape + Send + Sync>> = vec![Box::new(square.clone())];
            let local: &(dyn Shape + Sync) = &square;
            let boxed: Box<dyn Shape + std::marker::Send> = Box::new(square.clone());
            total(&shapes) + one(&square) + local.area() + boxed.area()
        }}
        run()"
    ));
    assert_eq!(value, 9 * 4);
    // Two non-auto traits make no trait object in Rust (E0225).
    let error = rejected(&format!(
        "{shapes} fn both(x: &(dyn Shape + Named)) -> i64 {{ 1 }} pub fn run() -> i64 {{ 1 }} run()"
    ));
    assert!(error.contains("E0225"), "{error}");
    let error = rejected(&format!(
        "{shapes} pub fn run() -> i64 {{
            let s = Square {{ side: 1 }};
            let x: &(dyn Shape + Named) = &s;
            1
        }} run()"
    ));
    assert!(
        error.contains("only auto traits can be used as additional traits in a trait object"),
        "{error}"
    );
}

#[test]
fn language_trait_objects_with_associated_types() {
    let shapes = r#"
        trait Shape { type Output; fn make(&self) -> Self::Output; }
        #[derive(Clone)]
        struct Square { side: i64 }
        #[derive(Clone)]
        struct Label { text: String }
        #[derive(Clone)]
        struct Circle { r: i64 }
        impl Shape for Square { type Output = i64; fn make(&self) -> i64 { self.side * self.side } }
        impl Shape for Circle { type Output = i64; fn make(&self) -> i64 { 3 * self.r * self.r } }
        impl Shape for Label { type Output = String; fn make(&self) -> String { self.text.clone() } }
        fn total(shapes: &Vec<Box<dyn Shape<Output = i64>>>) -> i64 {
            let mut sum = 0;
            for shape in shapes { sum += shape.make(); }
            sum
        }
        fn text(shape: &dyn Shape<Output = String>) -> String { shape.make() }
    "#;
    let value = run(&format!(
        "{shapes}
        pub fn run() -> i64 {{
            let shapes: Vec<Box<dyn Shape<Output = i64>>> =
                vec![Box::new(Square {{ side: 2 }}), Box::new(Circle {{ r: 1 }})];
            let label = Label {{ text: String::from(\"abc\") }};
            let one: &dyn Shape<Output = i64> = &Square {{ side: 5 }};
            total(&shapes) + text(&label).len() as i64 + one.make()
        }}
        run()"
    ));
    assert_eq!(value, 4 + 3 + 3 + 25);
    // The type's associated type must be the binding's.
    rejected(&format!(
        "{shapes} pub fn run() -> i64 {{ let l = Label {{ text: String::new() }}; let x: &dyn Shape<Output = i64> = &l; 1 }} run()"
    ));
    // Every associated type is given (E0191), and no other.
    let error = rejected(&format!(
        "{shapes} fn f(x: &dyn Shape) -> i64 {{ 1 }} pub fn run() -> i64 {{ 1 }} run()"
    ));
    assert!(error.contains("E0191"), "{error}");
    rejected(&format!(
        "{shapes} fn f(x: &dyn Shape<Output = i64, Extra = i64>) -> i64 {{ 1 }} pub fn run() -> i64 {{ 1 }} run()"
    ));
    // A binding's value is the call's type.
    rejected(&format!(
        "{shapes} fn f(x: &dyn Shape<Output = String>) -> i64 {{ x.make() }} pub fn run() -> i64 {{ 1 }} run()"
    ));
}

#[test]
fn language_supertraits() {
    let value = run_string(
        r#"
        trait Shape { fn area(&self) -> i64; }
        trait Named: Shape + Clone {
            fn name(&self) -> String;
            fn describe(&self) -> String { format!("{}={}", self.name(), self.area()) }
        }
        trait Labeled: Shape { fn label(&self) -> String; }
        trait A { fn a(&self) -> i64; }
        trait B { fn b(&self) -> i64; }
        trait AB: A + B {}
        trait Container { type Item; const K: i64; fn first(&self) -> Self::Item; fn make(k: i64) -> Self; }
        trait Bag: Container { fn count(&self) -> i64; }
        #[derive(Clone)]
        struct Sq { side: i64 }
        impl Shape for Sq { fn area(&self) -> i64 { self.side * self.side } }
        impl Named for Sq { fn name(&self) -> String { "sq".to_string() } }
        impl Labeled for Sq { fn label(&self) -> String { format!("L{}", self.side) } }
        struct P { x: i64 }
        impl A for P { fn a(&self) -> i64 { self.x } }
        impl B for P { fn b(&self) -> i64 { self.x * 10 } }
        impl AB for P {}
        struct V { items: Vec<i64> }
        impl Container for V {
            type Item = i64;
            const K: i64 = 3;
            fn first(&self) -> i64 { self.items[0] }
            fn make(k: i64) -> V { V { items: vec![k, k] } }
        }
        impl Bag for V { fn count(&self) -> i64 { self.items.len() as i64 } }
        fn twice<T: Named>(t: &T) -> String { format!("{} {}", t.describe(), t.clone().area()) }
        fn both<T: AB>(t: &T) -> i64 { t.a() + t.b() }
        fn head<T: Bag>(t: &T) -> T::Item { t.first() }
        fn build<T: Bag>() -> T { T::make(T::K) }
        fn object(l: &dyn Labeled) -> String {
            let s: &dyn Shape = l;
            format!("{} {} {}", l.label(), l.area(), s.area())
        }
        fn boxed(l: Box<dyn Labeled>) -> Box<dyn Shape> { l }
        pub fn run() -> String {
            let sq = Sq { side: 3 };
            let v: V = build();
            format!("{} | {} | {} | {} {} | {} | {}", twice(&sq), both(&P { x: 2 }), head(&V { items: vec![7] }),
                v.count(), head(&v), object(&sq), boxed(Box::new(Sq { side: 2 })).area())
        }
        run()
    "#,
    );
    assert_eq!(value, "sq=9 9 | 22 | 7 | 2 3 | L3 9 9 | 4");
    // An impl of the subtrait needs each supertrait (E0277).
    let missing = rejected(
        "trait Shape { fn area(&self) -> i64; } trait Named: Shape { fn name(&self) -> i64; } \
         struct C { r: i64 } impl Named for C { fn name(&self) -> i64 { 1 } } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing.contains("Shape"), "{missing}");
    let not_clone = rejected(
        "trait Shape: Clone { fn area(&self) -> i64; } struct C { r: i64 } \
         impl Shape for C { fn area(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(not_clone.contains("Clone"), "{not_clone}");
    let cycle = rejected(
        "trait A: B { fn a(&self) -> i64; } trait B: A { fn b(&self) -> i64; } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(cycle.contains("E0391"), "{cycle}");
    // `Clone` needs `Self: Sized`: such a trait is not dyn compatible.
    let sized = rejected(
        "trait Shape: Clone { fn area(&self) -> i64; } fn f(s: &dyn Shape) -> i64 { 0 } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(sized.contains("dyn compatible"), "{sized}");
    // Upcasting goes to a supertrait only.
    rejected(
        "trait Shape { fn area(&self) -> i64; } trait Labeled { fn label(&self) -> i64; } \
         fn f(l: &dyn Labeled) -> i64 { let s: &dyn Shape = l; 0 } pub fn run() -> i64 { 0 } run()",
    );
    rejected(
        "trait Shape { fn area(&self) -> i64; } trait Named: Shape { fn name(&self) -> i64; } \
         fn f<T: Shape>(t: &T) -> i64 { t.name() } pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_sized_as_a_supertrait_and_a_bound() {
    let value = run(r#"
        trait Space: Sized {
            const LABEL: i64;
            fn new(a: i64) -> Self;
            fn parts(&self) -> [i64; 2];
        }
        trait Named: std::marker::Sized + Space { fn name(&self) -> i64 { self.parts()[1] } }
        #[derive(Clone, Copy)]
        struct P { a: i64 }
        impl Space for P {
            const LABEL: i64 = 100;
            fn new(a: i64) -> Self { P { a } }
            fn parts(&self) -> [i64; 2] { [self.a, self.a * 2] }
        }
        impl Named for P {}
        fn make<C: Space + Copy>(a: i64) -> i64 { let [x, y] = C::new(a).parts(); C::LABEL + x + y }
        fn sized<T: Sized + Named>(t: T) -> i64 { t.name() }
        fn core<T>(t: T) -> i64 where T: core::marker::Sized + Space { t.parts()[0] }
        pub fn run() -> i64 { make::<P>(3) + sized(P { a: 5 }) + core(P { a: 7 }) }
        run()
    "#);
    assert_eq!(value, 100 + 3 + 6 + 10 + 7);
    // `Self: Sized` makes the trait dyn incompatible (E0038).
    let object = rejected(
        "trait Space: Sized { fn a(&self) -> i64; } fn f(s: &dyn Space) -> i64 { 0 } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(object.contains("dyn compatible"), "{object}");
    let inherited = rejected(
        "trait Space: Sized { fn a(&self) -> i64; } trait Named: Space {} \
         fn f(s: &dyn Named) -> i64 { 0 } pub fn run() -> i64 { 0 } run()",
    );
    assert!(inherited.contains("dyn compatible"), "{inherited}");
}

#[test]
fn language_an_inherent_method_before_a_trait_method_out_of_scope() {
    // game_of_life's `self.grid.update(message)`: `Grid`'s inherent
    // `update(&mut self, ..)`, as the trait with the other `update` is not
    // in scope where it is called.
    let source = r#"mod g {
    pub struct G { pub n: i64 }
    impl G { pub fn update(&mut self, x: i64) { self.n += x; } }
    pub trait P { fn update(&self, a: i64, b: i64) -> i64; }
    impl P for G { fn update(&self, a: i64, b: i64) -> i64 { a * b } }
    pub fn both(g: &G) -> i64 { g.update(2, 3) }
}

use g::G;

fn main() {
    let mut s = G { n: 1 };
    s.update(5);
    println!("{} {}", s.n, g::both(&s));
}
"#;
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    let unit = engine.parse_unit(source).unwrap();
    let ast = Compiler::new(&engine)
        .compile_unit(
            unit,
            rawr_runtime::diagnostic::Source::new("play.rs", source).unwrap(),
        )
        .unwrap_or_else(|error| panic!("{error}"));
    engine
        .call_fn::<()>(&mut rawr_runtime::Scope::new(), &ast, "main", ())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(lines.lock().unwrap().as_str(), "6 6\n");
}

#[test]
fn language_generic_traits() {
    let value = run_string(
        r#"
        trait Convert<T> {
            fn convert(&self) -> T;
            fn pair(&self) -> Vec<T> { let x: T = self.convert(); vec![x, self.convert()] }
        }
        struct C { n: i64 }
        struct D { n: i64 }
        struct Holder<T> { v: T }
        impl Convert<i64> for C { fn convert(&self) -> i64 { self.n * 2 } }
        impl Convert<String> for C { fn convert(&self) -> String { format!("c{}", self.n) } }
        impl Convert<i64> for D { fn convert(&self) -> i64 { self.n + 100 } }
        impl<T: Clone> Convert<T> for Holder<T> { fn convert(&self) -> T { self.v.clone() } }
        fn total<U: Convert<i64>>(u: &U) -> i64 { u.convert() + 1 }
        fn label<U>(u: &U) -> String where U: Convert<String> { u.convert() }
        fn show(x: &dyn Convert<String>) -> String { x.convert() }
        fn sum(items: &Vec<Box<dyn Convert<i64>>>) -> i64 {
            let mut s = 0;
            for item in items.iter() { s += item.convert(); }
            s
        }
        pub fn run() -> String {
            let c = C { n: 3 };
            let a: i64 = c.convert();
            let b: String = c.convert();
            let d = D { n: 1 };
            let z = d.convert();
            let h = Holder { v: 7 };
            let items: Vec<Box<dyn Convert<i64>>> = vec![Box::new(C { n: 1 }), Box::new(D { n: 2 }), Box::new(Holder { v: 5 })];
            let p: Vec<String> = c.pair();
            format!("{} {} {} {} {} {} {} {} {} {}", a, b, z + 1, total(&c), total(&d), total(&h),
                label(&c), show(&c), sum(&items), p.len())
        }
        run()
    "#,
    );
    assert_eq!(value, "6 c3 102 7 102 8 c3 c3 109 2");
    let traits = "trait Convert<T> { fn convert(&self) -> T; } struct C { n: i64 } \
                  impl Convert<i64> for C { fn convert(&self) -> i64 { 1 } } \
                  impl Convert<String> for C { fn convert(&self) -> String { \"a\".to_string() } }";
    // Two impls and nothing to choose between them: rustc's E0283, whose
    // code `trait_instance_tests` checks.
    let ambiguous = rejected(&format!(
        "{traits} pub fn run() -> i64 {{ let c = C {{ n: 1 }}; let x = c.convert(); 0 }} run()"
    ));
    assert!(
        ambiguous.contains("multiple `impl`s satisfying `C: Convert<_>` found"),
        "{ambiguous}"
    );
    // No `impl Convert<bool> for C`.
    let missing = rejected(&format!(
        "{traits} fn f<U: Convert<bool>>(u: &U) -> bool {{ u.convert() }} \
         pub fn run() -> i64 {{ f(&C {{ n: 1 }}); 0 }} run()"
    ));
    assert!(missing.contains("Convert"), "{missing}");
    let object = rejected(&format!(
        "{traits} pub fn run() -> i64 {{ let x: &dyn Convert<bool> = &C {{ n: 1 }}; 0 }} run()"
    ));
    assert!(object.contains("Convert"), "{object}");
    // One argument per trait parameter (E0107).
    let arity = rejected(
        "trait Convert<T> { fn convert(&self) -> T; } struct C { n: i64 } \
         impl Convert for C { fn convert(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(arity.contains("Convert"), "{arity}");
    rejected(
        "trait Convert<T> { fn convert(&self) -> T; } fn f<U: Convert>(u: &U) -> i64 { 0 } \
         pub fn run() -> i64 { 0 } run()",
    );
    // The impl's signature is the trait's with its arguments.
    rejected(
        "trait Convert<T> { fn convert(&self) -> T; } struct C { n: i64 } \
         impl Convert<i64> for C { fn convert(&self) -> String { \"\".to_string() } } \
         pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_builtin_runtime_type_keys() {
    use rawr_lower::builtin_type_key;
    use rawr_runtime::Dynamic;
    let keys = [
        builtin_type_key(&Dynamic::from(5_i64)),
        builtin_type_key(&Dynamic::from(1.5_f64)),
        builtin_type_key(&Dynamic::from("text")),
        builtin_type_key(&Dynamic::from(true)),
        builtin_type_key(&Dynamic::from('c')),
        builtin_type_key(&rawr_runtime::option::none()),
        builtin_type_key(&Dynamic::from(rawr_runtime::Array::new())),
        builtin_type_key(&Dynamic::UNIT),
        builtin_type_key(&rawr_runtime::result::ok(Dynamic::UNIT)),
    ];
    assert_eq!(
        keys,
        [-2, -3, -4, -5, -6, -7, -8, -9, -10].map(Some),
        "each builtin type has its witness code as its runtime key"
    );
    // `T::default()` through the same codes, `Box<T>` as `T`.
    let value = run(r#"
        fn make<T: Default>() -> T { T::default() }
        pub fn run() -> i64 {
            let b: Box<i64> = make();
            let s: String = make();
            let n: i64 = *b;
            if s == "" { n + 3 } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 3);
}

#[test]
fn language_trait_impls_on_builtin_types() {
    let value = run(r#"
        trait Shape {
            fn area(&self) -> i64;
            fn twice(&self) -> i64 { self.area() * 2 }
        }
        trait Named: Shape { fn name(&self) -> String; }
        impl Shape for i64 { fn area(&self) -> i64 { *self * *self } }
        impl Named for i64 { fn name(&self) -> String { "int".to_string() } }
        impl Shape for String { fn area(&self) -> i64 { self.len() as i64 } }
        impl<T: Shape> Shape for Vec<T> {
            fn area(&self) -> i64 {
                let mut total = 0;
                for x in self { total += x.area(); }
                total
            }
        }
        impl<T: Shape> Shape for Option<T> {
            fn area(&self) -> i64 { match self { Some(x) => x.area(), None => 0 } }
        }
        struct Sq { side: i64 }
        impl Shape for Sq { fn area(&self) -> i64 { self.side * self.side } }
        fn total<T: Shape>(x: &T) -> i64 { x.area() }
        fn named<T: Named>(x: &T) -> i64 { x.name().len() as i64 + x.area() }
        pub fn run() -> i64 {
            let a = 5.area();
            let b = total(&3);
            let s = "abcd".to_string();
            let c = s.area();
            let d = vec![2, 3].area();
            let e = Some(4).area() + total(&None::<i64>);
            let shapes: Vec<Box<dyn Shape>> =
                vec![Box::new(2), Box::new(Sq { side: 3 }), Box::new("xy".to_string())];
            let mut f = 0;
            for x in &shapes { f += x.area(); }
            let g = named(&2);
            let h = 3.twice();
            let o: &dyn Named = &6;
            let i = o.area() + o.name().len() as i64;
            a + b + c + d + e + f + g + h + i
        }
        run()
    "#);
    assert_eq!(value, 25 + 9 + 4 + 13 + 16 + 15 + 7 + 18 + 39);
    // A std trait for a std type is E0117; a type without the impl has none.
    let foreign = rejected(
        "impl Default for i64 { fn default() -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(foreign.contains("E0117"), "{foreign}");
    rejected(
        "trait Shape { fn area(&self) -> i64; } impl Shape for i64 { fn area(&self) -> i64 { 1 } } \
         pub fn run() -> i64 { true.area() } run()",
    );
    // A supertrait must hold for the builtin type too (E0277).
    rejected(
        "trait Shape { fn area(&self) -> i64; } trait Named: Shape { fn n(&self) -> i64; } \
         impl Named for bool { fn n(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    // Functions without `self` reach a builtin type through its witness.
    let made = run(r#"
        trait Make { fn make() -> Self; }
        impl Make for i64 { fn make() -> i64 { 40 } }
        impl Make for String { fn make() -> String { "ab".to_string() } }
        fn build<T: Make>() -> T { T::make() }
        pub fn run() -> i64 { let n: i64 = build(); let s: String = build(); n + s.len() as i64 }
        run()
    "#);
    assert_eq!(made, 42);
    rejected(
        "trait Shape { fn area(&self) -> i64; } impl Shape for i64 { fn area(&self) -> i64 { 1 } } \
         fn total<T: Shape>(x: &T) -> i64 { x.area() } pub fn run() -> i64 { total(&1.5) } run()",
    );
}

/// A blanket impl over a type parameter, as inboard's `sidebar::IntoContent`
/// has beside its impl for `Content`: a call on the concrete type runs its
/// own impl, and a call on any type the where-clause holds for (a `Vec`, an
/// array, an iterator) runs the blanket one, directly and through a bound,
/// as rustc selects them.
#[test]
fn language_a_blanket_impl_serves_each_type_its_bounds_hold_for() {
    const LINES: &str = r#"
        pub struct Lines { lines: Vec<String> }
        pub trait IntoLines { fn into_lines(self) -> Lines; }
        impl IntoLines for Lines { fn into_lines(self) -> Lines { self } }
        impl<T> IntoLines for T
        where
            T: IntoIterator<Item = String>,
        {
            fn into_lines(self) -> Lines {
                Lines { lines: self.into_iter().map(|line| format!("-{line}")).collect() }
            }
        }
        fn count(lines: impl IntoLines) -> usize { lines.into_lines().lines.len() }
    "#;
    let printed = Compiler::new(&Engine::new())
        .eval::<String>(&format!(
            r#"{LINES}
            pub fn run() -> String {{
                let own = Lines {{ lines: vec!["a".to_string()] }}.into_lines();
                let listed = vec!["b".to_string(), "c".to_string()].into_lines();
                let array = ["d".to_string()].into_lines();
                let mapped = ["e", "f"].iter().map(|word| word.repeat(2)).into_lines();
                let counts = format!(
                    "{{}} {{}} {{}}",
                    count(vec!["x".to_string()]),
                    count(Lines {{ lines: Vec::new() }}),
                    count(["y".to_string(), "z".to_string()])
                );
                format!(
                    "{{:?}} {{:?}} {{:?}} {{:?}} {{counts}}",
                    own.lines, listed.lines, array.lines, mapped.lines
                )
            }}
            run()"#
        ))
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(printed, r#"["a"] ["-b", "-c"] ["-d"] ["-ee", "-ff"] 1 0 2"#);
    // Neither impl applies to an integer: rustc's E0277 for the bound.
    let wrong = rejected(&format!(
        "{LINES} pub fn run() -> i64 {{ count(5) as i64 }} run()"
    ));
    assert!(
        wrong.contains("the trait bound `{integer}: IntoLines` is not satisfied"),
        "{wrong}"
    );
}

/// A blanket impl of a generic trait, whose argument the items fix, as
/// inboard's `IntoContent<'a, Message>`'s are, and a blanket impl over any
/// `Display` type, whose `Self` stays a bounded parameter.
#[test]
fn language_a_blanket_impl_of_a_generic_trait_or_over_a_bound() {
    let printed = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            pub struct Tagged<M> { tags: Vec<M> }
            pub trait IntoTagged<M> { fn into_tagged(self) -> Tagged<M>; }
            impl<M> IntoTagged<M> for Tagged<M> { fn into_tagged(self) -> Tagged<M> { self } }
            impl<T, M> IntoTagged<M> for T
            where
                T: IntoIterator<Item = M>,
            {
                fn into_tagged(self) -> Tagged<M> { Tagged { tags: self.into_iter().collect() } }
            }
            fn tags(tagged: impl IntoTagged<i64>) -> usize { tagged.into_tagged().tags.len() }
            pub trait Shout { fn shout(&self) -> String; }
            impl<T: std::fmt::Display> Shout for T {
                fn shout(&self) -> String { format!("{self}!") }
            }
            pub fn run() -> String {
                let numbers = vec![1, 2, 3].into_tagged();
                let words = ["a".to_string()].into_tagged();
                format!(
                    "{} {} {} {} {} {}",
                    numbers.tags.len(),
                    words.tags[0],
                    tags(vec![4, 5]),
                    tags(Tagged { tags: vec![6] }),
                    5.shout(),
                    "hey".to_string().shout()
                )
            }
            run()
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(printed, "3 a 2 1 5! hey!");
}

/// A bound naming a crate's generic trait whose arguments are the enclosing
/// impl's or fn's own lifetime and type parameters, in argument position
/// (`impl IntoContent<'a, Message>`) or as a parameter's bound, on a method
/// of a generic impl and in a free fn, as inboard's sidebar writes them.
#[test]
fn language_a_bound_on_a_generic_trait_takes_the_impls_lifetime_and_parameters() {
    let printed = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            pub struct Content<'a, M> { items: Vec<&'a str>, tags: Vec<M> }
            pub trait IntoContent<'a, M> { fn into_content(self) -> Content<'a, M>; }
            impl<'a, M> IntoContent<'a, M> for Content<'a, M> {
                fn into_content(self) -> Content<'a, M> { self }
            }
            pub struct Sidebar<'a, M> { content: Option<Content<'a, M>> }
            impl<'a, M> Sidebar<'a, M> {
                pub fn new() -> Self { Sidebar { content: None } }
                pub fn content(mut self, content: impl IntoContent<'a, M>) -> Self {
                    self.content = Some(content.into_content());
                    self
                }
                pub fn with<C: IntoContent<'a, M>>(self, content: C) -> Self {
                    self.content(content)
                }
                pub fn count(&self) -> usize {
                    self.content
                        .as_ref()
                        .map_or(0, |content| content.items.len() + content.tags.len())
                }
            }
            pub fn content<'a, M: 'a>(content: impl IntoContent<'a, M> + 'a) -> Content<'a, M> {
                content.into_content()
            }
            fn wrap<'a, M, C>(content: C) -> Content<'a, M>
            where
                C: IntoContent<'a, M>,
            {
                content.into_content()
            }
            pub fn run() -> String {
                let words = String::from("inbox");
                let first = Content { items: vec![words.as_str(), "sent"], tags: vec![1] };
                let second = content(Content { items: vec![words.as_str()], tags: vec![2, 3] });
                let third = wrap(Content { items: Vec::new(), tags: vec![true] });
                let sidebar = Sidebar::new().content(first);
                let other = Sidebar::new().with(second);
                format!("{} {} {}", sidebar.count(), other.count(), third.tags.len())
            }
            run()
            "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(printed, "3 3 1");
    let wrong = rejected(
        r#"
        pub struct Content<'a, M> { items: Vec<&'a str>, tags: Vec<M> }
        pub trait IntoContent<'a, M> { fn into_content(self) -> Content<'a, M>; }
        impl<'a, M> IntoContent<'a, M> for Content<'a, M> {
            fn into_content(self) -> Content<'a, M> { self }
        }
        fn count<'a>(content: impl IntoContent<'a, i64>) -> i64 {
            content.into_content().items.len() as i64
        }
        pub fn run() -> i64 { count(5) }
        run()
        "#,
    );
    assert!(
        wrong.contains("the trait bound `{integer}: IntoContent<'_, i64>` is not satisfied"),
        "{wrong}"
    );
}

#[test]
fn language_generic_trait_functions_by_instance() {
    let value = run(r#"
        trait Make<T> { fn make(value: T) -> Self; }
        struct C { n: i64 }
        impl Make<i64> for C { fn make(value: i64) -> C { C { n: value } } }
        impl Make<String> for C { fn make(value: String) -> C { C { n: value.len() as i64 } } }
        impl Make<bool> for i64 { fn make(value: bool) -> i64 { if value { 1 } else { 0 } } }
        fn build<T: Make<String>>(s: String) -> T { T::make(s) }
        fn build_int<T: Make<i64>>(n: i64) -> T { T::make(n) }
        fn build_flag<T: Make<bool>>(b: bool) -> T { T::make(b) }
        pub fn run() -> i64 {
            let a = C::make(5);
            let b = C::make("abc".to_string());
            let c: C = build("ab".to_string());
            let d: C = build_int(7);
            let e: i64 = build_flag(true);
            a.n + b.n * 10 + c.n * 100 + d.n * 1000 + e * 10000
        }
        run()
    "#);
    assert_eq!(value, 5 + 30 + 200 + 7000 + 10000);
    // No impl for the instance the arguments name.
    rejected(
        "trait Make<T> { fn make(value: T) -> Self; } struct C { n: i64 } \
         impl Make<i64> for C { fn make(value: i64) -> C { C { n: value } } } \
         impl Make<String> for C { fn make(value: String) -> C { C { n: 0 } } } \
         pub fn run() -> i64 { C::make(true).n } run()",
    );
}

#[test]
fn language_from_and_into_are_prelude_traits() {
    let value = run(r#"
        struct Celsius { degrees: i64 }
        impl From<Celsius> for i64 { fn from(c: Celsius) -> i64 { c.degrees } }
        impl From<Celsius> for String { fn from(c: Celsius) -> String { "hot".to_string() } }
        struct Wrapper { n: i64 }
        impl From<i64> for Wrapper { fn from(n: i64) -> Wrapper { Wrapper { n } } }
        impl From<bool> for Wrapper {
            fn from(b: bool) -> Wrapper { Wrapper { n: if b { 10 } else { 20 } } }
        }
        fn make<T: From<i64>>(n: i64) -> T { T::from(n) }
        fn flag<T: From<bool>>(b: bool) -> T { T::from(b) }
        fn convert<T: Into<Wrapper>>(value: T) -> i64 { let w: Wrapper = value.into(); w.n }
        fn describe<T: Into<String>>(value: T) -> String { value.into() }
        fn fails(n: i64) -> Result<i64, Celsius> {
            if n > 0 { Err(Celsius { degrees: n }) } else { Ok(0) }
        }
        fn message(n: i64) -> Result<i64, String> { let v = fails(n)?; Ok(v) }
        pub fn run() -> i64 {
            let a = i64::from(Celsius { degrees: 3 });
            let b: i64 = Celsius { degrees: 4 }.into();
            let c = String::from(Celsius { degrees: 0 }).len() as i64;
            let d = i64::from(true) + String::from('x').len() as i64 + String::from("ab").len() as i64;
            let e: Wrapper = make(5);
            let f = convert(7) + convert(true);
            let g = (describe(Celsius { degrees: 1 }).len() + describe('x').len()
                + describe("ab".to_string()).len()) as i64;
            let h = match message(2) { Err(m) => m.len() as i64, Ok(_) => 0 };
            let i: i64 = true.into();
            let w = Wrapper::from(false);
            let j: i64 = flag(true);
            let k: Wrapper = flag(true);
            a + b + c + d + e.n + f + g + h + i + w.n + j + k.n
        }
        run()
    "#);
    assert_eq!(value, 3 + 4 + 3 + 4 + 5 + 17 + 6 + 3 + 1 + 20 + 1 + 10);
    let float = Compiler::new(&Engine::new())
        .eval::<f64>("pub fn run() -> f64 { f64::from(true) + f64::from(false) } run()")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(float, 1.0);
    // Rust's rules: a std trait for a std type is E0117; no `From<f64>` for `i64`.
    let foreign = rejected(
        "impl From<f64> for i64 { fn from(x: f64) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(foreign.contains("E0117"), "{foreign}");
    rejected("pub fn run() -> i64 { i64::from(1.5) } run()");
    rejected("fn f<T: Into<i64>>(x: T) -> i64 { x.into() } pub fn run() -> i64 { f(1.5) } run()");
}

#[test]
fn language_default_trait_parameters_and_repeated_generic_bounds() {
    let value = run(r#"
        trait Add<Rhs = Self> { fn add(&self, other: Rhs) -> i64; }
        struct M { v: i64 }
        impl Add for M { fn add(&self, other: M) -> i64 { self.v + other.v } }
        impl Add<i64> for M { fn add(&self, other: i64) -> i64 { self.v * other } }
        fn sum<T: Add>(a: &T, b: T) -> i64 { a.add(b) }
        trait Convert<T> { fn convert(&self) -> T; }
        struct C { n: i64 }
        impl Convert<i64> for C { fn convert(&self) -> i64 { self.n } }
        impl Convert<String> for C { fn convert(&self) -> String { "abc".to_string() } }
        fn both<U: Convert<i64> + Convert<String>>(u: &U) -> i64 {
            let n: i64 = u.convert();
            let s: String = u.convert();
            n + s.len() as i64
        }
        pub fn run() -> i64 {
            let a = M { v: 2 };
            let x = a.add(M { v: 3 });
            let y: i64 = a.add(10);
            let z = sum(&M { v: 4 }, M { v: 5 });
            x + y * 10 + z * 1000 + both(&C { n: 7 }) * 100000
        }
        run()
    "#);
    assert_eq!(value, 5 + 200 + 9000 + 1000000);
    // Without a default, the argument is required (E0107).
    rejected(
        "trait Convert<T> { fn convert(&self) -> T; } struct C { n: i64 } \
         impl Convert for C { fn convert(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    // A type's parameter may have a default, as rustc allows.
    assert_eq!(
        run("struct P<T = i64> { v: T } pub fn run() -> i64 { 0 } run()"),
        0
    );
    // Both bounds hold for the type.
    rejected(
        "trait Convert<T> { fn convert(&self) -> T; } struct C { n: i64 } \
         impl Convert<i64> for C { fn convert(&self) -> i64 { self.n } } \
         fn both<U: Convert<i64> + Convert<String>>(u: &U) -> i64 { 0 } \
         pub fn run() -> i64 { both(&C { n: 1 }) } run()",
    );
}

#[test]
fn language_builtin_inherent_methods_before_trait_methods() {
    // Rust finds a builtin's inherent method before a trait's function of
    // the same name; a bound or a trait object still reaches the trait's.
    let value = run(r#"
        trait Len { fn len(&self) -> i64; fn is_some(&self) -> bool; }
        impl Len for String { fn len(&self) -> i64 { 100 } fn is_some(&self) -> bool { true } }
        impl Len for Option<i64> { fn len(&self) -> i64 { 200 } fn is_some(&self) -> bool { false } }
        impl Len for Vec<i64> { fn len(&self) -> i64 { 300 } fn is_some(&self) -> bool { false } }
        fn through<T: Len>(x: &T) -> i64 { x.len() }
        pub fn run() -> i64 {
            let s = "abc".to_string();
            let v = vec![1, 2];
            let o = Some(1);
            let own = s.len() + v.len() + if o.is_some() { 1 } else { 0 };
            let object: &dyn Len = &s;
            let traits = through(&s) + through(&v) + object.len() + o.len();
            own as i64 * 10000 + traits
        }
        run()
    "#);
    assert_eq!(value, (3 + 2 + 1) * 10000 + 100 + 300 + 100 + 200);
}

#[test]
fn language_fully_qualified_trait_calls() {
    let value = run(r#"
        trait Shape { fn area(&self) -> i64; fn sides(self) -> i64; }
        trait Make { fn make() -> Self; const N: i64; }
        trait Len { fn len(&self) -> i64; }
        trait Convert<T> { fn convert(&self) -> T; }
        struct Sq { side: i64 }
        impl Sq { fn area(&self) -> i64 { 0 } }
        impl Shape for Sq { fn area(&self) -> i64 { self.side * self.side } fn sides(self) -> i64 { 4 } }
        impl Make for Sq { fn make() -> Sq { Sq { side: 6 } } const N: i64 = 9; }
        impl Make for i64 { fn make() -> i64 { 40 } const N: i64 = 1; }
        impl Len for String { fn len(&self) -> i64 { 100 } }
        impl Convert<i64> for Sq { fn convert(&self) -> i64 { self.side } }
        impl Convert<String> for Sq { fn convert(&self) -> String { "abc".to_string() } }
        fn through<T: Shape>(x: &T) -> i64 { Shape::area(x) + <T as Shape>::area(x) }
        fn build<T: Make>() -> T { <T as Make>::make() }
        trait Named where Self: Shape { fn name(&self) -> i64 { self.area() + 1 } }
        impl Named for Sq {}
        pub fn run() -> i64 {
            let s = Sq { side: 3 };
            let text = "ab".to_string();
            let a = Shape::area(&s) + <Sq as Shape>::area(&s) + s.area();
            let b = Len::len(&text) + text.len() as i64;
            let c = through(&s);
            let d = <Sq as Make>::make().side + <i64 as Make>::make() + <Sq as Make>::N;
            let e: Sq = build();
            let f = <Sq as Convert<i64>>::convert(&s) + Convert::<String>::convert(&s).len() as i64;
            let g = Shape::sides(Sq { side: 1 }) + s.name();
            a * 1000000 + b * 10000 + c * 1000 + d + e.side + f * 100 + g * 10
        }
        run()
    "#);
    assert_eq!(
        value,
        18 * 1000000 + 102 * 10000 + 18 * 1000 + (6 + 40 + 9) + 6 + 6 * 100 + 14 * 10
    );
    // No impl of the trait for the receiver's type; `&self` needs a reference.
    rejected(
        "trait Shape { fn area(&self) -> i64; } struct Sq { side: i64 } \
         pub fn run() -> i64 { Shape::area(&Sq { side: 1 }) } run()",
    );
    rejected(
        "trait Shape { fn area(&self) -> i64; } struct Sq { side: i64 } \
         impl Shape for Sq { fn area(&self) -> i64 { 1 } } \
         pub fn run() -> i64 { Shape::area(Sq { side: 1 }) } run()",
    );
    // `where Self: Shape` is a supertrait: the impl needs `Shape` (E0277).
    rejected(
        "trait Shape { fn area(&self) -> i64; } trait Named where Self: Shape { fn n(&self) -> i64; } \
         struct Sq { side: i64 } impl Named for Sq { fn n(&self) -> i64 { 1 } } \
         pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_receivers_take_named_lifetimes() {
    let value = run(r#"
        struct Counter { n: i64 }
        impl Counter {
            fn bump<'a>(&'a mut self) { self.n += 1; }
            fn total<'a>(&'a self, extra: &'a i64) -> i64 { self.n + *extra }
        }
        pub fn run() -> i64 {
            let mut counter = Counter { n: 40 };
            counter.bump();
            counter.total(&1)
        }
        run()
    "#);
    assert_eq!(value, 42);
}

#[test]
fn language_into_string_bounds_take_str_string_and_crate_impls() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(r#"
        struct Celsius { c: i64 }
        impl From<Celsius> for String { fn from(c: Celsius) -> String { format!("{}C", c.c) } }
        fn label<T: Into<String>>(content: T) -> String { let s: String = content.into(); s }
        fn borrowed(name: &str) -> String { label(name) }
        pub fn run() -> String {
            let owned = String::from("owned");
            format!("{} {} {} {} {}", label("literal"), label(owned.clone()), label(&owned), borrowed("slice"), label(Celsius { c: 21 }))
        }
        run()
    "#)
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(value, "literal owned owned slice 21C");
}

#[test]
fn language_conversions_to_generic_targets_and_prelude_containers() {
    let value = run(r#"
        struct Wrapper { n: i64 }
        impl From<i64> for Wrapper { fn from(n: i64) -> Wrapper { Wrapper { n } } }
        impl From<bool> for Wrapper { fn from(b: bool) -> Wrapper { Wrapper { n: if b { 7 } else { 8 } } } }
        struct Meters { m: i64 }
        impl From<Wrapper> for Meters { fn from(w: Wrapper) -> Meters { Meters { m: w.n * 10 } } }
        fn make<T: From<i64>>(n: i64) -> T { let t: T = n.into(); t }
        fn flag<T: From<bool>>(b: bool) -> T { b.into() }
        fn convert<S, T: From<S>>(s: S) -> T { T::from(s) }
        fn convert_into<S, T: From<S>>(s: S) -> T { s.into() }
        pub fn run() -> i64 {
            let a: Wrapper = make(5);
            let b: Wrapper = flag(true);
            let c: Wrapper = convert(3);
            let d: Meters = convert(Wrapper { n: 2 });
            let e: Wrapper = convert(false);
            let f: Meters = convert_into(Wrapper { n: 4 });
            let o = Option::from(9);
            let p: Option<i64> = 6.into();
            let v = Vec::from([1, 2, 3]);
            let w: Vec<i64> = [4, 5].into();
            a.n + b.n * 10 + c.n * 100 + d.m * 1000 + e.n * 100000 + f.m * 1000000
                + o.unwrap() * 100000000 + p.unwrap() + v.len() as i64 * 1000000000 + w.len() as i64
        }
        run()
    "#);
    assert_eq!(
        value,
        5 + 70 + 300 + 20000 + 800000 + 40000000 + 900000000 + 6 + 3000000000 + 2
    );
    // No `From<f64>` for the target the bound names.
    rejected(
        "struct W { n: i64 } impl From<i64> for W { fn from(n: i64) -> W { W { n } } } \
         fn make<T: From<i64>>(n: i64) -> T { let t: T = 1.5.into(); t } \
         pub fn run() -> i64 { let w: W = make(1); w.n } run()",
    );
}

#[test]
fn language_generic_supertraits() {
    // `trait Both<T>: Convert<T>` and `trait Ord2: PartialOrd2<Self>`: a
    // supertrait takes arguments, substituted through elaboration, impl
    // checks, bounds and `dyn` lookup, as Rust elaborates them.
    let value = run_string(
        r#"
        trait Convert<T> { fn convert(&self) -> T; }
        trait Both<T>: Convert<T> {
            fn twice(&self) -> T;
            fn pair(&self) -> (T, T) { (self.convert(), self.twice()) }
        }
        trait PartialOrd2<Rhs> { fn lt2(&self, other: &Rhs) -> bool; }
        trait Ord2: PartialOrd2<Self> {
            fn cmp2(&self, other: &Self) -> i64 {
                if self.lt2(other) { -1 } else if other.lt2(self) { 1 } else { 0 }
            }
        }
        struct C { x: i64 }
        impl Convert<i64> for C { fn convert(&self) -> i64 { self.x } }
        impl Convert<String> for C { fn convert(&self) -> String { format!("c{}", self.x) } }
        impl Both<i64> for C { fn twice(&self) -> i64 { self.x * 2 } }
        impl PartialOrd2<C> for C { fn lt2(&self, other: &C) -> bool { self.x < other.x } }
        impl Ord2 for C {}
        fn sum<T: Both<i64>>(t: &T) -> i64 { let n: i64 = t.convert(); n + t.twice() }
        fn order<T: Ord2>(a: &T, b: &T) -> i64 { if a.lt2(b) { a.cmp2(b) } else { b.cmp2(a) * 10 } }
        fn object(b: &dyn Both<i64>) -> i64 { b.convert() + b.twice() }
        pub fn run() -> String {
            let c = C { x: 3 };
            let d = C { x: 5 };
            let (a, b) = c.pair();
            let s: String = c.convert();
            format!("{} {} {} {} {} {} {}", sum(&c), order(&c, &d), order(&d, &c), object(&c), a, b, s)
        }
        run()
    "#,
    );
    assert_eq!(value, "9 -1 -10 9 3 6 c3");
    // The impl of `Both<i64>` needs `Convert<i64>`, not another instance
    // (E0277).
    let missing = rejected(
        "trait Convert<T> { fn convert(&self) -> T; } trait Both<T>: Convert<T> { fn twice(&self) -> T; } \
         struct C { x: i64 } impl Convert<String> for C { fn convert(&self) -> String { String::new() } } \
         impl Both<i64> for C { fn twice(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing.contains("Convert<i64>"), "{missing}");
    let missing_self = rejected(
        "trait PartialOrd2<Rhs> { fn lt2(&self, other: &Rhs) -> bool; } trait Ord2: PartialOrd2<Self> {} \
         struct C { x: i64 } struct D { x: i64 } \
         impl PartialOrd2<D> for C { fn lt2(&self, other: &D) -> bool { true } } \
         impl Ord2 for C {} pub fn run() -> i64 { 0 } run()",
    );
    assert!(missing_self.contains("PartialOrd2<C>"), "{missing_self}");
}

#[test]
fn language_context_typed_trait_calls() {
    // `Default::default()`, `From::from(x)` and `Into::into(x)` take the
    // type the context expects, as Rust infers it.
    let value = run_string(
        r#"
        #[derive(Default)]
        struct Config { width: i64, name: String }
        struct Meters { n: i64 }
        impl From<i64> for Meters { fn from(n: i64) -> Meters { Meters { n } } }
        struct Pair { a: Meters, b: Meters }
        fn total(m: Meters) -> i64 { m.n }
        fn zero<T: Default>() -> T { let t: T = Default::default(); t }
        pub fn run() -> String {
            let c: Config = Default::default();
            let n: i64 = Default::default();
            let s: String = std::default::Default::default();
            let v: Vec<i64> = Default::default();
            let o: Option<i64> = Default::default();
            let z: i64 = zero();
            let m: Meters = From::from(4);
            let p = Pair { a: From::from(1), b: Into::into(2) };
            let k: Meters = std::convert::Into::into(7);
            format!("{} {:?} {} {:?} {} {:?} {} {} {} {} {} {}", c.width, c.name, n, s, v.len(), o, z,
                m.n, p.a.n, p.b.n, k.n, total(From::from(9)))
        }
        run()
    "#,
    );
    assert_eq!(value, r#"0 "" 0 "" 0 None 0 4 1 2 7 9"#);
    // Nothing fixes the type (E0790).
    let unknown = rejected("pub fn run() -> i64 { let d = Default::default(); 0 } run()");
    assert!(unknown.contains("E0790"), "{unknown}");
    rejected(
        "struct S { x: i64 } pub fn run() -> i64 { let s: S = Default::default(); s.x } run()",
    );
}

#[test]
fn language_qualified_calls_through_std_traits() {
    // `Clone::clone(&x)`, `PartialEq::eq(&a, &b)`, `ToString::to_string(&x)`
    // and `fmt::Display::fmt(&self.inner, f)` name the std trait's function, as
    // Rust resolves a fully qualified call.
    let value = run_string(
        r#"
        use std::fmt;
        #[derive(Clone, PartialEq, Debug)]
        struct P { x: i64 }
        struct Celsius { c: i64 }
        impl fmt::Display for Celsius {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "{}C", self.c) }
        }
        struct Wrapper { inner: Celsius }
        impl fmt::Display for Wrapper {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { fmt::Display::fmt(&self.inner, f) }
        }
        struct Shown { p: P }
        impl fmt::Debug for Shown {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { std::fmt::Debug::fmt(&self.p, f) }
        }
        pub fn run() -> String {
            let p = P { x: 3 };
            let q = Clone::clone(&p);
            let v = vec![1, 2];
            let w: Vec<i64> = Clone::clone(&v);
            let same = PartialEq::eq(&p, &q);
            let differ = PartialEq::ne(&p, &P { x: 4 });
            let less = PartialOrd::lt(&1, &2);
            let ge = std::cmp::PartialOrd::ge(&2.5, &3.0);
            let text = ToString::to_string(&5);
            let shown = ToString::to_string(&Wrapper { inner: Celsius { c: 21 } });
            format!("{} {:?} {} {} {} {} {} {} {:?}", q.x, w, same, differ, less, ge, text, shown, Shown { p })
        }
        run()
    "#,
    );
    assert_eq!(value, "3 [1, 2] true true true false 5 21C P { x: 3 }");
    // Rust's arity: `PartialEq::eq` takes two arguments.
    rejected("pub fn run() -> i64 { if PartialEq::eq(&1) { 1 } else { 0 } } run()");
    // `Clone` is a capability the type must have.
    rejected(
        "struct S { x: i64 } pub fn run() -> i64 { let s = S { x: 1 }; Clone::clone(&s).x } run()",
    );
}

#[test]
fn language_by_value_trait_methods_before_autoref_inherent_methods() {
    // Rust probes a receiver by value before it autorefs it: on a `String`
    // value, a trait's `len(self)` comes before `String::len(&self)`, and
    // on a `Vec` a trait's `push(&self, ..)` before `Vec::push(&mut self,
    // ..)`; through a reference, or against an inherent method that also
    // takes `self` (`Option::unwrap`), the inherent method stays first.
    let value = run_string(
        r#"
        trait Size { fn len(self) -> i64; }
        impl Size for String { fn len(self) -> i64 { 100 } }
        trait Peek { fn push(&self, x: i64) -> i64; }
        impl Peek for Vec<i64> { fn push(&self, x: i64) -> i64 { x * 10 } }
        trait Open { fn unwrap(self) -> i64; }
        impl Open for Option<i64> { fn unwrap(self) -> i64 { -1 } }
        trait Shared { fn is_empty(&self) -> bool; }
        impl Shared for String { fn is_empty(&self) -> bool { true } }
        pub fn run() -> String {
            let s = String::from("abc");
            let r = &s;
            let by_reference = r.len();
            let empty = s.is_empty();
            let by_value = s.len();
            let v = vec![1];
            let pushed = v.push(4);
            let o = Some(7);
            format!("{} {} {} {} {}", by_value, by_reference, empty, pushed, o.unwrap())
        }
        run()
    "#,
    );
    assert_eq!(value, "100 3 false 40 7");
}

#[test]
fn language_qualified_default_calls() {
    // `<T as Default>::default()` is `T::default()` for a generic, a crate
    // type or a builtin, as Rust resolves a fully qualified call.
    let value = run_string(
        r#"
        #[derive(Default, Debug)]
        struct P { x: i64 }
        fn make<T: Default>() -> T { <T as Default>::default() }
        fn make2<T: Default>() -> T { T::default() }
        pub fn run() -> String {
            let a: i64 = make();
            let b: P = make2();
            let c = <P as Default>::default();
            let d = <i64 as Default>::default() + 1;
            let e = <String as std::default::Default>::default();
            format!("{} {:?} {:?} {} {:?}", a, b, c, d, e)
        }
        run()
    "#,
    );
    assert_eq!(value, "0 P { x: 0 } P { x: 0 } 1 \"\"");
    // The written type must be `Default`.
    rejected("struct S { x: i64 } pub fn run() -> i64 { <S as Default>::default().x } run()");
    rejected(
        "fn make<T>() -> T { <T as Default>::default() } pub fn run() -> i64 { make() } run()",
    );
}

#[test]
fn language_ordering() {
    // `std::cmp::Ordering` from `cmp`/`partial_cmp` on builtins, matched,
    // printed, reversed and chained as Rust has it.
    let value = run_string(
        r#"
        use std::cmp::Ordering;
        fn name(o: Ordering) -> String {
            match o { Ordering::Less => "lt".to_string(), Ordering::Equal => "eq".to_string(), Ordering::Greater => "gt".to_string() }
        }
        pub fn run() -> String {
            let (a, b) = (1, 2);
            let s = String::from("b");
            let by_str = s.cmp(&String::from("a"));
            let nan = 0.0 / 0.0;
            let floats = 1.5.partial_cmp(&0.5);
            let unordered = nan.partial_cmp(&1.0);
            let chained = a.cmp(&a).then(b.cmp(&a)).reverse();
            let q = Ord::cmp(&'a', &'b');
            let p = std::cmp::PartialOrd::partial_cmp(&true, &false);
            let o: Option<Ordering> = Some(Ordering::Equal);
            format!(
                "{} {} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {}",
                name(a.cmp(&b)), name(by_str), floats, unordered, chained, q, p, o,
                Ordering::Less < Ordering::Greater, a.cmp(&b).is_lt(), Some(1) < Some(2)
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "lt gt Some(Greater) None Less Less Some(Greater) Some(Equal) true true true"
    );
    // `f64` is only `PartialOrd`; a match on `Ordering` must be exhaustive.
    rejected("pub fn run() -> i64 { let o = 1.0.cmp(&2.0); 0 } run()");
    rejected(
        "use std::cmp::Ordering; pub fn run() -> i64 { match 1.cmp(&2) { Ordering::Less => 1, Ordering::Equal => 0 } } run()",
    );
}

#[test]
fn language_ord_impls() {
    // Hand-written `PartialOrd` and `Ord` are the type's comparison: its
    // methods, `<` and the qualified calls, and builtins satisfy `T: Ord`.
    let value = run_string(
        r#"
        use std::cmp::Ordering;
        #[derive(PartialEq, Eq, Debug)]
        struct Version { major: i64, minor: i64 }
        impl PartialOrd for Version {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
        }
        impl Ord for Version {
            fn cmp(&self, other: &Self) -> Ordering {
                self.major.cmp(&other.major).then(self.minor.cmp(&other.minor))
            }
        }
        fn largest<T: PartialOrd>(a: T, b: T) -> T { if a > b { a } else { b } }
        fn order<T: Ord>(a: &T, b: &T) -> Ordering { a.cmp(b) }
        pub fn run() -> String {
            let old = Version { major: 1, minor: 4 };
            let new = Version { major: 1, minor: 10 };
            format!(
                "{:?} {} {:?} {:?} {} {:?} {:?}",
                old.cmp(&new), old < new, Ord::cmp(&new, &old), largest(3, 8),
                largest(String::from("a"), String::from("b")), order(&2, &2),
                largest(Version { major: 2, minor: 0 }, Version { major: 1, minor: 9 })
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Less true Greater 8 b Equal Version { major: 2, minor: 0 }"
    );
    // `Ord` needs `PartialOrd` and `Eq`, as Rust's supertraits have it.
    let error = rejected(
        "use std::cmp::Ordering; #[derive(PartialEq, Eq)] struct S { x: i64 } \
         impl Ord for S { fn cmp(&self, other: &Self) -> Ordering { self.x.cmp(&other.x) } } \
         pub fn run() -> i64 { 0 } run()",
    );
    assert!(error.contains("PartialOrd"), "{error}");
    // A type without `PartialOrd` cannot be compared.
    rejected("struct S { x: i64 } pub fn run() -> i64 { if S { x: 1 } < S { x: 2 } { 1 } else { 0 } } run()");
}

#[test]
fn language_by_value_trait_methods_before_autoref_on_crate_types() {
    // Rust's probe on a crate type: on a value, a trait's `get(self)` comes
    // before the inherent `get(&self)`, and a trait's `bump(&self)` before
    // an inherent `bump(&mut self)`; through `&S` the `&self` method is
    // found first, so the inherent one stays.
    let value = run(r#"
        #[derive(Clone, Copy)]
        struct S { x: i64 }
        impl S {
            fn get(&self) -> i64 { 1 }
            fn bump(&mut self) -> i64 { 10 }
            fn same(&self) -> i64 { 100 }
        }
        trait G { fn get(self) -> i64; fn bump(&self) -> i64; fn same(&self) -> i64; }
        impl G for S {
            fn get(self) -> i64 { 2 }
            fn bump(&self) -> i64 { 20 }
            fn same(&self) -> i64 { 200 }
        }
        pub fn run() -> i64 {
            let mut s = S { x: 0 };
            let by_value = s.get() + s.bump() + s.same();
            let r = &s;
            let by_reference = r.get() + r.same();
            by_value * 1000 + by_reference
        }
        run()
    "#);
    assert_eq!(value, 122 * 1000 + 101);
}

#[test]
fn language_associated_type_bounds_naming_generic_traits() {
    // `type Item: Into<String>;` and `type Item: Convert<i64>;` bound an
    // associated type by a generic trait: each impl's type is checked
    // against the instance, and a generic body calls through it, as does
    // `T: Source<Item = U>` with `U: Convert<i64>`.
    let value = run_string(
        r#"
        trait Convert<T> { fn convert(&self) -> T; }
        struct N { n: i64 }
        impl From<N> for String { fn from(n: N) -> String { format!("n{}", n.n) } }
        impl Convert<i64> for N { fn convert(&self) -> i64 { self.n * 10 } }
        trait Source { type Item: Into<String> + Convert<i64>; fn get(&self) -> Self::Item; }
        struct S { k: i64 }
        impl Source for S { type Item = N; fn get(&self) -> N { N { n: 3 } } }
        fn show<T: Source>(t: &T) -> String { t.get().into() }
        fn number<T: Source>(t: &T) -> i64 { t.get().convert() }
        fn through<T: Source<Item = U>, U: Convert<i64>>(t: &T) -> i64 { t.get().convert() + 1 }
        pub fn run() -> String { let s = S { k: 0 }; format!("{} {} {}", show(&s), number(&s), through(&s)) }
        run()
    "#,
    );
    assert_eq!(value, "n3 30 31");
    // The impl's type must have the bound's instance (E0277).
    let error = rejected(
        r#"
        trait Convert<T> { fn convert(&self) -> T; }
        struct N { n: i64 }
        impl Convert<String> for N { fn convert(&self) -> String { String::new() } }
        trait Source { type Item: Convert<i64>; fn get(&self) -> Self::Item; }
        struct S { k: i64 }
        impl Source for S { type Item = N; fn get(&self) -> N { N { n: 3 } } }
        pub fn run() -> i64 { 0 }
        run()
    "#,
    );
    assert!(error.contains("Convert<i64>"), "{error}");
}

#[test]
fn language_turbofish_and_qualified_conversions() {
    // `Into::<T>::into(x)`, `From::<S>::from(x)`, `<T as From<S>>::from(x)`
    // and `<S as Into<T>>::into(x)` take their written types as Rust does:
    // the target, and the type the argument coerces to.
    let value = run_string(
        r#"
        struct N { n: i64 }
        impl From<N> for String { fn from(n: N) -> String { format!("n{}", n.n) } }
        pub fn run() -> String {
            let a = Into::<String>::into(N { n: 1 });
            let b = <String as From<N>>::from(N { n: 2 });
            let c: String = From::<N>::from(N { n: 3 });
            let d = <N as Into<String>>::into(N { n: 4 });
            let e = Into::<i64>::into(true) + i64::from(false);
            format!("{} {} {} {} {} {}", a, b, c, d, e, Into::<String>::into(N { n: 5 }).len())
        }
        run()
    "#,
    );
    assert_eq!(value, "n1 n2 n3 n4 1 2");
    // The written source type must be the argument's.
    rejected(
        "struct N { n: i64 } impl From<N> for String { fn from(n: N) -> String { String::new() } } \
         pub fn run() -> i64 { let s = <String as From<N>>::from(5); 0 } run()",
    );
    // `Into` takes one type argument (E0107).
    rejected("pub fn run() -> i64 { Into::<i64, i64>::into(1) } run()");
}

#[test]
fn language_unit_structs_and_constructor_values() {
    // `S` of `struct S;` is a value and a pattern; a variant constructor
    // bound to a local is called as the function it is in Rust.
    let value = run_string(
        r#"
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        struct Marker;
        impl Marker { fn n(&self) -> i64 { 7 } }
        #[derive(Debug, Default)]
        struct Holder { m: Marker, o: Option<Marker> }
        #[derive(Debug)]
        enum E { A(i64), P(i64, i64) }
        fn take(m: &Marker) -> i64 { match m { Marker => 5 } }
        pub fn run() -> String {
            let s = Marker;
            let t: Marker = Marker;
            let Marker = t;
            let k = match s { Marker => 1 };
            let h = Holder { m: Marker, o: Some(Marker) };
            let (f, g) = (E::P, E::A);
            format!(
                "{:?} {} {} {} {} {:?} {:?} {:?} {:?} {:?}",
                s, t.n(), k, s == Marker, take(&h.m), h, Holder::default(), f(1, 2), g(3),
                Some(4).map(E::A)
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Marker 7 1 true 5 Holder { m: Marker, o: Some(Marker) } Holder { m: Marker, o: None } \
         P(1, 2) A(3) Some(A(4))"
    );
    // The unit value has its struct's type, in expressions and patterns.
    rejected("struct S; pub fn run() -> i64 { let x: i64 = S; x } run()");
    rejected("struct S; pub fn run() -> i64 { match 1 { S => 1 } } run()");
    rejected("struct S; struct T; pub fn run() -> i64 { match T { S => 1 } } run()");
}

#[test]
fn language_derived_ord() {
    // `#[derive(PartialOrd, Ord)]` compares fields in declaration order,
    // and an enum's variants by declaration order, then their payloads.
    let value = run_string(
        r#"
        use std::cmp::Ordering;
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
        struct Version { major: i64, minor: i64 }
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
        enum Level { Low(i64), Mid, High(Version) }
        #[derive(PartialEq, PartialOrd)]
        struct Wrap<T> { x: T }
        fn largest<T: PartialOrd>(a: T, b: T) -> T { if a > b { a } else { b } }
        fn order<T: Ord>(a: &T, b: &T) -> Ordering { a.cmp(b) }
        pub fn run() -> String {
            let a = Version { major: 1, minor: 4 };
            let b = Version { major: 1, minor: 10 };
            format!(
                "{} {:?} {:?} {} {} {:?} {:?} {:?} {:?} {} {} {}",
                a < b, a.cmp(&b), b.partial_cmp(&a), Level::Low(9) < Level::Mid,
                Level::High(a.clone()) > Level::Mid, Level::Low(1).cmp(&Level::Low(2)),
                largest(a.clone(), b.clone()), order(&Level::Mid, &Level::Mid),
                Ord::cmp(&a, &b), Some(a.clone()) < Some(b.clone()),
                Wrap { x: 2.5 } > Wrap { x: 1.0 }, (a.clone(), 1) <= (a, 0)
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "true Less Some(Greater) true true Less Version { major: 1, minor: 10 } Equal Less true \
         true false"
    );
    // `Ord` needs `Eq` and `PartialOrd`; `f64` is not `Ord`.
    let error =
        rejected("#[derive(PartialEq, Ord)] struct S { x: i64 } pub fn run() -> i64 { 0 } run()");
    assert!(error.contains("Ord"), "{error}");
    rejected(
        "#[derive(PartialEq, Eq, PartialOrd, Ord)] struct S { x: f64 } pub fn run() -> i64 { 0 } run()",
    );
    // Only a derive or an impl orders a type.
    rejected(
        "#[derive(PartialEq)] struct S { x: i64 } \
         pub fn run() -> i64 { if S { x: 1 } < S { x: 2 } { 1 } else { 0 } } run()",
    );
    rejected(
        "#[derive(PartialEq, PartialOrd)] struct S { x: f64 } \
         pub fn run() -> i64 { let o = S { x: 1.0 }.cmp(&S { x: 2.0 }); 0 } run()",
    );
}

#[test]
fn language_ordering_debug_in_derived_debug() {
    // A derived `Debug` prints an `Ordering` field or payload by its
    // variant, also inside `Vec`, `Option` and tuples; tuple fields hold.
    let value = run_string(
        r#"
        use std::cmp::Ordering;
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
        struct Step { o: Ordering, v: Vec<Ordering>, p: Option<Ordering>, t: (Ordering, i64), n: i64 }
        #[derive(Debug)]
        enum Event { Ranked(Ordering), Maybe(Option<Ordering>) }
        pub fn run() -> String {
            let s = Step {
                o: 1.cmp(&2), v: vec![Ordering::Equal], p: Some(Ordering::Greater),
                t: (Ordering::Less, 3), n: -1,
            };
            format!(
                "{:?} {:?} {:?} {:?} {:?} {}",
                s, Event::Ranked(Ordering::Greater), Event::Maybe(None), vec![Ordering::Less],
                s.t, s.clone() < s
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Step { o: Less, v: [Equal], p: Some(Greater), t: (Less, 3), n: -1 } \
         Ranked(Greater) Maybe(None) [Less] (Less, 3) false"
    );
    // `Ordering` has no `Default`.
    rejected(
        "use std::cmp::Ordering; #[derive(Default)] struct S { o: Ordering } \
         pub fn run() -> i64 { 0 } run()",
    );
}

#[test]
fn language_ord_helpers() {
    // `min`, `max` and `clamp` through `Ord` (and `f64`'s own), sorting,
    // `iter().min()` and its kin, `then_with` and `std::cmp::{min, max}`,
    // on builtins, derived and hand-written `Ord` types and generics.
    let value = run_string(
        r#"
        use std::cmp::{max, Ordering};
        use std::cmp;
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
        struct Score { points: i64 }
        #[derive(Debug, PartialEq, Eq)]
        struct Rank { n: i64 }
        impl PartialOrd for Rank {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
        }
        impl Ord for Rank {
            fn cmp(&self, other: &Self) -> Ordering { other.n.cmp(&self.n) }
        }
        fn smaller<T: Ord>(a: T, b: T) -> T { a.min(b) }
        pub fn run() -> String {
            let mut ranks = vec![Rank { n: 1 }, Rank { n: 3 }, Rank { n: 2 }];
            ranks.sort();
            let mut scores = vec![Score { points: 2 }, Score { points: 1 }];
            scores.sort_unstable();
            let mut down = vec![3, 1, 2];
            down.sort_by(|a, b| b.cmp(a));
            let mut pairs = vec![(1, 'b'), (0, 'a'), (1, 'a')];
            pairs.sort_by_key(|p| p.0);
            let n = vec![3, 1, 2];
            let none: Vec<i64> = Vec::new();
            let o = 1.cmp(&1).then_with(|| 2.cmp(&1));
            format!(
                "{} {} {} {:?} {} {:?} {:?} {:?} {} | {:?} {:?} {:?} {:?} | {:?} {:?} {:?} {:?} {:?} {:?} {:?} | {:?} {} {} {} {} {} {} {}",
                3.min(5), 3.max(5), 9.clamp(1, 4), 2.5.min(1.0), (1, 2).min((1, 1)).1,
                Score { points: 3 }.min(Score { points: 1 }), Rank { n: 3 }.max(Rank { n: 1 }),
                smaller(Rank { n: 1 }, Rank { n: 2 }), smaller(4, 2),
                ranks, scores, down, pairs,
                n.iter().min(), n.iter().max(), n.iter().min_by_key(|x| (*x - 2) * (*x - 2)),
                n.iter().max_by_key(|x| -*x), scores.iter().max(), none.iter().min(),
                n.iter().max_by(|a, b| b.cmp(a)),
                o, std::cmp::min(2, 1), std::cmp::max(2, 1), Ord::max(4, 6), Ord::clamp(9, 1, 4),
                max(3, 8), cmp::min(5, 4), core::cmp::max('a', 'b')
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "3 5 4 1.0 1 Score { points: 1 } Rank { n: 1 } Rank { n: 2 } 2 | \
         [Rank { n: 3 }, Rank { n: 2 }, Rank { n: 1 }] [Score { points: 1 }, Score { points: 2 }] \
         [3, 2, 1] [(0, 'a'), (1, 'b'), (1, 'a')] | Some(1) Some(3) Some(2) Some(1) \
         Some(Score { points: 2 }) None Some(1) | Greater 1 2 6 4 8 4 b"
    );
    // `f64` is not `Ord`; sorting needs a mutable local; `clamp` asserts
    // its bounds are ordered.
    rejected("pub fn run() -> i64 { let mut v = vec![1.0]; v.sort(); 0 } run()");
    rejected("pub fn run() -> i64 { let v = vec![2, 1]; v.sort(); v[0] } run()");
    let error = rejected("pub fn run() -> i64 { 5.clamp(4, 1) } run()");
    assert!(error.contains("min > max. min = 4, max = 1"), "{error}");
}

/// A qualified `PartialEq` or `PartialOrd` call takes each side as the
/// `&Self` it is, a reference local as well as a borrow written in place,
/// as a derive's binding `<Kind as PartialEq>::eq(__a0, __a1)` writes it.
#[test]
fn language_qualified_comparisons_take_references_as_written() {
    let value = run_string(
        r#"
        #[derive(Clone, Copy, PartialEq, PartialOrd)]
        enum Spin { A, B }
        struct Own(u8);
        impl PartialEq for Own { fn eq(&self, other: &Own) -> bool { self.0 == other.0 } }
        fn same(a: &Spin, b: &Spin) -> bool { <Spin as PartialEq>::eq(a, b) }
        fn bare(a: &Spin, b: &Spin) -> bool { PartialEq::eq(a, b) }
        fn less(a: &Spin, b: &Spin) -> bool { <Spin as PartialOrd>::lt(a, b) }
        fn own(a: &Own, b: &Own) -> bool { <Own as PartialEq>::eq(a, b) }
        pub fn run() -> String {
            format!(
                "{} {} {} {} {}",
                same(&Spin::A, &Spin::A), bare(&Spin::A, &Spin::B), less(&Spin::A, &Spin::B),
                own(&Own(1), &Own(1)), <Spin as PartialEq>::eq(&Spin::B, &Spin::A)
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "true false true true false");
}

#[test]
fn language_ord_supertrait_and_qualified_std_calls() {
    // `T: Ord` has `PartialOrd`'s `partial_cmp`; a qualified std call
    // checks its written `Self`; turbofish on a full `std::convert` path.
    let value = run_string(
        r#"
        use std::cmp::Ordering;
        use std::fmt;
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
        struct P { x: i64 }
        struct N { n: i64 }
        impl From<N> for String { fn from(n: N) -> String { format!("n{}", n.n) } }
        struct Shown { n: i64 }
        impl fmt::Display for Shown {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { <i64 as fmt::Display>::fmt(&self.n, f) }
        }
        fn partial<T: Ord>(a: &T, b: &T) -> Option<Ordering> { a.partial_cmp(b) }
        fn copy<T: Clone>(t: &T) -> T { <T as Clone>::clone(t) }
        pub fn run() -> String {
            let p = P { x: 1 };
            let a = std::convert::Into::<String>::into(N { n: 1 });
            let b: String = core::convert::From::<N>::from(N { n: 2 });
            format!(
                "{:?} {:?} {:?} {} {:?} {:?} {} {} {} {:?} {} {} {}",
                partial(&1, &2), partial(&P { x: 3 }, &p), <P as Clone>::clone(&p),
                <P as PartialEq>::eq(&p, &p), <i64 as Ord>::cmp(&1, &2),
                <i64 as PartialOrd>::partial_cmp(&2, &1), <char as Ord>::max('a', 'z'),
                <bool as ToString>::to_string(&true), 3.clone(), copy(&p), a, b, Shown { n: 7 }
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Some(Less) Some(Greater) P { x: 1 } true Less Some(Greater) z true 3 P { x: 1 } n1 n2 7"
    );
    // The written `Self` is the first argument's type.
    rejected("pub fn run() -> i64 { <i64 as Clone>::clone(&String::new()); 0 } run()");
    rejected(
        "pub fn run() -> i64 { if <i64 as PartialEq>::eq(&true, &true) { 1 } else { 0 } } run()",
    );
    rejected("pub fn run() -> i64 { let o = <char as Ord>::cmp(&1, &2); 0 } run()");
}

#[test]
fn language_format_floats_radixes_and_pretty_debug() {
    // `f64` in `{}` and `{:?}` with precision, width, sign and zero
    // padding; radixes, `#` prefixes and `{:#?}`; inline arguments.
    let value = run_string(
        r#"
        #[derive(Debug)]
        struct Point { x: i64, label: String }
        #[derive(Debug)]
        enum Shape { Dot(Point), Empty }
        pub fn run() -> String {
            let x = 1.5;
            let y = 2.0;
            let z = -0.25;
            let big = 1e20;
            let n = 255;
            let s = "ab";
            let v: Vec<f64> = vec![0.5, 1.0];
            let p = Point { x: 1, label: "{a}, (b)".to_string() };
            let pretty = format!("{:#?}", Shape::Dot(p));
            format!(
                "{} {} {:?} {:.2} [{:8.3}] [{:<6}] [{:>6}] [{:^7}] {:+} {:08.2} {x} {y:?} {big} {:.0} {:.1?} \
                 {:5}| {:x} {:X} {:#x} {:#06x} {:b} {:o} {:02x}{:02x} {:?} {:#?} {:#?}|{}",
                x, y, y, x, z, n, s, s, y, z, 2.5, 0.25, x, n, n, n, n, 5, 8, 1, 171, v, (1,), Shape::Empty,
                pretty
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "1.5 2 2.0 1.50 [  -0.250] [255   ] [    ab] [  ab   ] +2 -0000.25 1.5 2.0 \
         100000000000000000000 2 0.2   1.5| ff FF 0xff 0x00ff 101 10 01ab [0.5, 1.0] (\n    1,\n) Empty|\
         Dot(\n    Point {\n        x: 1,\n        label: \"{a}, (b)\",\n    },\n)"
    );
    rejected(r#"pub fn run() -> i64 { let s = format!("{:x}", 1.5); 0 } run()"#);
    rejected(r#"pub fn run() -> i64 { let s = format!("{:z}", 1); 0 } run()"#);
}

#[test]
fn language_tuple_structs() {
    // Tuple structs: construction, `.0`, patterns in `let`, `match` and
    // `if let`, generics, derives, the constructor as a
    // function value, and `pub` fields.
    let value = run_string(
        r#"
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct Meters(pub f64);
        #[derive(Debug, PartialEq)]
        pub struct Origin;
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
        struct W(i64);
        #[derive(Debug, Clone, PartialEq)]
        struct Pair<T>(T, String);
        struct Empty {}
        fn first<T: Clone>(p: &Pair<T>) -> T { p.0.clone() }
        fn unwrap(w: W) -> i64 { let W(n) = w; n }
        pub fn run() -> String {
            let w = W(3);
            let mut m = W(1);
            m.0 += 4;
            let W(inner) = w.clone();
            let p = Pair(vec![1, 2], "x".to_string());
            let Pair(v, s) = p.clone();
            let kind = match &w { W(0) => "zero", W(n) if *n > 2 => "big", W(_) => "small" };
            let found = if let Pair(xs, _) = &p { xs.len() } else { 0 };
            let make = W;
            let ws: Vec<W> = vec![make(2), W(1), Some(3).map(W).unwrap()];
            let mut sorted = ws.clone();
            sorted.sort();
            let made = Meters(2.5);
            let Meters(raw) = made;
            let origin = Origin;
            let at_origin = match origin { Origin => true };
            let _ = Empty {};
            format!(
                "{:?} {} {} {:?} {:?} {} {} {} {:?} {:?} {} {} {:?} {:?} {} {}",
                w, m.0, inner, first(&p), v, s, kind, found, ws, sorted,
                w < m, w == W(3), made, origin, raw, at_origin && unwrap(W(9)) == 9
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "W(3) 5 3 [1, 2] [1, 2] x big 2 [W(2), W(1), W(3)] [W(1), W(2), W(3)] \
         true true Meters(2.5) Origin 2.5 true"
    );
    // Rust's rules: arity, field types, and `struct S {}` is no value.
    rejected("struct W(i64); pub fn run() -> i64 { let w = W(1, 2); 0 } run()");
    rejected("struct W(i64); pub fn run() -> i64 { let w = W(true); 0 } run()");
    rejected("struct W(i64); pub fn run() -> i64 { let W(a, b) = W(1); a } run()");
    rejected("struct S {} pub fn run() -> i64 { let s = S; 0 } run()");
    rejected("struct W(i64); pub fn run() -> i64 { W(1).1 } run()");
}

#[test]
fn language_hand_written_reverse() {
    // A crate's own `Reverse`: a generic tuple struct whose derived
    // `PartialEq` holds under `T: PartialOrd` (`PartialOrd: PartialEq`).
    let value = run_string(
        r#"
        use std::cmp::Ordering;
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        struct Rev<T>(pub T);
        impl<T: PartialOrd> PartialOrd for Rev<T> {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> { other.0.partial_cmp(&self.0) }
        }
        impl<T: Ord> Ord for Rev<T> {
            fn cmp(&self, other: &Self) -> Ordering { other.0.cmp(&self.0) }
        }
        pub fn run() -> String {
            let mut v = vec![1, 3, 2];
            v.sort_by_key(|x| Rev(*x));
            let mut w = vec![Rev(1), Rev(3)];
            w.sort();
            format!("{:?} {:?} {}", v, w, Rev(1) < Rev(2))
        }
        run()
    "#,
    );
    assert_eq!(value, "[3, 2, 1] [Rev(3), Rev(1)] false");
}

#[test]
fn language_iterators() {
    // Rust's iterators: sources, adaptors fused into one loop, consumers,
    // `for` over a chain, `collect` by its target, and an iterator kept in
    // a local.
    let value = run_string(
        r#"
        fn evens(n: i64) -> Vec<i64> { (0..n).filter(|x| x % 2 == 0).collect() }
        fn reversed(s: &str) -> String { s.chars().rev().collect() }
        pub fn run() -> String {
            let v = vec![3, 1, 4, 1, 5, 9, 2, 6];
            let doubled: Vec<i64> = v.iter().map(|x| x * 2).collect();
            let big = v.iter().filter(|x| **x > 3).count();
            let total: i64 = v.iter().sum();
            let product = (1..=5).product::<i64>();
            let firsts = v.iter().take(3).cloned().collect::<Vec<i64>>();
            let rest: Vec<i64> = v.iter().skip(5).copied().collect();
            let pairs: Vec<(usize, i64)> = v.iter().enumerate().filter(|(i, _)| i % 3 == 0).map(|(i, x)| (i, *x)).collect();
            let zipped: Vec<(i64, char)> = (1..).zip("abc".chars()).collect();
            let chained: Vec<i64> = (0..2).chain(v.iter().rev().take(2).copied()).collect();
            let flat: Vec<i64> = (1..4).flat_map(|n| (0..n).map(move |k| n * 10 + k)).collect();
            let options = vec![Some(1), None, Some(3)];
            let parsed: Vec<i64> = options.into_iter().flatten().collect();
            let halves: Vec<i64> = v.iter().filter_map(|x| if x % 2 == 0 { Some(x / 2) } else { None }).collect();
            let folded = v.iter().fold(String::new(), |acc, x| format!("{acc}{x}"));
            let found = v.iter().find(|x| **x > 4);
            let at = v.iter().position(|x| *x == 9);
            let any = v.iter().any(|x| *x == 2);
            let all = v.iter().all(|x| *x > 0);
            let last = v.iter().map(|x| x + 1).last();
            let nth = (10..20).step_by(3).nth(2);
            let while_small: Vec<i64> = v.iter().copied().take_while(|x| *x < 5).collect();
            let after: Vec<i64> = v.iter().copied().skip_while(|x| *x < 5).collect();
            let (low, high): (Vec<i64>, Vec<i64>) = v.iter().copied().partition(|x| *x < 4);
            let longest = vec!["a", "abc", "ab"].into_iter().max_by_key(|s| s.len());
            let smallest = v.iter().min();
            let mut it = v.iter().map(|x| x * 10);
            let first = it.next();
            let second = it.next();
            let mut sum = 0;
            for (i, x) in v.iter().enumerate().skip(1) {
                if i > 4 { break; }
                if *x == 1 { continue; }
                sum += x;
            }
            for n in (0..3).rev() { sum = sum * 10 + n; }
            let mut seen = Vec::new();
            v.iter().for_each(|x| seen.push(*x));
            let infinite: i64 = (1..).map(|x| x * x).take_while(|x| *x < 50).sum();
            format!(
                "{:?} {} {} {} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {:?} {:?} {} {} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {:?} {}",
                doubled, big, total, product, firsts, rest, pairs, zipped, chained, flat, parsed, halves,
                folded, found, at, any, all, last, nth, while_small, after, low, high, longest, smallest,
                first, second, sum, seen.len(), evens(7), reversed("abc")
            ) + &format!(" {}", infinite)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[6, 2, 8, 2, 10, 18, 4, 12] 4 31 120 [3, 1, 4] [9, 2, 6] [(0, 3), (3, 1), (6, 2)] \
         [(1, 'a'), (2, 'b'), (3, 'c')] [0, 1, 6, 2] [10, 20, 21, 30, 31, 32] [1, 3] [2, 1, 3] \
         31415926 Some(5) Some(5) true true Some(7) Some(16) [3, 1, 4, 1] [5, 9, 2, 6] [3, 1, 1, 2] \
         [4, 5, 9, 6] Some(\"abc\") Some(1) Some(30) Some(10) 9210 8 [0, 2, 4, 6] cba 140"
    );
    // Rust's rules: adaptors are not `Vec` methods; `sum` needs numbers;
    // `next` needs a mutable iterator.
    rejected("pub fn run() -> i64 { let v = vec![1]; v.map(|x| x).len() } run()");
    rejected(r#"pub fn run() -> i64 { let n: i64 = vec!["a"].into_iter().sum(); n } run()"#);
    rejected("pub fn run() -> i64 { let it = vec![1].into_iter(); it.next().unwrap() } run()");
}

#[test]
fn language_user_iterators() {
    // A crate type implementing `Iterator` gets the adaptors and `for`.
    let value = run_string(
        r#"
        struct Countdown { n: i64 }
        impl Iterator for Countdown {
            type Item = i64;
            fn next(&mut self) -> Option<i64> {
                if self.n == 0 { None } else { self.n -= 1; Some(self.n + 1) }
            }
        }
        pub fn run() -> String {
            let mut c = Countdown { n: 2 };
            let first = c.next();
            let doubled: Vec<i64> = Countdown { n: 4 }.map(|x| x * 2).collect();
            let mut seen = 0;
            let three = Countdown { n: 3 };
            for x in three { seen = seen * 10 + x; }
            let total: i64 = Countdown { n: 100 }.take(3).sum();
            format!("{:?} {:?} {} {}", first, doubled, seen, total)
        }
        run()
    "#,
    );
    assert_eq!(value, "Some(2) [8, 6, 4, 2] 321 297");
}

#[test]
fn language_maps_and_sets() {
    // Rust's `HashMap`, `HashSet`, `BTreeMap` and `BTreeSet`: entries kept
    // sorted by key, so every kind iterates in key order.
    let value = run_string(
        r#"
        use std::collections::{HashMap, HashSet, BTreeMap};
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        enum Tone { Warm, Cool }
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        struct Key { id: i64, name: String }
        #[derive(Debug, Clone, Default)]
        struct Index { by_name: HashMap<String, i64> }
        fn count(words: Vec<&str>) -> HashMap<String, i64> {
            let mut counts = HashMap::new();
            for word in words { *counts.entry(word.to_string()).or_insert(0) += 1; }
            counts
        }
        fn total(map: &HashMap<String, i64>) -> i64 {
            let mut sum = 0;
            for (_, v) in map { sum += v; }
            sum
        }
        pub fn run() -> String {
            let mut m: HashMap<i64, &str> = HashMap::new();
            let first = m.insert(3, "c");
            m.insert(1, "a");
            let replaced = m.insert(3, "C");
            m.insert(2, "b");
            let got = m.get(&2).cloned();
            let missing = m.get(&9).cloned();
            let has = m.contains_key(&1);
            let removed = m.remove(&1);
            let indexed = m[&3];
            let keys: Vec<i64> = m.keys().copied().collect();
            let values: Vec<&str> = m.values().cloned().collect();
            let counts = count(vec!["b", "a", "b", "c", "b"]);
            let mut groups: BTreeMap<bool, Vec<i64>> = BTreeMap::new();
            for n in 1..7 { groups.entry(n % 2 == 0).or_default().push(n); }
            let mut tones = HashMap::new();
            tones.entry(Tone::Cool).or_insert_with(|| 10);
            tones.entry(Tone::Cool).and_modify(|v| *v += 1).or_insert(0);
            tones.entry(Tone::Warm).and_modify(|v| *v += 1).or_insert(5);
            let mut seen = HashSet::new();
            let fresh = seen.insert(4);
            let again = seen.insert(4);
            seen.insert(2);
            let set: HashSet<i64> = vec![3, 1, 3, 2].into_iter().collect();
            let squares: HashMap<i64, i64> = (1..4).map(|x| (x, x * x)).collect();
            let from = BTreeMap::from([(2, 'b'), (1, 'a')]);
            let mut keyed = HashMap::new();
            keyed.insert(Key { id: 2, name: "two".to_string() }, true);
            keyed.insert(Key { id: 1, name: "one".to_string() }, false);
            let mut index = Index::default();
            index.by_name.insert("x".to_string(), 7);
            let copy = index.clone();
            let mut pairs = Vec::new();
            for (k, v) in &squares { pairs.push(k * 10 + v); }
            let mut extended = set.clone();
            extended.extend(vec![9, 0]);
            format!(
                "{:?} {:?} {:?} {:?} {:?} {} {:?} {} {:?} {:?} {:?} {} {:?} {:?} {} {} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {} {:?} {:?} {}",
                m, first, replaced, got, missing, has, removed, indexed, keys, values,
                counts, total(&counts), groups, tones, fresh, again, seen, set, squares,
                from, keyed.len(), copy, set.contains(&2), m.len(), m.is_empty(),
                pairs, extended, squares == (1..4).map(|x| (x, x * x)).collect::<HashMap<i64, i64>>()
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "{2: \"b\", 3: \"C\"} None Some(\"c\") Some(\"b\") None true Some(\"a\") C [2, 3] [\"b\", \"C\"] \
         {\"a\": 1, \"b\": 3, \"c\": 1} 5 {false: [1, 3, 5], true: [2, 4, 6]} {Warm: 5, Cool: 11} \
         true false {2, 4} {1, 2, 3} {1: 1, 2: 4, 3: 9} {1: 'a', 2: 'b'} 2 \
         Index { by_name: {\"x\": 7} } true 2 false [11, 24, 39] {0, 1, 2, 3, 9} true"
    );
    // Fields changed through `&mut self`, generic keys, full paths, nested
    // maps and B-tree sets.
    let value = run_string(
        r#"
        use std::collections::BTreeSet;
        use std::hash::Hash;
        #[derive(Debug, Default, PartialEq)]
        struct Board { cells: std::collections::HashMap<(i64, i64), char> }
        impl Board {
            fn place(&mut self, x: i64, y: i64, c: char) -> Option<char> { self.cells.insert((x, y), c) }
            fn at(&self, x: i64, y: i64) -> Option<char> { self.cells.get(&(x, y)).copied() }
        }
        fn distinct<T: Hash + Eq + Clone>(items: Vec<T>) -> usize {
            let mut seen = std::collections::HashSet::new();
            for item in items { seen.insert(item); }
            seen.len()
        }
        pub fn run() -> String {
            let mut board = Board::default();
            board.place(1, 0, 'x');
            let old = board.place(1, 0, 'o');
            board.place(0, 2, 'x');
            let mut nested: std::collections::HashMap<String, std::collections::HashMap<i64, i64>> =
                std::collections::HashMap::new();
            *nested.entry("a".to_string()).or_default().entry(1).or_insert(0) += 5;
            *nested.entry("a".to_string()).or_default().entry(1).or_insert(0) += 1;
            let mut letters = BTreeSet::new();
            for c in "hello".chars() { letters.insert(c); }
            let removed = letters.remove(&'l');
            let doubled: Vec<String> = board.cells.iter().map(|((x, y), c)| format!("{x}{y}{c}")).collect();
            let owned: Vec<((i64, i64), char)> = board.cells.clone().into_iter().collect();
            let key = "a".to_string();
            format!(
                "{:?} {:?} {:?} {} {:?} {:?} {} {:?} {:?} {:?} {} {:#?}",
                old, board.at(1, 0), board.at(5, 5), distinct(vec![1, 2, 1, 3]), nested,
                letters, removed, doubled, owned, nested.get(&key).map(|inner| inner.len()),
                board == Board::default(), letters
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Some('x') Some('o') None 3 {\"a\": {1: 6}} {'e', 'h', 'o'} true [\"02x\", \"10o\"] \
         [((0, 2), 'x'), ((1, 0), 'o')] Some(1) false {\n    'e',\n    'h',\n    'o',\n}"
    );
    // Rust's rules: keys need `Hash` and `Eq`; `get` takes a reference;
    // changing a map needs it mutable; `f64` is not `Hash`.
    rejected("use std::collections::HashMap; pub fn run() -> i64 { let mut m = HashMap::new(); m.insert(1.5, 1); 0 } run()");
    rejected("use std::collections::HashMap; pub fn run() -> i64 { let mut m = HashMap::new(); m.insert(1, 2); *m.get(1).unwrap() } run()");
    rejected("use std::collections::HashMap; pub fn run() -> i64 { let m: HashMap<i64, i64> = HashMap::new(); m.insert(1, 2); 0 } run()");
    rejected("struct P { x: i64 } use std::collections::HashSet; pub fn run() -> i64 { let mut s = HashSet::new(); s.insert(P { x: 1 }); 0 } run()");
}

#[test]
fn language_iterator_signatures() {
    // `impl Iterator<Item = T>` and `impl IntoIterator<Item = T>` in
    // argument and return position, and `I: Iterator<Item = T>` bounds.
    let value = run_string(
        r#"
        fn evens(n: i64) -> impl Iterator<Item = i64> { (0..n).filter(|x| x % 2 == 0) }
        fn total(items: impl Iterator<Item = i64>) -> i64 { items.sum() }
        fn doubled<I: Iterator<Item = i64>>(items: I) -> Vec<I::Item> { items.map(|x| x * 2).collect() }
        fn longest<'a, I>(words: I) -> usize where I: IntoIterator<Item = &'a str> {
            let mut best = 0;
            for word in words { if word.len() > best { best = word.len(); } }
            best
        }
        fn count_all(items: impl IntoIterator<Item = i64>) -> usize { items.into_iter().count() }
        fn pairs(v: &Vec<i64>) -> impl Iterator<Item = (usize, i64)> + '_ { v.iter().copied().enumerate() }
        pub fn run() -> String {
            let v = vec![1, 2, 3];
            format!(
                "{} {} {:?} {} {} {} {:?} {}",
                total(evens(7)), total(v.iter().copied()), doubled(evens(5)),
                longest(vec!["a", "abc", "ab"]), count_all(v.clone()), count_all(0..4),
                pairs(&v).collect::<Vec<(usize, i64)>>(), evens(10).map(|x| x + 1).sum::<i64>()
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "12 6 [0, 4, 8] 3 3 4 [(0, 1), (1, 2), (2, 3)] 25");
    // Rust's rules: a `Vec` is not an `Iterator`, and the items must match.
    rejected("fn total(items: impl Iterator<Item = i64>) -> i64 { items.sum() } pub fn run() -> i64 { total(vec![1]) } run()");
    rejected("fn total(items: impl Iterator<Item = i64>) -> i64 { items.sum() } pub fn run() -> i64 { total(\"ab\".chars()) } run()");
}

#[test]
fn language_lazy_iterators() {
    // An iterator bound to an immutable local is its chain: binding an
    // infinite one finishes, its sources are read where it is bound, and
    // `rev` after `map`/`filter` runs their closures from the last item.
    let value = run_string(
        r#"
        pub fn run() -> String {
            let squares = (1..).map(|x| x * x);
            let firsts: Vec<i64> = squares.take(3).collect();
            let naturals = 1..;
            let big = naturals.map(|x| x * 3).find(|x| *x > 10);
            let mut v = vec![1, 2];
            let kept = v.clone().into_iter();
            v.push(3);
            let counted = kept.count();
            let mut log = Vec::new();
            let last: Vec<i64> = v.iter().map(|x| { log.push(*x); x * 10 }).rev().take(1).collect();
            let odd: Vec<i64> = v.iter().filter(|x| **x % 2 == 1).rev().copied().collect();
            let back: String = "abc".chars().filter(|c| *c != 'b').rev().collect();
            let evens = (0..10).filter(|x| x % 2 == 0);
            let sum_evens = move || evens.sum::<i64>();
            let mut it = v.iter().map(|x| x + 1);
            let first = it.next();
            format!(
                "{:?} {:?} {} {:?} {:?} {:?} {} {} {:?}",
                firsts, big, counted, last, log, odd, back, sum_evens(), first
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "[1, 4, 9] Some(12) 2 [30] [3] [3, 1] ca 20 Some(2)");
}

#[test]
fn language_discarded_iterators_run_no_stage() {
    // As in Rust, a discarded iterator evaluates its source and closures
    // and runs none of its stages.
    let value = run_string(
        r#"
        pub fn run() -> String {
            let mut made = 0;
            let mut source = || { made += 1; vec![1, 2] };
            source().into_iter().map(|x| x * 2);
            let mut ran = 0;
            [3, 4].iter().map(|x| { ran += 1; x + 1 });
            let _ = [3, 4].iter().map(|x| { ran += 1; x + 1 });
            let total: i64 = [5, 6].iter().map(|x| { ran += 1; x * 1 }).sum();
            format!("{} {} {}", made, ran, total)
        }
        run()
    "#,
    );
    assert_eq!(value, "1 2 11");
}

#[test]
fn language_std_reverse() {
    // `std::cmp::Reverse`: Rust's tuple struct ordering its value backwards,
    // as a sort key, alone, in tuples, as a map key and in a derived `Ord`.
    let value = run_string(
        r#"
        use std::cmp::Reverse;
        use std::collections::BTreeSet;
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
        struct Rank { score: Reverse<i64>, name: String }
        fn top(v: &Vec<(String, i64)>) -> Vec<String> {
            let mut sorted = v.clone();
            sorted.sort_by_key(|p| (Reverse(p.1), p.0.clone()));
            sorted.iter().map(|(name, _)| name.clone()).collect()
        }
        pub fn run() -> String {
            let mut v = vec![3, 1, 4, 1, 5];
            v.sort_by_key(|x| Reverse(*x));
            let words = vec![("b".to_string(), 2), ("a".to_string(), 2), ("c".to_string(), 9)];
            let r = Reverse(3);
            let less = Reverse(5) < Reverse(2);
            let ordering = Reverse("a").cmp(&Reverse("b"));
            let set: BTreeSet<Reverse<i64>> = vec![Reverse(1), Reverse(3), Reverse(2)].into_iter().collect();
            let mut ranks = vec![
                Rank { score: Reverse(1), name: "x".to_string() },
                Rank { score: Reverse(7), name: "y".to_string() },
            ];
            ranks.sort();
            let best = vec![2, 8, 5].into_iter().max_by_key(|x| Reverse(*x));
            let typed: std::cmp::Reverse<i64> = std::cmp::Reverse(4);
            format!(
                "{:?} {:?} {} {:?} {} {:?} {:?} {:?} {:?} {} {}",
                v, top(&words), r.0, r, less, ordering, set, ranks[0], best,
                typed.0, Reverse(1) == Reverse(1)
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[5, 4, 3, 1, 1] [\"c\", \"a\", \"b\"] 3 Reverse(3) true Greater \
         {Reverse(3), Reverse(2), Reverse(1)} Rank { score: Reverse(7), name: \"y\" } Some(2) 4 true"
    );
    // Rust's rules: `Reverse<f64>` is not `Ord`.
    rejected("use std::cmp::Reverse; pub fn run() -> i64 { let r = Reverse(1.5); let o = r.cmp(&r); 0 } run()");
}

#[test]
fn language_mutable_iteration_and_string_pieces() {
    // Tuple-struct parameter patterns, `pub (A, B)` fields and `t.0.1`,
    // mutable iteration, `peekable`, `unzip`, string pieces, `len` of an
    // exact-size chain, and an array literal followed by a chain.
    let value = run_string(
        r#"
        use std::collections::HashMap;
        struct Meters(i64);
        struct Span(pub (i64, i64));
        fn double(Meters(m): Meters) -> i64 { m * 2 }
        fn width(Span((a, b)): Span) -> i64 { b - a }
        pub fn run() -> String {
            let span = Span((2, 9));
            let mut v = vec![1, 2, 3, 4];
            for x in v.iter_mut() { if *x == 2 { continue; } *x *= 10; }
            for x in &mut v { *x += 1; }
            for (i, x) in v.iter_mut().enumerate() { *x += i * 100; }
            v.iter_mut().for_each(|x| *x -= 1);
            let mut groups = vec![vec![1], vec![]];
            for g in groups.iter_mut() { g.push(7); }
            let mut scores: HashMap<&str, i64> = HashMap::new();
            scores.insert("a", 1);
            scores.insert("b", 2);
            for s in scores.values_mut() { *s *= 3; }
            for (k, s) in scores.iter_mut() { if *k == "b" { *s += 1; } }
            let mut tokens = Vec::new();
            let mut chars = "12+3".chars().peekable();
            while let Some(c) = chars.next() {
                if c == '+' { tokens.push("plus".to_string()); continue; }
                let mut number = c.to_string();
                while let Some(d) = chars.next_if(|d| *d != '+') { number.push(d); }
                tokens.push(number);
            }
            let first = chars.peek().is_none();
            let (names, ages): (Vec<&str>, Vec<i64>) = vec![("ann", 3), ("bo", 5)].into_iter().unzip();
            let text = "one two\nthree  four\n";
            let lines: Vec<&str> = text.lines().collect();
            let words: Vec<&str> = text.split_whitespace().collect();
            let fields: Vec<&str> = "a,b,,c".split(',').collect();
            let parts: Vec<String> = "x--y".split("--").map(|s| s.to_uppercase()).collect();
            let mut calls = 0;
            let n = v.iter().map(|x| { calls += 1; x + 1 }).len();
            let m = (0..5).len() + (1..=3).len() + v.iter().enumerate().skip(1).len();
            let flat: Vec<i64> = vec![Some(1), None, Some(3)].into_iter().flatten().collect();
            format!(
                "{} {} {} {:?} {:?} {:?} {:?} {} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {} {:?}",
                double(Meters(4)), width(Span((1, 5))), span.0.1, v, groups, scores,
                tokens, first, names, ages, lines, words, fields, parts, n, calls, m, flat.len(), flat
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "8 4 9 [10, 102, 230, 340] [[1, 7], [7]] {\"a\": 3, \"b\": 7} [\"12\", \"plus\", \"3\"] true \
         [\"ann\", \"bo\"] [3, 5] [\"one two\", \"three  four\"] [\"one\", \"two\", \"three\", \"four\"] \
         [\"a\", \"b\", \"\", \"c\"] [\"X\", \"Y\"] 4 0 11 2 [1, 3]"
    );
    // Rust's rules: `Chars` and `Filter` have no `len`; `iter_mut` needs a
    // mutable binding; `peek` needs a mutable iterator.
    rejected(r#"pub fn run() -> i64 { "ab".chars().len() } run()"#);
    rejected("pub fn run() -> i64 { let v = vec![1]; v.iter().filter(|x| **x > 0).len() } run()");
    rejected("pub fn run() -> i64 { let v = vec![1]; for x in v.iter_mut() { *x += 1; } 0 } run()");
    rejected("pub fn run() -> i64 { let it = vec![1].into_iter().peekable(); *it.peek().unwrap() } run()");
}

#[test]
fn language_map_get_mut() {
    // `if let Some(v) = map.get_mut(&k)`: `v` is the value's place.
    let value = run_string(
        r#"
        use std::collections::HashMap;
        pub fn run() -> String {
            let mut stock: HashMap<String, Vec<i64>> = HashMap::new();
            stock.insert("a".to_string(), vec![1]);
            let key = "a".to_string();
            if let Some(items) = stock.get_mut(&key) { items.push(2); }
            let missing = if let Some(items) = stock.get_mut("b") { items.len() } else { 0 };
            let mut counts = HashMap::new();
            counts.insert(1, 10);
            if let Some(n) = counts.get_mut(&1) { *n += 5; } else if counts.is_empty() { }
            format!("{:?} {} {:?}", stock, missing, counts)
        }
        run()
    "#,
    );
    assert_eq!(value, "{\"a\": [1, 2]} 0 {1: 15}");
}

#[test]
fn language_numeric_kinds() {
    // Rust's integer and float kinds: suffixes, literal inference, `as`
    // with wrapping, truncation and saturation, `usize` lengths and indexes,
    // and debug Rust's overflow panics.
    let value = run_string(
        r#"
        struct Pixel { r: u8, g: u8, b: u8 }
        fn mean(values: &Vec<u32>) -> f32 {
            let mut total = 0;
            for v in values { total += v; }
            total as f32 / values.len() as f32
        }
        fn at(v: &Vec<i64>, i: usize) -> i64 { v[i] }
        pub fn run() -> String {
            let p = Pixel { r: 200, g: 100, b: 3u8 };
            let wide = p.r as u32 + p.g as u32 + 1u32;
            let v = vec![10, 20, 30];
            let mut i = 0;
            let mut sum = 0;
            while i < v.len() { sum += v[i]; i += 1; }
            let last = v[v.len() - 1];
            let n: usize = v.len();
            let signed = -1i32;
            let float = 2.9f64;
            let big = 300;
            format!(
                "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                wide, sum, last, n, at(&v, 1), mean(&vec![1, 2, 4]),
                big as u8, -1i64 as u8, signed as u32, 257u16 as i8, float as i64,
                -float as u8, 1e10 as i32, 'a' as u32, 97u8 as char
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "301 60 30 3 20 2.3333333 44 255 4294967295 1 2 0 2147483647 97 a"
    );
    // `MIN`/`MAX`, Rust's lossless `From` impls, the sign and rounding
    // methods, `pow` with its `u32` exponent.
    let value = run_string(
        r#"
        pub fn run() -> String {
            let small: u8 = 7;
            let wide = i64::from(small) + i64::from(u8::MAX) + u32::from(small) as i64;
            let f = f64::from(1.5f32) + f64::from(2i32);
            let n: i32 = -5;
            let x = 2.5f64;
            format!(
                "{} {} {} {} {} {} {} {} {} {}",
                wide, f, i8::MIN, u16::MAX, n.abs(), n.signum(), x.floor(), x.round(),
                2u64.pow(10), (n.abs() as u8).pow(2)
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "269 3.5 -128 65535 5 -1 2 3 1024 25");
    rejected("pub fn run() -> i64 { let x: u8 = 16; x.pow(2) as i64 } run()");
    // Debug Rust panics on overflow of the operation's kind.
    let overflow =
        rejected("pub fn run() -> i64 { let x: u8 = 250; let y = x + 10; y as i64 } run()");
    assert!(
        overflow.contains("attempt to add with overflow"),
        "{overflow}"
    );
    let underflow = rejected(
        "pub fn run() -> i64 { let v: Vec<i64> = Vec::new(); (v.len() - 1) as i64 } run()",
    );
    assert!(
        underflow.contains("attempt to subtract with overflow"),
        "{underflow}"
    );
    rejected("pub fn run() -> i64 { let mut x: i8 = 100; x *= 2; 0 } run()");
    // Kinds do not mix; an index is a `usize`; `-` needs a signed kind.
    rejected("pub fn run() -> i64 { let a: i32 = 1; let b: i64 = 2; (a + b) as i64 } run()");
    rejected("pub fn run() -> i64 { let v = vec![1]; let i: i64 = 0; v[i] } run()");
    rejected("pub fn run() -> i64 { let v = vec![1]; v.len() } run()");
    rejected("pub fn run() -> i64 { let x: u32 = 1; (-x) as i64 } run()");
    rejected("pub fn run() -> i64 { let x = 256u8; 0 } run()");
    rejected("pub fn run() -> i64 { (300 as u8) as i64 } run()");
    rejected(r#"pub fn run() -> i64 { "1" as i64 } run()"#);
}

#[test]
fn language_casts_after_postfix_expressions() {
    // `as` binds tighter than binary operators and looser than unary ones,
    // after method calls, fields, indexes, calls and other casts.
    let value = run_string(
        r#"
        struct P { x: i32 }
        fn half(n: u32) -> u32 { n / 2 }
        pub fn run() -> String {
            let v = vec![4, -9, 16];
            let p = P { x: -3 };
            let r = &v[1];
            let len = v.iter().len() as i64;
            let a = v[1].abs() as u8;
            let b = -p.x as u8 + 1;
            let c = 2 * p.x as i64 * 3;
            let d = half(v[2] as u32) as f64 / 4.0;
            let e = *r as u8 as char as u32;
            let f = v.iter().map(|x| *x as f64 / 2.0).sum::<f64>();
            let g = (v.len() as i64 - 1) as usize;
            let h = v[v.len() as i64 as usize - 1];
            format!("{} {} {} {} {} {} {} {} {}", len, a, b, c, d, e, f, g, h)
        }
        run()
    "#,
    );
    assert_eq!(value, "3 9 4 -18 2 247 5.5 2 16");
    // Rust rejects a comparison right after a cast's type.
    rejected(
        "pub fn run() -> i64 { let v = vec![1]; if v.len() as i64 < 2 { 1 } else { 0 } } run()",
    );
}

#[test]
fn language_slices() {
    // `&[T]` in signatures, range indexes of arrays,
    // `Vec`s, slices and strings (by bytes), and the slice methods.
    let value = run_string(
        r#"
        fn total(values: &[i64]) -> i64 { values.iter().sum() }
        fn widest(rows: &[Vec<i64>]) -> usize { rows.iter().map(|r| r.len()).max().unwrap_or(0) }
        pub fn run() -> String {
            let v = vec![1, 2, 3, 4, 5];
            let fixed = [7, 8, 9];
            let middle = &v[1..3];
            let head: &[i64] = &v[..2];
            let tail = &v[3..];
            let all = &v[..];
            let closed = &v[1..=3];
            let (left, right) = v.split_at(2);
            let text = "héllo";
            let (a, b) = text.split_at(3);
            format!(
                "{:?} {:?} {:?} {} {:?} {} {} {} {:?} {:?} {:?} {:?} {:?} {} {:?} {:?} {} {} {} {}",
                middle, head, tail, all.len(), closed, total(&v[2..]), total(&fixed), total(&v),
                middle.to_vec(), v.first(), v.last(), middle.get(1), middle.get(5),
                closed.contains(&3), left, right, &text[0..1], &text[3..], a, b
            ) + &format!(" {} {:?} {}", widest(&[vec![1], vec![1, 2]]), v[1..4].iter().rev().collect::<Vec<_>>(), middle.iter().map(|x| x * 10).sum::<i64>())
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[2, 3] [1, 2] [4, 5] 5 [2, 3, 4] 12 24 15 [2, 3] Some(1) Some(5) Some(3) None true [1, 2] [3, 4, 5] h llo hé llo 2 [4, 3, 2] 50"
    );
    // Rust's panics: a range past the end, a reversed range, a string index
    // inside a `char`.
    let past = rejected("pub fn run() -> i64 { let v = vec![1, 2]; v[1..3].len() as i64 } run()");
    assert!(
        past.contains("range end index 3 out of range for slice of length 2"),
        "{past}"
    );
    rejected("pub fn run() -> i64 { let v = vec![1, 2]; let (a, b) = (2, 1); v[a..b].len() as i64 } run()");
    let boundary = rejected(r#"pub fn run() -> i64 { let s = "é"; s[0..1].len() as i64 } run()"#);
    assert!(boundary.contains("not a char boundary"), "{boundary}");
    rejected("pub fn run() -> i64 { let v = vec![1]; let i: i64 = 0; v[i..].len() as i64 } run()");
}

#[test]
fn language_default_binding_modes() {
    // RFC 2005: a non-reference pattern matched through `&T` binds by
    // reference, in `match`, `if let`, `let`, `for` and closure parameters.
    let value = run_string(
        r#"
        use std::collections::HashMap;
        enum Shape { Circle(i64), Square(i64) }
        fn area(shape: &Shape) -> i64 {
            match shape { Shape::Circle(r) => *r * 3, Shape::Square(side) => side * side }
        }
        pub fn run() -> String {
            let pairs = vec![("a".to_string(), 3), ("b".to_string(), 5)];
            let total: i64 = pairs.iter().map(|(_, n)| *n).sum();
            let names: Vec<String> = pairs.iter().map(|(s, _)| s.clone()).collect();
            let firsts: Vec<i64> = pairs.iter().filter(|(_, n)| *n > 3).map(|(_, n)| *n).collect();
            let opt = Some(7);
            let seven = if let Some(x) = &opt { *x } else { 0 };
            let pair = (1, "z".to_string());
            let (one, z) = &pair;
            let mut map = HashMap::new();
            map.insert(1, 10);
            map.insert(2, 20);
            let mut sum = 0;
            for (k, v) in &map { sum += *k * *v; }
            let mut seen = 0;
            for (i, (s, n)) in pairs.iter().enumerate() { seen += i as i64 + *n + s.len() as i64; }
            for &(_, n) in &pairs { seen += n; }
            let shapes = vec![Shape::Circle(2), Shape::Square(3)];
            let areas: i64 = shapes.iter().map(area).sum();
            let nested = Some((4, Some(5)));
            let deep = match &nested { Some((a, Some(b))) => *a + *b, _ => 0 };
            format!("{} {:?} {:?} {} {} {} {} {} {} {}", total, names, firsts, seven, *one, z, sum, seen, areas, deep)
        }
        run()
    "#,
    );
    assert_eq!(value, "8 [\"a\", \"b\"] [5] 7 1 z 50 19 15 9");
    // The bindings are references: Rust rejects them where values are due.
    for source in [
        "pub fn run() -> i64 { let pair = (1, 2); let (a, _) = &pair; let x: i64 = a; x } run()",
        "pub fn run() -> i64 { let v = vec![(1, 2)]; v.iter().map(|(a, _)| -> i64 { a }).sum() } run()",
    ] {
        let error = rejected(source);
        assert!(error.contains("expected `i64`, found `&"), "{error}");
    }
}

#[test]
fn language_default_binding_mode_through_reference_members() {
    // Below a reference every binding is one more reference: a member
    // that is itself `&i64` binds `&&i64`, in `let`, closure parameters,
    // `ref`, `@`, `if let` and `match`.
    let value = run_string(
        r#"
        pub fn run() -> String {
            let n = 5;
            let t = (1, &n);
            let r = &t;
            let (_, x) = r;
            let v = vec![1, 2, 3];
            let big: Vec<(usize, &i64)> = v.iter().enumerate().filter(|(_, x)| **x > 1).collect();
            let a = match t { (_, ref y) => **y };
            let b = match r { (_, y @ _) => **y };
            let c = if let Some((_, y)) = &Some(t) { **y } else { 0 };
            let d = match &Some(&n) { Some(y) => **y, None => 0 };
            format!("{} {:?} {} {} {} {}", **x, big, a, b, c, d)
        }
        run()
    "#,
    );
    assert_eq!(value, "5 [(1, 2), (2, 3)] 5 5 5 5");
    // One `*` leaves a reference, as rustc's E0308 says.
    let error = rejected(
        "pub fn run() -> i64 { let n: i64 = 5; let t = (1, &n); let r = &t; let (_, x) = r; let y: i64 = *x; y } run()",
    );
    assert!(error.contains("expected `i64`, found `&i64`"), "{error}");
}

#[test]
fn language_char_vec_and_set_methods() {
    // `char`'s classification, case and digit methods; a `Vec` changed in
    // place; set algebra; `BTreeMap::range`; `entry` on a field.
    let value = run_string(
        r#"
        use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
        #[derive(Default)]
        struct Tally { counts: HashMap<String, i64>, seen: Vec<String> }
        impl Tally {
            fn add(&mut self, word: &str) {
                *self.counts.entry(word.to_string()).or_insert(0) += 1;
                self.counts.entry("all".to_string()).or_default();
                self.seen.push(word.to_string());
            }
        }
        pub fn run() -> String {
            let c = 'q';
            let chars = format!(
                "{}{} {} {} {} {} {} {:?} {:?} {:?} {:?} {}",
                c.to_ascii_uppercase(), 'Q'.to_ascii_lowercase(), c.is_alphabetic(), '7'.is_numeric(),
                '_'.is_alphanumeric(), ' '.is_whitespace(), 'x'.is_ascii_digit(), '7'.to_digit(10),
                'f'.to_digit(16), char::from_digit(4, 10), char::from_u32(65), 'é'.len_utf8()
            );
            let mut v = vec![3, 1, 1, 4, 1, 5, 9, 2, 6];
            v.insert(1, 7);
            let removed = v.remove(0);
            v.swap(0, 1);
            v.dedup();
            v.retain(|x| *x != 9);
            v.extend(vec![8, 8]);
            v.extend(&[0]);
            let drained: Vec<i64> = v.drain(1..3).collect();
            v.reverse();
            let mut w = v.clone();
            w.truncate(3);
            let back: Vec<i64> = v.iter().rev().copied().collect();
            if let Some(first) = w.get_mut(0) { *first *= 10; }
            if let Some(x) = w.get_mut(10) { *x = 0; } else { v.clear(); v.push(5); }
            let a: HashSet<i64> = [1, 2, 3, 4].into_iter().collect();
            let b: HashSet<i64> = [3, 4, 5].into_iter().collect();
            let union: BTreeSet<i64> = a.union(&b).copied().collect();
            let common: Vec<i64> = a.intersection(&b).cloned().collect();
            let only: Vec<&i64> = a.difference(&b).collect();
            let either = a.symmetric_difference(&b).count();
            let small: HashSet<i64> = [3].into_iter().collect();
            let mut m = BTreeMap::new();
            for k in 1..8 { m.insert(k, k * k); }
            let mid: Vec<(i64, i64)> = m.range(2..5).map(|(k, v)| (*k, *v)).collect();
            let tail: Vec<&i64> = m.range(6..).map(|(k, _)| k).collect();
            let head = m.range(..=2).count();
            let mut tally = Tally::default();
            tally.add("x");
            tally.add("x");
            tally.add("y");
            let mut counts: Vec<(String, i64)> = tally.counts.into_iter().collect();
            counts.sort();
            format!(
                "{} | {} {:?} {:?} {:?} {:?} | {:?} {:?} {:?} {} {} {} {} | {:?} {:?} {} | {:?} {}",
                chars, removed, v, drained, w, back, union, common, only, either,
                small.is_subset(&a), a.is_superset(&small), a.is_disjoint(&b), mid, tail, head,
                counts, tally.seen.len()
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Qq true true false true false Some(7) Some(15) Some('4') Some('A') 2 | 3 \
         [5] [7, 1] [0, 8, 8] [1, 4, 1, 5, 2, 6, 8, 8, 0] | {1, 2, 3, 4, 5} [3, 4] [1, 2] 3 \
         true true false | [(2, 4), (3, 9), (4, 16)] [6, 7] 2 | [(\"all\", 0), (\"x\", 2), (\"y\", 1)] 3"
    );
    // Rust's panics.
    let insert = rejected("pub fn run() -> i64 { let mut v = vec![1]; v.insert(3, 2); 0 } run()");
    assert!(
        insert.contains("insertion index (is 3) should be <= len (is 1)"),
        "{insert}"
    );
    let remove =
        rejected("pub fn run() -> i64 { let mut v: Vec<i64> = Vec::new(); v.remove(0) } run()");
    assert!(
        remove.contains("removal index (is 0) should be < len (is 0)"),
        "{remove}"
    );
    rejected("pub fn run() -> i64 { let v = vec![1]; v.reverse(); 0 } run()");
}

#[test]
fn language_mutable_reference_parameters() {
    // A free function's `&mut` parameter (`&mut [T]`, `&mut Vec<T>`, `&mut
    // i64`) changes the caller's place: a local, an element, a field, or
    // the caller's own `&mut` parameter; `and_modify` takes such a function.
    let value = run_string(
        r#"
        use std::collections::HashMap;
        struct Bag { items: Vec<i64> }
        fn double_all(values: &mut [i64]) { for v in values.iter_mut() { *v *= 2; } }
        fn fill(v: &mut Vec<i64>, n: i64) -> usize {
            if n > 0 { v.push(n); fill(v, n - 1); }
            v.len()
        }
        fn bump(n: &mut i64) { *n += 1; }
        fn reset(first: &mut [i64]) { first[0] = 0; }
        pub fn run() -> String {
            let mut v = vec![1, 2, 3];
            double_all(&mut v);
            let mut w = Vec::new();
            let filled = fill(&mut w, 3);
            let mut n = 5;
            bump(&mut n);
            let mut grid = vec![vec![1, 1], vec![2, 2]];
            reset(&mut grid[1]);
            let mut bag = Bag { items: vec![4] };
            fill(&mut bag.items, 2);
            let mut counts = HashMap::new();
            counts.insert("a", 1);
            counts.entry("a").and_modify(bump).or_insert(0);
            format!("{:?} {:?} {} {} {:?} {:?} {:?}", v, w, filled, n, grid, bag.items, counts)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[2, 4, 6] [3, 2, 1] 3 6 [[1, 1], [0, 2]] [4, 2, 1] {\"a\": 2}"
    );
    // Rust's rules: the place is mutable, borrowed with `&mut`; a `&mut`
    // borrow kept in a local is the place.
    rejected("fn bump(n: &mut i64) { *n += 1; } pub fn run() -> i64 { let n = 1; bump(&mut n); n } run()");
    rejected(
        "fn bump(n: &mut i64) { *n += 1; } pub fn run() -> i64 { let mut n = 1; bump(n); n } run()",
    );
    assert_eq!(
        run("pub fn run() -> i64 { let mut n = 1; let r = &mut n; *r += 1; n } run()"),
        2
    );
}

#[test]
fn language_struct_variants_and_struct_patterns() {
    // Enum struct variants built with `{ .. }` (shorthand too), matched by
    // field name, derived `Debug`/`PartialEq`/`Ord`/`Clone`/`Hash`; struct
    // patterns in `match`, `let`, `for` and closures; `matches!`.
    let value = run_string(
        r#"
        use std::collections::HashSet;
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        enum Shape { Dot, Rect { w: i64, h: i64 }, Named { name: String, sides: i64 }, Pair(i64, i64) }
        #[derive(Debug, Clone, PartialEq)]
        struct Point { x: i64, y: i64 }
        fn area(shape: &Shape) -> i64 {
            match shape {
                Shape::Rect { w: 0, .. } | Shape::Dot => 0,
                Shape::Rect { w, h } => w * h,
                Shape::Named { sides, .. } if *sides > 4 => 99,
                Shape::Named { name, sides: n } => name.len() as i64 + n,
                Shape::Pair { .. } => -1,
            }
        }
        pub fn run() -> String {
            let h = 3;
            let shapes = vec![
                Shape::Rect { h, w: 2 },
                Shape::Named { name: "tri".to_string(), sides: 3 },
                Shape::Rect { w: 0, h: 9 },
                Shape::Named { sides: 6, name: String::new() },
                Shape::Dot,
                Shape::Pair(1, 2),
            ];
            let areas: Vec<i64> = shapes.iter().map(area).collect();
            let mut sorted = shapes.clone();
            sorted.sort();
            let set: HashSet<Shape> = shapes.iter().cloned().collect();
            let p = Point { x: 1, y: 2 };
            let Point { x, .. } = p.clone();
            let q = Point { y: 5, ..p.clone() };
            let moved = match q { Point { x: 1, y } => y, Point { .. } => 0 };
            let points = vec![p.clone(), Point { x: 3, y: 4 }];
            let mut ys = 0;
            for Point { y, .. } in &points { ys += *y; }
            let xs: Vec<i64> = points.iter().map(|Point { x, .. }| *x).collect();
            let nested = Some(Shape::Rect { w: 4, h: 5 });
            let inner = if let Some(Shape::Rect { w, h: 5 }) = nested { w } else { 0 };
            format!(
                "{:?} {:?} {:?} {} {} {} {} {} {:?} {} {} {} {}",
                shapes[0], shapes[3], areas, shapes[0] == Shape::Rect { w: 2, h: 3 },
                shapes[0] < shapes[1], set.len(), x, moved, xs, ys, inner,
                matches!(nested, Some(Shape::Rect { w: 4, .. })),
                matches!(shapes[1], Shape::Named { sides, .. } if sides > 3)
            ) + &format!(" {:?}", sorted.last())
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Rect { w: 2, h: 3 } Named { name: \"\", sides: 6 } [6, 6, 0, 99, 0, -1] true true 6 1 5 \
         [1, 3] 6 4 true false Some(Pair(1, 2))"
    );
    // A `match` after other bindings reads its scrutinee, not a neighbour
    // (the optimizer kept a `let` the parser's variable indexes count).
    let value = run_string(
        r#"pub fn run() -> String {
            let n = Some(4);
            let i = 1;
            let j = match n { Some(w) => w, _ => 0 };
            format!("{} {}", i, j)
        } run()"#,
    );
    assert_eq!(value, "1 4");
    // Rust's rules: struct variants are built and matched by name, every
    // field named once unless `..` ends the pattern.
    for source in [
        "enum E { V { x: i64 } } pub fn run() -> i64 { let e = E::V(1); 0 } run()",
        "enum E { V { x: i64 } } pub fn run() -> i64 { let e = E::V { y: 1 }; 0 } run()",
        "enum E { V { x: i64, y: i64 } } pub fn run() -> i64 { let e = E::V { x: 1 }; 0 } run()",
        "enum E { V { x: i64, y: i64 } } pub fn run() -> i64 { match (E::V { x: 1, y: 2 }) { E::V { x } => x } } run()",
        "enum E { V { x: i64 } } pub fn run() -> i64 { match (E::V { x: 1 }) { E::V(x) => x } } run()",
        "struct P { x: i64 } pub fn run() -> i64 { let P { z } = P { x: 1 }; z } run()",
    ] {
        rejected(source);
    }
}

#[test]
fn language_bit_operators_and_integer_methods() {
    // `& | ^ ! << >>` and their assignments at Rust's precedence, on every
    // kind and on `bool`; `checked_*`/`wrapping_*`/`saturating_*`/
    // `overflowing_*`, bit counts, rotations, Euclidean division;
    // `TryFrom`/`TryInto` among integers.
    let value = run_string(
        r#"
        use std::convert::TryInto;
        pub fn run() -> String {
            let (a, b) = (12, 10);
            let mut c = 12i32;
            c &= 10; c |= 1; c ^= 3; c <<= 2; c >>= 1;
            let byte: u8 = 200;
            let small: i8 = -128;
            let flags = true & !false | false ^ true;
            let ops = format!(
                "{} {} {} {} {} {} {} {} {} {} {} {} {}",
                a & b, a | b, a ^ b, !a, a << 2, -a >> 1, c, !byte, byte << 1, byte >> 3,
                1 + 2 << 3, 6 & 3 == 2, flags
            );
            let checked = format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                5i64.checked_add(1), i64::MAX.checked_add(1), 3u8.checked_sub(4), 7.checked_div(0),
                small.checked_neg(), 2u32.checked_pow(31), 2u32.checked_pow(32)
            );
            let wrapping = format!(
                "{} {} {} {} {} {}",
                250u8.wrapping_add(10), 0u8.wrapping_sub(1), small.wrapping_neg(), 100i8.wrapping_mul(3),
                small.wrapping_div(-1), 3u8.wrapping_pow(5)
            );
            let saturating = format!(
                "{} {} {} {} {}",
                250u8.saturating_add(10), 3u8.saturating_sub(4), 100i8.saturating_mul(-2),
                small.saturating_div(-1), i64::MAX.saturating_add(1)
            );
            let overflowing = format!(
                "{:?} {:?} {:?}",
                250u8.overflowing_add(10), 5i32.overflowing_sub(2), small.overflowing_neg()
            );
            let bits = format!(
                "{} {} {} {} {} {} {} {} {} {} {} {} {}",
                12i64.count_ones(), 12u8.count_zeros(), 1u8.leading_zeros(), 0i32.trailing_zeros(),
                0b1001_0000u8.rotate_left(2), 1u8.rotate_right(1), (-7).rem_euclid(3),
                (-7).div_euclid(3), 3u8.abs_diff(10), (-5i32).abs_diff(5), 64u32.is_power_of_two(),
                1000u32.ilog10(), 9u64.ilog2()
            );
            let fits: Result<u8, _> = u8::try_from(255i64);
            let wide = i8::try_from(200u8);
            let into: u16 = 70000i64.try_into().unwrap_or(7);
            let back: Result<i32, _> = (-1i64).try_into();
            format!(
                "{} | {} | {} | {} | {} | {} | {:?} {} {} {:?}",
                ops, checked, wrapping, saturating, overflowing, bits, fits, wide.is_err(), into, back
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "8 14 6 -13 48 -6 20 55 144 25 24 true true | Some(6) None None None None \
         Some(2147483648) None | 4 255 -128 44 -128 243 | 255 0 -128 127 \
         9223372036854775807 | (4, true) (3, false) (-128, true) | 2 6 7 32 66 128 2 -3 7 \
         10 true 3 3 | Ok(255) true 7 Ok(-1)"
    );
    // Rust's panics and rules.
    for (source, panic) in [
        (
            "pub fn run() -> i64 { let s = 64; 1 << s } run()",
            "attempt to shift left with overflow",
        ),
        (
            "pub fn run() -> i64 { let s = -1; 8 >> s } run()",
            "attempt to shift right with overflow",
        ),
        (
            "pub fn run() -> i64 { let n: u8 = 1; (n << 8u32) as i64 } run()",
            "attempt to shift left with overflow",
        ),
        (
            "pub fn run() -> i64 { let z = 0; 5i64.wrapping_div(z) } run()",
            "attempt to divide by zero",
        ),
        (
            "pub fn run() -> i64 { let z = 0; 5i64.rem_euclid(z) } run()",
            "attempt to calculate the remainder with a divisor of zero",
        ),
    ] {
        let error = rejected(source);
        assert!(error.contains(panic), "{error}");
    }
    rejected("pub fn run() -> i64 { let a: i32 = 1; let b: i64 = 2; (a & b) as i64 } run()");
    rejected("pub fn run() -> i64 { let x = 1.5; !x; 0 } run()");
    rejected("pub fn run() -> i64 { let x = true; (x << 1) as i64 } run()");
    rejected("pub fn run() -> i64 { let x: u8 = 1; -x as i64 } run()");
    rejected("pub fn run() -> i64 { 5i64.is_power_of_two(); 0 } run()");
}

#[test]
fn language_full_unsigned_range() {
    // `u64` and `usize` hold their full range: the runtime keeps their
    // bits in an `i64`, and their arithmetic, ordering, text and casts are
    // unsigned.
    let value = run_string(
        r#"
        #[derive(Debug, Clone, Copy, PartialEq)]
        struct Hash { bits: u64, size: usize }
        fn smallest(values: &[usize]) -> usize {
            let mut best = usize::MAX;
            for v in values { if *v < best { best = *v; } }
            best
        }
        pub fn run() -> String {
            let max = u64::MAX;
            let wrapped = -1i64 as usize;
            let half = max / 2 + 1;
            let big: u64 = 1 << 63;
            let h = Hash { bits: big + 5, size: usize::MAX - 1 };
            let mut n: usize = 0;
            n = n.wrapping_sub(1);
            format!(
                "{} {} {} {} {} {} {} {:?} {} {} {} {} {:?} {} {} {:?} {} {} {} {:x} {}",
                max, usize::MAX, wrapped, half, big > 5, 5 < big, max.to_string(), h,
                smallest(&[7, 3, 9]), smallest(&[]), big.max(3),
                3u64.cmp(&big) == std::cmp::Ordering::Less, (max as f64, max as u32, max as i64),
                3.0e19 as u64, -5.0 as u64, big.checked_add(big), u64::try_from(-1i64).is_err(),
                n, max % 10, max, max >> 60
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "18446744073709551615 18446744073709551615 18446744073709551615 9223372036854775808 \
         true true 18446744073709551615 Hash { bits: 9223372036854775813, size: 18446744073709551614 } \
         3 18446744073709551615 9223372036854775808 true (1.8446744073709552e19, 4294967295, -1) \
         18446744073709551615 0 None true 18446744073709551615 5 ffffffffffffffff 15"
    );
    for (source, panic) in [
        (
            "pub fn run() -> i64 { let a = u64::MAX; (a + 1) as i64 } run()",
            "attempt to add with overflow",
        ),
        (
            "pub fn run() -> i64 { let a: usize = 0; (a - 1) as i64 } run()",
            "attempt to subtract with overflow",
        ),
        (
            "pub fn run() -> i64 { let a = u64::MAX; (a * 2) as i64 } run()",
            "attempt to multiply with overflow",
        ),
        (
            "pub fn run() -> i64 { let a: u64 = 2; a.pow(64) as i64 } run()",
            "attempt to exponentiate with overflow",
        ),
        (
            "pub fn run() -> i64 { let mut a: usize = 3; a -= 4; a as i64 } run()",
            "attempt to subtract with overflow",
        ),
    ] {
        let error = rejected(source);
        assert!(error.contains(panic), "{error}");
    }
    // No lossless `From<u64>` for `i64`.
    rejected("pub fn run() -> i64 { let a: u64 = 1; i64::from(a) } run()");
}

#[test]
fn language_i128_and_u128() {
    // An `i128` or a `u128` is an `i64` while it fits one and a boxed Rust
    // value past it: literals, casts, operators, methods, text, parsing,
    // ordering, keys and generic code all see the number.
    let value = run_string(
        r#"
        use std::collections::BTreeMap;
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
        struct Big { id: u128, delta: i128 }
        fn twice<T: std::ops::Add<Output = T> + Copy>(t: T) -> T { t + t }
        pub fn run() -> String {
            let a: i128 = 170141183460469231731687303715884105727;
            let b = u128::MAX;
            let c = 1u128 << 100;
            let d: i128 = -(1 << 90);
            let m = u64::MAX;
            let mut keys: BTreeMap<u128, i32> = BTreeMap::new();
            keys.insert(c, 1);
            keys.insert(5, 2);
            let mut bigs = vec![Big { id: c, delta: d }, Big { id: 1, delta: 2 }];
            bigs.sort();
            let parsed: u128 = "340282366920938463463374607431768211455".parse().unwrap();
            let v: Vec<u128> = vec![c, 5];
            let s: u128 = v.iter().sum();
            format!(
                "{} {} {} {} {} {:?} {:x} {} {} {} {:?} {:?} {:?} {} {} {} {} {} {} {}",
                a, b, b / 3, d * 2, i128::MIN, 5i128.checked_mul(i128::MAX), c,
                m as u128 + 1, -1i64 as u128, b as u8, keys, bigs[0], u8::try_from(c).is_err(),
                parsed == b, s, twice(c), c > 5, d < 0, (b as f64) > 1e38, 0xFFFF_FFFF_FFFF_FFFFu128
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "170141183460469231731687303715884105727 340282366920938463463374607431768211455 \
         113427455640312821154458202477256070485 -2475880078570760549798248448 \
         -170141183460469231731687303715884105728 None 10000000000000000000000000 \
         18446744073709551616 340282366920938463463374607431768211455 255 \
         {5: 2, 1267650600228229401496703205376: 1} Big { id: 1, delta: 2 } true true \
         1267650600228229401496703205381 2535301200456458802993406410752 true true true \
         18446744073709551615"
    );
    for (source, panic) in [
        (
            "pub fn run() -> i64 { let a = i128::MAX; let b: i128 = \"1\".parse().unwrap(); (a + b) as i64 } run()",
            "attempt to add with overflow",
        ),
        (
            "pub fn run() -> i64 { let a: u128 = 0; let b: u128 = \"1\".parse().unwrap(); (a - b) as i64 } run()",
            "attempt to subtract with overflow",
        ),
        (
            "pub fn run() -> i64 { let a = i128::MIN; (-a) as i64 } run()",
            "attempt to negate with overflow",
        ),
        (
            "pub fn run() -> i64 { let a: u128 = 1; let b: u32 = \"128\".parse().unwrap(); (a << b) as i64 } run()",
            "attempt to shift left with overflow",
        ),
    ] {
        let error = rejected(source);
        assert!(error.contains(panic), "{error}");
    }
    // A literal must fit its kind; there is no `From<u128>` for `i128`.
    rejected("pub fn run() -> i64 { let a: i64 = 18446744073709551616; a } run()");
    rejected("pub fn run() -> i64 { let a: u128 = 1; let b = i128::from(a); 0 } run()");
}

#[test]
fn language_references_in_locals_patterns_and_parameters() {
    // `ref`/`ref mut` bindings; `let r = &mut place;` used in straight-line
    // code; several `&mut` parameters on free functions, `&mut` parameters
    // on methods and associated functions, and `&mut T` closure
    // parameters, each changing the caller's place (copied in and back
    // out, also on `return` and `?`); `Vec::pop` and `append`.
    let value = run_string(
        r#"
        struct Counter { n: i64, log: Vec<i64> }
        impl Counter {
            fn drain_into(&mut self, out: &mut Vec<i64>) -> bool {
                if self.n == 0 { return false; }
                out.push(self.n);
                self.n -= 1;
                true
            }
            fn peek(&self, out: &mut i64) { *out = self.n; }
            fn reset(v: &mut i64) { *v = 0; }
        }
        fn swap2(a: &mut i64, b: &mut i64) { let t = *a; *a = *b; *b = t; }
        fn split(src: &mut Vec<i64>, evens: &mut Vec<i64>, odds: &mut Vec<i64>) -> usize {
            while let Some(v) = src.pop() {
                if v % 2 == 0 { evens.push(v); } else { odds.push(v); }
            }
            evens.len()
        }
        fn take(total: &mut i64, from: &mut Vec<i64>) -> Option<i64> {
            let x = from.pop()?;
            *total += x;
            Some(x)
        }
        fn apply(f: impl Fn(&mut i64), x: &mut i64) { f(x); f(x); }
        pub fn run() -> String {
            let mut v = vec![1];
            let r = &mut v;
            r.push(2);
            let first = &mut v[0];
            *first += 10;
            let mut k = 5;
            let m = &mut k;
            *m *= 3;
            let mut t = (1, String::from("a"));
            let (ref mut a, ref b) = t;
            *a += 1;
            let ref c = t.1;
            let ref mut d = t.0;
            *d *= 10;
            let o = Some(3);
            let shown = match o { Some(ref x) => *x, None => 0 };
            let (mut x, mut y) = (1, 2);
            swap2(&mut x, &mut y);
            let mut src = vec![1, 2, 3, 4, 5];
            let (mut evens, mut odds) = (Vec::new(), Vec::new());
            let count = split(&mut src, &mut evens, &mut odds);
            let mut counter = Counter { n: 3, log: Vec::new() };
            let mut out = Vec::new();
            while counter.drain_into(&mut out) {}
            let mut seen = 9;
            counter.peek(&mut seen);
            Counter::reset(&mut k);
            let mut total = 0;
            let mut from = vec![4, 5];
            take(&mut total, &mut from);
            take(&mut total, &mut from);
            let none = take(&mut total, &mut from);
            let mut add = |w: &mut Vec<i64>, x: i64| w.push(x);
            add(&mut counter.log, 7);
            add(&mut counter.log, 8);
            let mut n = 1;
            apply(|n: &mut i64| *n *= 2, &mut n);
            let mut moved = vec![9];
            out.append(&mut moved);
            let last = out.pop();
            format!(
                "{:?} {} {:?} {} {} {} {} {} | {} {:?} {:?} {:?} | {:?} {} {} {} | {} {:?} {:?} | {:?} {} {:?} {:?}",
                v, k, t, b, c, shown, x, y, count, src, evens, odds, out, counter.n, seen,
                k, total, from, none, counter.log, n, moved, last
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[11, 2] 0 (20, \"a\") a a 3 2 1 | 2 [] [4, 2] [5, 3, 1] | [3, 2, 1] 0 0 0 | 9 [] None \
         | [7, 8] 4 [] Some(9)"
    );
    // Rust's borrow rules where Rawr checks them.
    for source in [
        "fn f(a: &mut i64, b: &mut i64) { *a += *b; } pub fn run() -> i64 { let mut x = 1; f(&mut x, &mut x); x } run()",
        "pub fn run() -> i64 { let mut v = vec![1]; let r = &mut v; v.push(2); r.push(3); 0 } run()",
        "pub fn run() -> i64 { let v = vec![1]; let r = &mut v; r.push(3); 0 } run()",
        "fn f(a: &mut i64, b: &mut i64) {} pub fn run() -> i64 { let mut x = 1; let mut y = 2; f(&mut x, y); 0 } run()",
    ] {
        rejected(source);
    }
    // A moved borrow is still the place.
    let moved = run("pub fn run() -> i64 { let mut v = vec![1]; let r = &mut v; let s = r; s.push(3); v.len() as i64 } run()");
    assert_eq!(moved, 2);
    // `ref mut` in a `match` arm changes the matched place.
    let arm = run("pub fn run() -> i64 { let mut o = Some(1); match o { Some(ref mut x) => *x += 1, None => {} } o.unwrap() } run()");
    assert_eq!(arm, 2);
}

#[test]
fn language_mutable_sub_slices() {
    // `v[a..b]` of a local changed in place: sorted, reversed, swapped,
    // filled, copied into, walked with `&mut`, and passed as `&mut [T]`.
    let value = run_string(
        r#"
        fn double(values: &mut [i64]) { for v in values.iter_mut() { *v *= 2; } }
        fn bump(a: &mut [i64], b: &mut i64) { a[0] += *b; *b += 1; }
        pub fn run() -> String {
            let mut v = vec![5, 4, 3, 2, 1, 0];
            v[1..4].sort();
            let mut w = v.clone();
            w[..3].reverse();
            w[3..].swap(0, 2);
            let mut z = vec![0; 6];
            z[2..4].fill(7);
            z[4..].copy_from_slice(&v[..2]);
            for x in &mut z[..2] { *x += 1; }
            let mut y = vec![1, 2, 3, 4];
            double(&mut y[1..3]);
            let mut n = 10;
            bump(&mut y[2..], &mut n);
            y[..].iter_mut().for_each(|x| *x += 100);
            let mut t = vec![3, 1, 2];
            t[..].sort_by(|a, b| b.cmp(a));
            format!("{:?} {:?} {:?} {:?} {} {:?}", v, w, z, y, n, t)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[5, 2, 3, 4, 1, 0] [3, 2, 5, 0, 1, 4] [1, 1, 7, 7, 5, 2] [101, 104, 116, 104] 11 [3, 2, 1]"
    );
    for (source, panic) in [
        (
            "pub fn run() -> i64 { let mut v = vec![1, 2, 3]; v[1..].copy_from_slice(&[1]); 0 } run()",
            "source slice length (1) does not match destination slice length (2)",
        ),
        (
            "pub fn run() -> i64 { let mut v = vec![1, 2, 3]; for x in &mut v[1..5] { *x += 1; } 0 } run()",
            "range end index 5 out of range for slice of length 3",
        ),
        (
            "pub fn run() -> i64 { let mut v = vec![1, 2, 3]; v[2..1].sort(); 0 } run()",
            "slice index starts at 2 but ends at 1",
        ),
    ] {
        let error = rejected(source);
        assert!(error.contains(panic), "{error}");
    }
    rejected("pub fn run() -> i64 { let v = vec![2, 1]; v[..].sort(); 0 } run()");
}

#[test]
fn language_self_paths_and_unsigned_derives() {
    // `Self` names the impl's owner in bodies and patterns: `Self { x }`,
    // `Self(x)`, `Self::V { x }`, `Self::V(x)`; a derived `Ord` compares
    // `u64` fields as unsigned.
    let value = run_string(
        r#"
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
        enum E { V { x: u64 }, W(i64) }
        impl E {
            fn make(x: u64) -> Self { Self::V { x } }
            fn other(n: i64) -> Self { Self::W(n) }
            fn get(&self) -> u64 { match self { Self::V { x } => *x, Self::W(_) => 0 } }
        }
        #[derive(Debug)]
        struct S { x: i64 }
        impl S {
            fn make(x: i64) -> Self { Self { x } }
            fn x(&self) -> i64 { let Self { x } = self; *x }
        }
        #[derive(Debug)]
        struct T(i64);
        impl T { fn make(n: i64) -> Self { Self(n) } }
        pub fn run() -> String {
            let mut all = vec![E::make(u64::MAX), E::make(1), E::other(2)];
            all.sort();
            format!("{:?} {} {:?} {} {:?}", all, E::make(4).get(), S::make(3), S::make(5).x(), T::make(6))
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[V { x: 1 }, V { x: 18446744073709551615 }, W(2)] 4 S { x: 3 } 5 T(6)"
    );
}

#[test]
fn language_bool_then_some_and_then() {
    let value = run(r#"
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Message { Toggled(bool) }
        pub fn run(n: i64) -> i64 {
            let on = n > 2;
            let make = on.then_some(Message::Toggled);
            let a = match make { Some(f) => if f(true) == Message::Toggled(true) { 1 } else { 0 }, None => 0 };
            let b = (n > 9).then_some(5).unwrap_or(10);
            let c = on.then(|| n * 100).unwrap_or(0);
            let d = (!on).then(|| 1).is_none();
            a + b + c + if d { 1000 } else { 0 }
        }
        run(3)
    "#);
    assert_eq!(value, 1 + 10 + 300 + 1000);
    rejected("pub fn run() -> i64 { true.then_some(1, 2).unwrap() } run()");
}

#[test]
fn language_closures_capturing_self() {
    let value = run(r#"
        struct Counter { step: i64, base: i64 }
        impl Counter {
            fn scaled(&self, n: i64) -> i64 { n * self.step }
            fn total(&self) -> i64 {
                let add = |n: i64| self.base + self.scaled(n);
                let nested = |n: i64| { let inner = |m: i64| m + self.step; inner(n) * 10 };
                let moved = move |n: i64| n + self.base;
                let sum: i64 = (1..=3).map(|n| n * self.step).sum();
                add(2) * 1000 + nested(1) * 100 + moved(5) + sum
            }
            fn grow(&mut self) -> i64 {
                self.base += 1;
                let read = || self.base * 2;
                read()
            }
        }
        pub fn run() -> i64 {
            let mut c = Counter { step: 3, base: 4 };
            c.total() * 10 + c.grow()
        }
        run()
    "#);
    assert_eq!(value, ((4 + 6) * 1000 + 40 * 100 + 9 + 18) * 10 + 10);
    // A closure kept in a local changes `self` where it is, as rustc's
    // capture of `self.n` does (#189).
    let value = run(r#"
        struct Counter { n: i64 }
        impl Counter {
            fn bump(&mut self) { let mut add = || self.n += 1; add(); }
        }
        pub fn run() -> i64 { let mut c = Counter { n: 0 }; c.bump(); c.n }
        run()
    "#);
    assert_eq!(value, 1);
}

/// A struct of more than 16 fields whose later ones are of types a value
/// may take in several forms, as iced_widget's `ComboBox` and its 20.
#[test]
fn language_a_struct_of_many_fields_is_built() {
    let value = run(r#"
        struct Wide {
            f0: i64, f1: i64, f2: i64, f3: i64, f4: i64, f5: i64, f6: i64, f7: i64, f8: i64,
            f9: i64, f10: i64, f11: i64, f12: i64, f13: i64, f14: i64, f15: i64, f16: i64,
            name: String, items: Vec<i64>, last: Option<i64>,
        }
        pub fn run() -> i64 {
            let wide = Wide {
                f0: 1, f1: 1, f2: 1, f3: 1, f4: 1, f5: 1, f6: 1, f7: 1, f8: 1,
                f9: 1, f10: 1, f11: 1, f12: 1, f13: 1, f14: 1, f15: 1, f16: 1,
                name: "abc".to_string(), items: vec![10, 20], last: Some(100),
            };
            wide.f0 + wide.f16 + wide.name.len() as i64 + wide.items[1] + wide.last.unwrap_or(0)
        }
        run()
    "#);
    assert_eq!(value, 125);
}

#[test]
fn language_enum_default_variants() {
    let value = run(r#"
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub enum Language {
            Elm,
            #[default]
            Rust,
            Other(i64),
        }
        #[derive(Default)]
        struct State { language: Language, chosen: Option<Language> }
        fn pick<T: Default>() -> T { T::default() }
        pub fn run() -> i64 {
            let state = State::default();
            let a = if state.language == Language::Rust { 1 } else { 0 };
            let b = if Language::default() == Language::Rust { 10 } else { 0 };
            let c = if pick::<Language>() == Language::Rust { 100 } else { 0 };
            let d = if state.chosen.unwrap_or_default() == Language::Rust { 1000 } else { 0 };
            let e = if format!("{:?}", Language::default()) == "Rust" { 10000 } else { 0 };
            a + b + c + d + e
        }
        run()
    "#);
    assert_eq!(value, 11111);
    for source in [
        "#[derive(Default)] enum E { A, B } pub fn run() -> i64 { 0 } run()",
        "#[derive(Default)] enum E { #[default] A, #[default] B } pub fn run() -> i64 { 0 } run()",
        "#[derive(Default)] enum E { #[default] A(i64), B } pub fn run() -> i64 { 0 } run()",
    ] {
        rejected(source);
    }
}

#[test]
fn language_methods_as_values_and_reference_consts() {
    let value = run(r#"
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Language { Rust, Elm }
        impl Language {
            const ALL: &[Language] = &[Language::Elm, Language::Rust];
            fn weight(&self) -> i64 { match self { Language::Rust => 1, Language::Elm => 2 } }
            fn scaled(self, by: i64) -> i64 { self.weight() * by }
        }
        impl std::fmt::Display for Language {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", match self { Language::Rust => "Rust", Language::Elm => "Elm" })
            }
        }
        fn names(options: &[Language], label: fn(&Language) -> String) -> String {
            let mut out = String::new();
            for option in options { out.push_str(&label(option)); }
            out
        }
        pub fn run() -> i64 {
            let weights: i64 = Language::ALL.iter().map(Language::weight).sum();
            let scale = Language::scaled;
            let text = names(Language::ALL, Language::to_string);
            let a = if text == "ElmRust" { 1000 } else { 0 };
            a + weights * 10 + scale(Language::Elm, 3)
        }
        run()
    "#);
    assert_eq!(value, 1000 + 30 + 6);
}

#[test]
fn language_array_types_in_item_headers() {
    // `[T; N]` in consts, impl consts, fields, parameters and returns, as
    // iced's combo_box example writes `Language::ALL`.
    let value = run_string(
        r#"
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        enum Language { #[default] Danish, English, French }
        impl Language {
            const ALL: [Language; 3] = [Language::Danish, Language::English, Language::French];
        }
        const GRID: [[i64; 2]; 2] = [[1, 2], [3, 4]];
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        struct Pair { xs: [i64; 2] }
        fn swap(a: [i64; 2]) -> [i64; 2] { [a[1], a[0]] }
        fn count(languages: &[Language]) -> usize { languages.len() }
        pub fn run() -> String {
            let mut seen = Vec::new();
            for language in Language::ALL { seen.push(language); }
            let english = Language::ALL.iter().position(|l| *l == Language::English);
            let pair = Pair { xs: swap([1, 2]) };
            let total: i64 = GRID.iter().map(|row| row.iter().sum::<i64>()).sum();
            format!(
                "{} {:?} {:?} {} {} {} {:?} {:?} {} {}",
                Language::ALL.len(), Language::ALL.to_vec(), english, count(&Language::ALL),
                count(&Language::ALL[1..]), seen.len(), pair, Pair::default(), total, GRID[1][0]
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "3 [Danish, English, French] Some(1) 3 2 3 Pair { xs: [2, 1] } Pair { xs: [0, 0] } 10 3"
    );
    // A length that differs is rustc's E0308, in a const, a field and a call.
    for source in [
        "const ALL: [i64; 3] = [1, 2]; pub fn run() -> i64 { ALL[0] } run()",
        "struct S { xs: [i64; 2] } pub fn run() -> i64 { let s = S { xs: [1, 2, 3] }; s.xs[0] } run()",
        "fn f(a: [i64; 2]) -> i64 { a[0] } pub fn run() -> i64 { f([1]) } run()",
    ] {
        let error = rejected(source);
        assert!(error.contains("expected an array with a size of"), "{error}");
    }
    let parsed = rejected("const ALL: [i64; n] = [1]; pub fn run() -> i64 { 0 } run()");
    assert!(parsed.contains("array length `n`"), "{parsed}");
}

#[test]
fn language_slice_and_rest_patterns() {
    let value = run_string(
        r#"
        #[derive(Debug)]
        enum Cmd { Quit, Say(String) }
        fn parse(words: &[&str]) -> Option<Cmd> {
            match words {
                ["quit"] => Some(Cmd::Quit),
                ["say", rest @ ..] if !rest.is_empty() => Some(Cmd::Say(rest.join(" "))),
                _ => None,
            }
        }
        fn sum(v: &[i64]) -> i64 { match v { [] => 0, [x, rest @ ..] => x + sum(rest) } }
        fn ends(v: &[i64]) -> i64 { match v { [] | [_] => 0, [a, .., b] => a * b } }
        fn bits(v: [bool; 2]) -> i64 { match v { [true, ..] => 1, [false, true] => 2, [.., false] => 3 } }
        fn tens(n: i64) -> i64 { match Some(n) { Some(k @ 10..=19) => k.clone(), _ => 0 } }
        struct W(i64, i64, i64);
        enum E { V(i64, String, i64) }
        pub fn run() -> String {
            let v = vec![1, 2, 3, 4];
            let [a, mid @ .., d] = [5, 6, 7, 8];
            let ws: Vec<&str> = "say hi there".split_whitespace().collect();
            let (first, .., last) = (1, 2, 3, 4);
            let W(x, ..) = W(5, 6, 7);
            let k = match E::V(8, String::from("s"), 9) { E::V(n, ..) => n };
            let m = match (1, 2, 3) { (1, ..) => 100, (.., 3) => 200, _ => 0 };
            let r = if let [p, q, ..] = v.as_slice() { p + q } else { 0 };
            format!(
                "{:?} {:?} {} {} {} {:?} {} {} {} {} {} {} {} {} {}",
                parse(&ws), parse(&["x"]), sum(&v), ends(&v), a + d, mid, sum(&mid),
                bits([false, false]), first + last, x, k, m, r, tens(12),
                ["a", "b"].concat()
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        r#"Some(Say("hi there")) None 10 4 13 [6, 7] 13 3 5 5 8 100 3 12 ab"#
    );
    // Rust's errors: coverage by length, E0527/E0528, refutable `let`.
    for (source, expected) in [
        (
            "fn f(v: &[i64]) -> i64 { match v { [] => 0, [x] => *x } }",
            "`&[_, _, ..]` not covered",
        ),
        (
            "fn f(v: [bool; 2]) -> i64 { match v { [true, _] => 1, [_, true] => 2 } }",
            "`[false, false]` not covered",
        ),
        (
            "fn f(v: [i64; 3]) -> i64 { match v { [a, b] => a } }",
            "pattern requires 2 elements but array has 3",
        ),
        (
            "fn f(v: [i64; 1]) -> i64 { match v { [a, b, ..] => a } }",
            "pattern requires at least 2 elements but array has 1",
        ),
        (
            "fn f(v: &[i64]) -> i64 { let [a, b] = v; *a }",
            "refutable pattern",
        ),
        (
            "fn f(v: &[i64]) -> i64 { match v { [a, .., b, ..] => 0, _ => 1 } }",
            "only be used once per slice",
        ),
        (
            "fn f() -> i64 { let (a, rest @ ..) = (1, 2, 3); a }",
            "not allowed in a tuple",
        ),
    ] {
        let error = rejected(&format!("{source} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(error.contains(expected), "{source}: {error}");
    }
    // An arm the arms before it cover is checked, never runs and is no
    // error, as rustc only warns of it.
    let unreachable = run(
        "fn f(v: &[i64]) -> i64 { match v { [] | [_, ..] => 0, [..] => 1 } } \
         pub fn run() -> i64 { f(&[]) + f(&[1, 2]) } run()",
    );
    assert_eq!(unreachable, 0);
}

#[test]
fn language_generic_from_impls_and_type_path_turbofish() {
    let value = run_string(
        r#"
        #[derive(Debug, Clone, PartialEq)]
        struct Wrapper<T> { v: T }
        impl<T> From<T> for Wrapper<T> { fn from(v: T) -> Self { Wrapper { v } } }
        #[derive(Debug)]
        enum Error<E> { Inner(E), Other }
        impl<E> From<E> for Error<E> { fn from(e: E) -> Self { Error::Inner(e) } }
        struct Stack<T> { items: Vec<T> }
        impl<T> Stack<T> { fn new() -> Self { Stack { items: Vec::new() } } }
        fn step(n: i64) -> Result<i64, String> { if n < 0 { Err(String::from("neg")) } else { Ok(n) } }
        fn twice(n: i64) -> Result<i64, Error<String>> { let a = step(n)?; Ok(a * 2) }
        fn wrap_into<T>(x: T) -> Wrapper<T> { x.into() }
        pub fn run() -> String {
            let w: Wrapper<i64> = Wrapper::from(5);
            let x: Wrapper<i64> = 6.into();
            let s: Wrapper<String> = String::from("s").into();
            let y = Wrapper::from(true);
            let mut v = Vec::<u8>::new();
            v.push(7);
            let mut stack = Stack::<String>::new();
            stack.items.push(String::from("t"));
            let m = std::collections::BTreeMap::<String, Vec<i64>>::new();
            format!(
                "{} {} {} {:?} {:?} {:?} {:?} {:?} {} {}",
                w.v + x.v, s.v, y.v, twice(2), twice(-1), wrap_into(1.5),
                Wrapper::<i64>::from(3), v, stack.items[0], m.len()
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        r#"11 s true Ok(4) Err(Inner("neg")) Wrapper { v: 1.5 } Wrapper { v: 3 } [7] t 0"#
    );
    // The written arguments bind, as Rust's turbofish does.
    for source in [
        "struct W<T> { v: T } impl<T> From<T> for W<T> { fn from(v: T) -> Self { W { v } } } \
         fn f() -> i64 { let w = W::<i64>::from(true); 0 }",
        "fn f() -> i64 { let mut v = Vec::<i64>::new(); v.push(String::new()); 0 }",
        "struct W<T> { v: T } impl<T> From<T> for W<T> { fn from(v: T) -> Self { W { v } } } \
         fn f() -> i64 { let w: W<String> = 1.into(); 0 }",
    ] {
        let error = rejected(&format!("{source} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(
            error.contains("mismatch") || error.contains("is not satisfied"),
            "{source}: {error}"
        );
    }
}

#[test]
fn language_impl_trait_parameters() {
    let value = run_string(
        r#"
        use std::fmt::Display;
        trait Animal { fn name(&self) -> String; }
        struct Dog;
        struct Cat;
        impl Animal for Dog { fn name(&self) -> String { String::from("dog") } }
        impl Animal for Cat { fn name(&self) -> String { String::from("cat") } }
        fn show(a: &impl Animal) -> String { a.name() }
        fn both(a: impl Animal, b: impl Animal) -> String { format!("{}+{}", a.name(), b.name()) }
        fn label(s: impl Into<String>) -> String { let s: String = s.into(); s }
        fn shout(x: impl Display + Clone) -> String { format!("{}!", x) }
        fn total(v: &[impl Animal]) -> usize { v.len() }
        pub fn run() -> String {
            format!("{} {} {} {} {}", show(&Cat), both(Dog, Cat), label("x"), shout(3), total(&[Dog, Dog]))
        }
        run()
    "#,
    );
    assert_eq!(value, "cat dog+cat x 3! 2");
    let unbounded = rejected(
        "trait Animal { fn name(&self) -> String; } struct Rock; \
         fn show(a: &impl Animal) -> String { a.name() } pub fn run() -> i64 { show(&Rock); 0 } run()",
    );
    assert!(unbounded.contains("Animal"), "{unbounded}");
    // rustc runs a return type's `impl Display` (#2462).
    let returned = run_string(
        "fn f() -> impl std::fmt::Display { 3 } pub fn run() -> String { format!(\"{}\", f()) } run()",
    );
    assert_eq!(returned, "3");
}

#[test]
fn language_const_array_lengths() {
    let value = run_string(
        r#"
        const N: usize = 3;
        const ROWS: usize = 2;
        #[derive(Debug, Clone, Default)]
        struct Grid { cells: [[i64; N]; ROWS] }
        fn sum(a: [i64; N]) -> i64 { let mut s = 0; for x in a { s += x; } s }
        fn fresh() -> [i64; N] { [7; N] }
        pub fn run() -> String {
            let g = Grid { cells: [[1, 2, 3], [4, 5, 6]] };
            let z = [0i64; N];
            let local: [bool; ROWS] = [true; ROWS];
            format!(
                "{} {} {} {} {:?} {:?}",
                g.cells.len(), sum(g.cells[1]), z.len(), local.len(), fresh(), Grid::default()
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "2 15 3 2 [7, 7, 7] Grid { cells: [[0, 0, 0], [0, 0, 0]] }"
    );
    let mismatch = rejected(
        "const N: usize = 3; fn f() -> [i64; N] { [1, 2] } pub fn run() -> i64 { 0 } run()",
    );
    assert!(
        mismatch.contains("expected an array with a size of 3"),
        "{mismatch}"
    );
    let unknown = rejected("struct G { c: [i64; M] } pub fn run() -> i64 { 0 } run()");
    assert!(unknown.contains("array length `M`"), "{unknown}");
}

#[test]
fn language_operator_traits() {
    let value = run_string(
        r#"
        use std::ops::{Add, AddAssign, Mul, Neg, Not, Sub};
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        struct V2 { x: f32, y: f32 }
        impl Add for V2 { type Output = V2; fn add(self, o: V2) -> V2 { V2 { x: self.x + o.x, y: self.y + o.y } } }
        impl Sub for V2 { type Output = Self; fn sub(self, o: Self) -> Self { V2 { x: self.x - o.x, y: self.y - o.y } } }
        impl Mul<f32> for V2 { type Output = V2; fn mul(self, k: f32) -> V2 { V2 { x: self.x * k, y: self.y * k } } }
        impl Mul for V2 { type Output = f32; fn mul(self, o: V2) -> f32 { self.x * o.x + self.y * o.y } }
        impl Neg for V2 { type Output = V2; fn neg(self) -> V2 { V2 { x: -self.x, y: -self.y } } }
        impl AddAssign for V2 { fn add_assign(&mut self, o: V2) { self.x += o.x; self.y += o.y; } }
        #[derive(Debug, Clone, Copy, PartialEq)]
        struct Flag(bool);
        impl Not for Flag { type Output = Flag; fn not(self) -> Flag { Flag(!self.0) } }
        struct Body { pos: V2 }
        fn sum<T: Add<Output = T> + Copy>(a: T, b: T) -> T { a + b }
        fn double<T: std::ops::Mul<Output = T> + Copy>(a: T, k: T) -> T { a * k }
        pub fn run() -> String {
            let a = V2 { x: 1.0, y: 2.0 };
            let b = a + a * 2.0 - V2 { x: 1.0, y: 1.0 };
            let mut c = -b;
            c += a;
            let mut body = Body { pos: a };
            body.pos += V2 { x: 10.0, y: 0.0 };
            let mut list = vec![a, a];
            list[0] += a;
            format!(
                "{:?} {:?} {} {:?} {:?} {:?} {:?} {:?} {} {} {}",
                b, c, a * a, !Flag(true), body.pos, list[0], a, sum(a, a), sum(3, 4),
                sum(1.5, 2.0), double(3u8, 2)
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "V2 { x: 2.0, y: 5.0 } V2 { x: -1.0, y: -3.0 } 5 Flag(false) V2 { x: 11.0, y: 2.0 } \
         V2 { x: 2.0, y: 4.0 } V2 { x: 1.0, y: 2.0 } V2 { x: 2.0, y: 4.0 } 7 3.5 6"
    );
    // Rust's E0369, E0600 and E0368 without the impl, in rustc's words, and
    // E0308 for a right operand the one impl doesn't take; an unmet bound.
    for (source, expected) in [
        (
            "#[derive(Clone, Copy)] struct V(i64); fn f() -> i64 { let v = V(1) + V(2); 0 }",
            "cannot add `V` to `V`",
        ),
        (
            "#[derive(Clone, Copy)] struct V(i64); fn f() -> i64 { let v = -V(1); 0 }",
            "cannot apply unary operator `-` to type `V`",
        ),
        (
            "use std::ops::Add; #[derive(Clone, Copy)] struct V(i64); \
             impl Add for V { type Output = V; fn add(self, o: V) -> V { V(self.0 + o.0) } } \
             fn f() -> i64 { let mut v = V(1); v += V(2); 0 }",
            "binary assignment operation `+=` cannot be applied to type `V`",
        ),
        (
            "use std::ops::Add; #[derive(Clone, Copy)] struct V(i64); \
             impl Add for V { type Output = V; fn add(self, o: V) -> V { V(self.0 + o.0) } } \
             fn f() -> i64 { let v = V(1) + 2; 0 }",
            "mismatched types",
        ),
        (
            "use std::ops::Add; fn sum<T: Add<Output = T>>(a: T, b: T) -> T { a + b } \
             fn f() -> bool { sum(true, false) }",
            "Add",
        ),
    ] {
        let error = rejected(&format!("{source} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(error.contains(expected), "{source}: {error}");
    }
}

#[test]
fn language_field_element_assignment() {
    let value = run_string(
        r#"
        #[derive(Debug, Clone)]
        struct G { cells: Vec<i64>, grid: Vec<Vec<i64>>, fixed: [bool; 3] }
        impl G {
            fn set(&mut self, r: usize, c: usize, v: i64) { self.grid[r][c] = v; self.grid[r][c] += 1; }
        }
        pub fn run() -> String {
            let mut g = G { cells: vec![0, 0], grid: vec![vec![0, 0], vec![0, 0]], fixed: [false; 3] };
            g.cells[0] = 3;
            g.cells[1] += 4;
            g.grid[0][1] = 2;
            g.grid[1][0] -= 5;
            g.fixed[2] = true;
            let i = 1;
            g.cells[i] *= 10;
            g.set(1, 1, 6);
            format!("{:?}", g)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "G { cells: [3, 40], grid: [[0, 2], [-5, 7]], fixed: [false, false, true] }"
    );
    let immutable = rejected(
        "struct G { c: Vec<i64> } pub fn run() -> i64 { let g = G { c: vec![1] }; g.c[0] = 2; 0 } run()",
    );
    assert!(
        immutable.contains("cannot borrow `g.c` as mutable, as `g` is not declared as mutable"),
        "{immutable}"
    );
}

#[test]
fn language_str_parse_and_methods() {
    let value = run_string(
        r#"
        use std::num::ParseIntError;
        fn read(s: &str) -> Result<i64, ParseIntError> { let n: i64 = s.trim().parse()?; Ok(n * 2) }
        fn sum(a: &str, b: &str) -> Result<u8, std::num::ParseIntError> { Ok(a.parse::<u8>()? + b.parse::<u8>()?) }
        pub fn run() -> String {
            let a = "42".parse::<i32>();
            let b: Result<f32, _> = "2.5".parse();
            let c = "abc".parse::<i64>();
            let d: u32 = "7".parse().unwrap_or(0);
            let e = "300".parse::<u8>();
            let f = "true".parse::<bool>().unwrap();
            let g = "xy".parse::<char>();
            let h = match "x1".parse::<i64>() { Ok(n) => n.to_string(), Err(e) => e.to_string() };
            let i = "-5".parse::<usize>().is_err();
            let j = "".parse::<f64>().map_err(|e| format!("{e}"));
            let s = "  a=b=c  ".trim();
            format!(
                "{:?} {:?} {:?} {} {:?} {} {:?} {} {} {:?} {:?} {:?} {:?} | {} {:?} {:?} {:?} {:?} {} {} {}",
                a, b, c, d, e, f, g, h, i, j, read(" 21 "), read("q"), sum("100", "20"),
                s.replace("=", "+"), s.find('='), s.split_once('='), s.strip_prefix("a"),
                s.rsplit_once("="), "ab".repeat(2), " x ".trim_start().len(),
                "Hi".eq_ignore_ascii_case("hI")
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Ok(42) Ok(2.5) Err(ParseIntError { kind: InvalidDigit }) 7 \
         Err(ParseIntError { kind: PosOverflow }) true Err(ParseCharError { kind: TooManyChars }) \
         invalid digit found in string true Err(\"cannot parse float from empty string\") Ok(42) \
         Err(ParseIntError { kind: InvalidDigit }) Ok(120) | a+b+c Some(1) Some((\"a\", \"b=c\")) \
         Some(\"=b=c\") Some((\"a=b\", \"c\")) abab 2 true"
    );
    for (source, expected) in [
        ("fn f() -> i64 { let x = \"1\".parse().unwrap(); 0 }", "type annotations needed"),
        ("struct S; fn f() -> i64 { let x = \"1\".parse::<S>(); 0 }", "FromStr"),
        ("fn f() -> Result<i64, std::num::ParseFloatError> { let x: i64 = \"1\".parse()?; Ok(x) }", "mismatch"),
    ] {
        let error = rejected(&format!("{source} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(error.contains(expected), "{source}: {error}");
    }
}

/// A `parse` whose target a later call in its chain gives (`.map(C::P)`),
/// followed by a closure whose body is a statement (`format!`), settles
/// while the chain is still being read: its call is written once the
/// chain is (the playground's enums example, a match arm continued on
/// the next lines).
#[test]
fn language_str_parse_settled_inside_its_own_chain() {
    let value = run_string(
        r#"
        #[derive(Debug)]
        enum Command { Push(i64), Add }
        fn parse(word: &str) -> Result<Command, String> {
            match word {
                "+" => Ok(Command::Add),
                _ => word
                    .parse()
                    .map(Command::Push)
                    .map_err(|e| format!("not a command: {word:?} ({e})")),
            }
        }
        pub fn run() -> String {
            format!("{:?} {:?} {:?}", parse("+"), parse("7"), parse("x"))
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Ok(Add) Ok(Push(7)) Err(\"not a command: \\\"x\\\" (invalid digit found in string)\")"
    );
}

#[test]
fn language_rust_names_the_legacy_lexer_reserves() {
    let value = run_string(
        r#"
        #[derive(Debug, Clone, PartialEq)]
        struct Config { debug: bool, call: i64, go: i64, this: String }
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Mode { print, eval, Goto }
        #[derive(Debug)]
        struct curry { import: i64 }
        impl Config {
            fn debug(&self) -> bool { self.debug }
            fn call(&self, eval: i64) -> i64 { self.call + eval }
        }
        fn print(x: i64) -> i64 { x * 2 }
        fn type_of(x: i64) -> i64 { x }
        pub fn run() -> String {
            let this = 4; let goto = 5; let until = 1; let catch = 2; let switch = 3;
            let c = Config { debug: true, call: 2, go: 3, this: String::from("t") };
            let Config { go, .. } = c.clone();
            let m = Mode::print;
            let k = curry { import: 9 };
            let s = match m { Mode::print => 1, Mode::eval => 2, Mode::Goto => 3 };
            format!(
                "{} {} {} {} {:?} {:?} {:?} {} {}",
                print(this) + goto + until - catch + switch, c.call(go), c.debug(), type_of(s), c,
                m, k, k.import, this - 1
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "15 5 true 1 Config { debug: true, call: 2, go: 3, this: \"t\" } print curry { import: 9 } 9 3"
    );
    let error = rejected("struct S { debug: bool } pub fn run() -> i64 { let s = S { debug: 1 }; let x = s.debug + 1; 0 } run()");
    assert!(!error.contains("__rawr_"), "{error}");
}

#[test]
fn language_methods_on_element_and_nested_places() {
    let value = run_string(
        r#"
        #[derive(Debug, Clone, Default)]
        struct Cell { v: i64 }
        impl Cell { fn set(&mut self, v: i64) { self.v = v; } }
        #[derive(Debug, Clone, Default)]
        struct Row { cells: Vec<Cell> }
        #[derive(Debug, Clone, Default)]
        struct Pos { x: i64 }
        #[derive(Debug, Clone, Default)]
        struct G { items: Vec<Vec<i64>>, rows: Vec<Row>, pos: Pos }
        impl G {
            fn poke(&mut self, i: usize, j: usize) {
                self.rows[i].cells[j].set(7);
                self.items[0].push(9);
                self.pos.x += 1;
            }
        }
        pub fn run() -> String {
            let mut g = G { items: vec![vec![1]], rows: vec![Row { cells: vec![Cell::default(); 2] }], pos: Pos::default() };
            g.items[0].push(2);
            g.rows[0].cells[1].set(5);
            g.poke(0, 0);
            g.pos.x = 10;
            let mut v = vec![Row::default()];
            v[0].cells.push(Cell { v: 3 });
            v[0].cells[0].set(4);
            v[0].cells[0].v += 1;
            let mut cells = vec![Cell::default()];
            cells[0].set(8);
            format!("{:?} {:?} {:?}", g, v, cells)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "G { items: [[1, 2, 9]], rows: [Row { cells: [Cell { v: 7 }, Cell { v: 5 }] }], pos: Pos { x: 10 } } \
         [Row { cells: [Cell { v: 5 }] }] [Cell { v: 8 }]"
    );
    let immutable = rejected(
        "struct C { v: i64 } impl C { fn set(&mut self) { self.v = 1; } } \
         pub fn run() -> i64 { let v = vec![C { v: 0 }]; v[0].set(); 0 } run()",
    );
    assert!(
        immutable.contains("immutable") || immutable.contains("mutable"),
        "{immutable}"
    );
}

#[test]
fn language_bit_reference_and_index_operator_traits() {
    let value = run_string(
        r#"
        use std::ops::{Add, BitAnd, BitOr, BitOrAssign, Index, Mul, Not, Shl};
        #[derive(Debug, Clone, Copy, PartialEq)]
        struct Flags(u8);
        impl BitOr for Flags { type Output = Flags; fn bitor(self, o: Flags) -> Flags { Flags(self.0 | o.0) } }
        impl BitAnd for Flags { type Output = Flags; fn bitand(self, o: Flags) -> Flags { Flags(self.0 & o.0) } }
        impl BitOrAssign for Flags { fn bitor_assign(&mut self, o: Flags) { self.0 |= o.0; } }
        impl Shl<u8> for Flags { type Output = Flags; fn shl(self, n: u8) -> Flags { Flags(self.0 << n) } }
        #[derive(Debug, Clone, Copy, PartialEq)]
        struct V(f64);
        impl Add for V { type Output = V; fn add(self, o: V) -> V { V(self.0 + o.0) } }
        impl<'a> Add<&'a V> for &'a V { type Output = V; fn add(self, o: &V) -> V { V(self.0 + o.0 + 100.0) } }
        impl Mul<V> for f64 { type Output = V; fn mul(self, v: V) -> V { V(self * v.0) } }
        struct Grid { cells: Vec<i64>, width: usize }
        impl Index<(usize, usize)> for Grid {
            type Output = i64;
            fn index(&self, (x, y): (usize, usize)) -> &i64 { &self.cells[y * self.width + x] }
        }
        impl Index<usize> for Grid { type Output = i64; fn index(&self, i: usize) -> &i64 { &self.cells[i] } }
        fn mask<T: BitAnd<Output = T>>(a: T, b: T) -> T { a & b }
        pub fn run() -> String {
            let mut f = Flags(1) | Flags(4);
            f |= Flags(8);
            let a = V(1.0);
            let b = V(2.0);
            let g = Grid { cells: vec![1, 2, 3, 4], width: 2 };
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {} {} {} {}",
                f, f & Flags(5), Flags(1) << 3, a + b, &a + &b, 2.0 * b, g[(1, 1)], g[2], mask(6, 3), mask(true, false)
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Flags(13) Flags(5) Flags(8) V(3.0) V(103.0) V(4.0) 4 3 2 false"
    );
    for (source, expected) in [
        ("#[derive(Clone, Copy)] struct F(u8); fn f() -> i64 { let x = F(1) | F(2); 0 }", "no implementation for `F | F`"),
        (
            "use std::ops::Index; struct G { c: Vec<i64> } \
             impl Index<usize> for G { type Output = i64; fn index(&self, i: usize) -> &i64 { &self.c[i] } } \
             fn f() -> i64 { let g = G { c: vec![1] }; g[true] }",
            "Index<bool>",
        ),
    ] {
        let error = rejected(&format!("{source} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(error.contains(expected), "{source}: {error}");
    }
}

/// A number on an operator's left selects the impl of the operator's trait
/// for that number, as rustc does: `impl Mul<Angle> for f32` beside the
/// type's own `Mul<f32>` and `Mul`, a literal taking the kind the one impl
/// for it is for, and the impl's own `Output`. A number of a kind no impl
/// is for, or with no impl at all, is rustc's E0277 and its message.
#[test]
fn language_a_number_on_the_left_selects_its_impl_of_the_operator() {
    let value = run_string(
        r#"
        use std::ops::{Div, Mul, Rem, Sub};
        #[derive(Debug, Clone, Copy)]
        struct Angle(f32);
        impl Mul<Angle> for f32 { type Output = Angle; fn mul(self, a: Angle) -> Angle { Angle(self * a.0) } }
        impl Mul<f32> for Angle { type Output = Angle; fn mul(self, k: f32) -> Angle { Angle(self.0 * k * 10.0) } }
        impl Mul for Angle { type Output = Angle; fn mul(self, a: Angle) -> Angle { Angle(self.0 * a.0 * 100.0) } }
        impl Rem for Angle { type Output = Angle; fn rem(self, a: Angle) -> Angle { Angle(self.0 % a.0) } }
        impl Sub<Angle> for f64 { type Output = f64; fn sub(self, a: Angle) -> f64 { self - a.0 as f64 } }
        impl Div<Angle> for i32 { type Output = Angle; fn div(self, a: Angle) -> Angle { Angle(self as f32 / a.0) } }
        const HALF: Angle = Angle(3.0);
        pub fn run() -> String {
            let a = Angle(7.0);
            let x: f32 = 1.5;
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                2.0 * a, a * 2.0, a * a, (a * 2.0) % (2.0 * HALF), 10.0 - a, 3 / Angle(2.0), x * a
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Angle(14.0) Angle(140.0) Angle(4900.0) Angle(2.0) 3.0 Angle(1.5) Angle(10.5)"
    );
    let angle = "use std::ops::Mul; #[derive(Clone, Copy)] struct Angle(f32);";
    for (source, expected) in [
        (
            "impl Mul<Angle> for f32 { type Output = Angle; fn mul(self, a: Angle) -> Angle { a } } \
             fn f() -> i64 { let x: f64 = 2.0; let _ = x * Angle(1.0); 0 }",
            "cannot multiply `f64` by `Angle`",
        ),
        (
            "fn f() -> i64 { let _ = 2.0 * Angle(1.0); 0 }",
            "cannot multiply `{float}` by `Angle`",
        ),
        (
            "fn f() -> i64 { let _ = 2 + Angle(1.0); 0 }",
            "cannot add `Angle` to `{integer}`",
        ),
    ] {
        let error = rejected(&format!("{angle} {source} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(error.contains(expected), "{source}: {error}");
    }
}

#[test]
fn language_ref_bindings_in_slice_patterns() {
    let value = run_string(
        r#"
        fn first(v: &[String]) -> usize { match v { [ref a, ..] => a.len(), [] => 0 } }
        pub fn run() -> String {
            let mut arr = [1, 2, 3];
            let [ref mut head, .., ref tail] = arr;
            *head = 9;
            let t = *tail;
            format!("{:?} {} {}", arr, t, first(&[String::from("abc")]))
        }
        run()
    "#,
    );
    assert_eq!(value, "[9, 2, 3] 3 3");
}

#[test]
fn language_slice_patterns_on_a_vec_value_are_e0529() {
    let error = rejected(
        "fn f(v: Vec<i64>) -> i64 { match v { [a, ..] => a, _ => 0 } } pub fn run() -> i64 { f(vec![1]) } run()",
    );
    assert!(
        error.contains("expected an array or slice, found `Vec<i64>`"),
        "{error}"
    );
    assert_eq!(
        run("fn f(v: Vec<i64>) -> i64 { match v.as_slice() { [a, ..] => *a, _ => 0 } } pub fn run() -> i64 { f(vec![4]) } run()"),
        4
    );
}

#[test]
fn language_associated_const_array_lengths() {
    let value = run_string(
        r#"
        #[derive(Debug, Clone)]
        struct Board { cells: [u8; Board::SIZE] }
        impl Board {
            const SIZE: usize = 3;
            fn new() -> Self { Board { cells: [0; Self::SIZE] } }
            fn row(&self) -> [u8; Self::SIZE] { self.cells }
            fn blank() -> [bool; Board::SIZE] { [false; Board::SIZE] }
        }
        pub fn run() -> String {
            let mut b = Board::new();
            b.cells[1] = 7;
            let local: [u8; Board::SIZE] = b.row();
            format!("{:?} {:?} {:?}", b, local, Board::blank())
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Board { cells: [0, 7, 0] } [0, 7, 0] [false, false, false]"
    );
}

#[test]
fn language_parse_into_string_is_infallible() {
    let value = run_string(
        r#"
        use std::convert::Infallible;
        fn copy(s: &str) -> Result<String, Infallible> { s.parse() }
        pub fn run() -> String {
            let a = "abc".parse::<String>();
            let b: String = "x y".parse().unwrap();
            format!("{:?} {} {:?}", a, b, copy("z"))
        }
        run()
    "#,
    );
    assert_eq!(value, r#"Ok("abc") x y Ok("z")"#);
}

#[test]
fn language_mutation_through_traits() {
    let value = run_string(
        r#"
        trait Add { fn add_to(&self, total: &mut i64); fn twice(&self, total: &mut i64) { self.add_to(total); self.add_to(total); } }
        struct One;
        struct Two;
        impl Add for One { fn add_to(&self, total: &mut i64) { *total += 1; } }
        impl Add for Two { fn add_to(&self, total: &mut i64) { *total += 2; } }
        fn via<T: Add>(b: &T, t: &mut i64) { b.add_to(t); }
        fn dynamic(b: &dyn Add, t: &mut i64) { b.add_to(t); }

        trait Bump { fn bump(&mut self); fn get(&self) -> i64; }
        struct C { n: i64 }
        impl Bump for C { fn bump(&mut self) { self.n += 1; } fn get(&self) -> i64 { self.n } }
        fn go(b: &mut dyn Bump) { b.bump(); }
        fn twice<T: Bump>(b: &mut T) { b.bump(); b.bump(); }
        fn imp(b: &mut impl Bump) { b.bump(); }
        struct Holder { items: Vec<Box<dyn Bump>>, one: Box<dyn Bump>, c: C }
        impl Holder {
            fn update(&mut self, i: usize) {
                self.items[i].bump();
                self.one.bump();
                self.c.bump();
                for b in self.items.iter_mut() { b.bump(); }
            }
        }
        pub fn run() -> String {
            let mut t = 0;
            One.add_to(&mut t);
            Two.twice(&mut t);
            via(&Two, &mut t);
            dynamic(&One, &mut t);
            let adders: Vec<Box<dyn Add>> = vec![Box::new(One), Box::new(Two)];
            for b in &adders { b.add_to(&mut t); }

            let mut c = C { n: 0 };
            go(&mut c);
            twice(&mut c);
            imp(&mut c);
            let mut v: Vec<Box<dyn Bump>> = vec![Box::new(C { n: 10 }), Box::new(C { n: 20 })];
            for b in v.iter_mut() { b.bump(); }
            for b in &mut v { b.bump(); }
            v[0].bump();
            let mut h = Holder { items: vec![Box::new(C { n: 0 }), Box::new(C { n: 5 })], one: Box::new(C { n: 7 }), c: C { n: 1 } };
            h.update(1);
            h.update(0);
            format!(
                "{} {} {} {} {} {} {} {}",
                t, c.get(), v[0].get(), v[1].get(), h.items[0].get(), h.items[1].get(), h.one.get(), h.c.n
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "11 4 13 22 3 8 9 3");
}

#[test]
fn language_index_mut_and_mutable_trait_object_borrows() {
    let value = run_string(
        r#"
        use std::ops::{Index, IndexMut};
        #[derive(Debug, Clone)]
        struct Grid { cells: Vec<Vec<i64>>, width: usize }
        impl Index<usize> for Grid { type Output = Vec<i64>; fn index(&self, i: usize) -> &Vec<i64> { &self.cells[i] } }
        impl IndexMut<usize> for Grid { fn index_mut(&mut self, i: usize) -> &mut Vec<i64> { &mut self.cells[i] } }
        struct Board { grid: Grid }
        impl Board {
            fn mark(&mut self) { self.grid.cells[0][0] = 5; }
        }
        impl Grid {
            fn reset(&mut self) { self[1] = vec![0, 0]; self[0][1] += 10; }
        }
        trait Bump { fn bump(&mut self); }
        struct C { n: i64 }
        impl Bump for C { fn bump(&mut self) { self.n += 1; } }
        pub fn run() -> String {
            let mut g = Grid { cells: vec![vec![1, 2], vec![3, 4]], width: 2 };
            g[0] = vec![7, 8];
            g[1].push(9);
            g[1][0] += 100;
            let read = g[1][2];
            g.reset();
            let mut b = Board { grid: g.clone() };
            b.mark();
            let mut c = C { n: 0 };
            let r: &mut dyn Bump = &mut c;
            r.bump();
            r.bump();
            let mut d = C { n: 5 };
            let e = &mut d as &mut dyn Bump;
            e.bump();
            format!("{:?} {} {:?} {} {}", g, read, b.grid.cells, c.n, d.n)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Grid { cells: [[7, 18], [0, 0]], width: 2 } 9 [[5, 18], [0, 0]] 2 6"
    );
    let immutable = rejected(
        "use std::ops::{Index, IndexMut}; struct G { c: Vec<i64> } \
         impl Index<usize> for G { type Output = i64; fn index(&self, i: usize) -> &i64 { &self.c[i] } } \
         impl IndexMut<usize> for G { fn index_mut(&mut self, i: usize) -> &mut i64 { &mut self.c[i] } } \
         pub fn run() -> i64 { let g = G { c: vec![1] }; g[0] = 2; 0 } run()",
    );
    assert!(
        immutable.contains("cannot borrow `g` as mutable, as it is not declared as mutable"),
        "{immutable}"
    );
}

#[test]
fn language_block_expressions() {
    let value = run_string(
        r#"
        fn tail(x: i64) -> i64 {
            {
                let y = x * 2;
                { y + 1 }
            }
        }
        fn early(x: i64) -> i64 {
            let v = {
                if x > 5 {
                    return 0;
                }
                x + 10
            };
            v
        }
        pub fn run() -> String {
            let y = { let a = 2; a * 3 };
            let x = 1;
            {
                let x = "shadow";
                let _ = x;
            }
            let mut total = 0;
            for i in 0..3 {
                { total += i; }
            }
            let unit = {};
            let nested = { let a = { 1 + 1 }; let b = { let c = a * 3; c }; format!("{}-{}", a, b) };
            format!("{} {} {} {} {} {} {:?} {}", y, x, tail(4), early(2), early(9), total, unit, nested)
        }
        run()
    "#,
    );
    assert_eq!(value, "6 1 9 12 0 3 () 2-6");
    let unit_tail = rejected("pub fn run() -> i64 { let n: i64 = { let t = 1; t; }; n } run()");
    assert!(
        unit_tail.contains("expected `i64`, found `()`"),
        "{unit_tail}"
    );
    rejected("pub fn run() -> i64 { { let t = 1; } t } run()");
}

#[test]
fn language_panic_macros() {
    let value = run_string(
        r#"
        fn later() -> i64 { todo!() }
        fn never() -> i64 { unimplemented!() }
        pub fn run() -> String {
            let x = 5;
            assert!(x > 1);
            assert!(x > 1, "x was {}", x);
            assert_eq!(x, 5);
            assert_eq!(x, 5, "x was {}", x);
            assert_ne!(x, 4);
            debug_assert!(true);
            debug_assert_eq!(x + 1, 6);
            debug_assert_ne!(String::from("a"), "b".to_string());
            assert_eq!(vec![1, 2], vec![1, 2]);
            let y = match x { 5 => 10, _ => unreachable!("bad {}", x) };
            let z = if y > 3 { y } else { panic!("small") };
            format!("ok {} {}", y, z)
        }
        run()
    "#,
    );
    assert_eq!(value, "ok 10 10");
    for (body, message) in [
        ("panic!()", "explicit panic"),
        ("panic!(\"boom {}\", x)", "boom 5"),
        ("assert!(x < 1)", "assertion failed: x < 1"),
        (
            "assert!(s.len()==9 && !s.is_empty())",
            "assertion failed: s.len() == 9 && !s.is_empty()",
        ),
        ("assert!(x < 1, \"x was {x}\")", "x was 5"),
        (
            "assert_eq!(x, 4)",
            "assertion `left == right` failed\n  left: 5\n right: 4",
        ),
        (
            "assert_eq!(s, \"q\", \"with {} args\", 2)",
            "assertion `left == right` failed: with 2 args\n  left: \"ab\"\n right: \"q\"",
        ),
        (
            "assert_ne!(x, 5)",
            "assertion `left != right` failed\n  left: 5\n right: 5",
        ),
        ("debug_assert!(-x > 0)", "assertion failed: -x > 0"),
        ("todo!()", "not yet implemented"),
        ("todo!(\"later\")", "not yet implemented: later"),
        ("unimplemented!()", "not implemented"),
        (
            "unimplemented!(\"not {}\", \"here\")",
            "not implemented: not here",
        ),
        ("unreachable!()", "internal error: entered unreachable code"),
        (
            "unreachable!(\"x is {}\", x)",
            "internal error: entered unreachable code: x is 5",
        ),
    ] {
        let error = rejected(&format!(
            "pub fn run() -> i64 {{ let x = 5; let s = String::from(\"ab\"); {body}; 0 }} run()"
        ));
        assert!(error.contains(message), "{body}: {error}");
    }
    let mismatch = rejected("pub fn run() -> i64 { assert!(1); 0 } run()");
    assert!(mismatch.contains("expected `bool`"), "{mismatch}");
}

#[test]
fn language_to_string_on_references_and_literals() {
    let value = run_string(
        r#"
        fn show(n: &i64, f: &f64, u: &u64, c: &char, b: &bool, s: &String) -> String {
            format!("{} {} {} {} {} {}", n.to_string(), f.to_string(), u.to_string(), c.to_string(), b.to_string(), s.to_string())
        }
        pub fn run() -> String {
            let n = 3;
            let r = &n;
            let v = vec![1, 2, 3];
            let big: Vec<String> = v.iter().filter(|x| **x > 1).map(|x| x.to_string()).collect();
            let t: f32 = 0.1;
            format!(
                "{} {} {} {} {} {} {} {:?} {}",
                r.to_string(), 1.5.to_string(), 'c'.to_string(), true.to_string(), 1.0.to_string(),
                (-2.5f64).to_string(), t.to_string(), big,
                show(&4, &2.0, &u64::MAX, &'z', &false, &String::from("s"))
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "3 1.5 c true 1 -2.5 0.1 [\"2\", \"3\"] 4 2 18446744073709551615 z false s"
    );
}

#[test]
fn language_string_and_vec_methods() {
    let value = run_string(
        r#"
        fn shrink(s: &mut String) { s.truncate(2); }
        pub fn run() -> String {
            let mut s = String::from("héllo");
            let last = s.pop();
            s.insert(0, '>');
            s.insert_str(1, "> ");
            let r = s.remove(0);
            let a = format!("{:?} {} {:?}", last, s, r);
            shrink(&mut s);
            let mut t = String::from("abcdef");
            let tail = t.split_off(4);
            t.clear();
            let b: Vec<u8> = "hé".bytes().collect();
            let n = "hé".as_bytes().len();
            let i: Vec<(usize, char)> = "hé!".char_indices().collect();
            let parts: Vec<&str> = "a,b,,c".splitn(3, ',').collect();
            let utf8 = format!("{:?} {}", String::from_utf8(vec![104, 105]), String::from_utf8(vec![0x41, 0xff]).unwrap_err());
            let mut v: Vec<i32> = Vec::with_capacity(10);
            v.push(1); v.push(2); v.push(3); v.push(4); v.push(5);
            let w: Vec<i32> = v.windows(2).map(|p| p[0] + p[1]).collect();
            let c: Vec<Vec<i32>> = v.chunks(2).map(|p| p.to_vec()).collect();
            let rest = v.split_off(3);
            let name = String::with_capacity(4);
            format!("{a}|{s}|{t}{tail}|{b:?} {n}|{i:?}|{parts:?}|{utf8}|{w:?} {c:?} {v:?} {rest:?} [{name}]")
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Some('o') > héll '>'|> |ef|[104, 195, 169] 3|[(0, 'h'), (1, 'é'), (3, '!')]|[\"a\", \"b\", \",c\"]|\
         Ok(\"hi\") invalid utf-8 sequence of 1 bytes from index 1|[3, 5, 7, 9] [[1, 2], [3, 4], [5]] [1, 2, 3] [4, 5] []"
    );
    for (body, message) in [
        (
            "let mut s = String::from(\"é\"); s.insert(1, 'x')",
            "assertion failed: self.is_char_boundary(idx)",
        ),
        (
            "let mut s = String::from(\"ab\"); s.remove(2)",
            "cannot remove a char from the end of a string",
        ),
        (
            "let mut s = String::from(\"ab\"); s.remove(5)",
            "start byte index 5 is out of bounds for string of length 2",
        ),
        (
            "let mut s = String::from(\"éa\"); s.remove(1)",
            "start byte index 1 is not a char boundary; it is inside 'é' (bytes 0..2 of string)",
        ),
        (
            "let mut s = String::from(\"é\"); s.truncate(1)",
            "assertion failed: self.is_char_boundary(new_len)",
        ),
        (
            "let v = vec![1]; let n = v.windows(0).count()",
            "window size must be non-zero",
        ),
        (
            "let v = vec![1]; let n = v.chunks(0).count()",
            "chunk size must be non-zero",
        ),
        (
            "let mut v = vec![1]; let w = v.split_off(3)",
            "`at` split index (is 3) should be <= len (is 1)",
        ),
    ] {
        let error = rejected(&format!("pub fn run() -> i64 {{ {body}; 0 }} run()"));
        assert!(error.contains(message), "{body}: {error}");
    }
}

#[test]
fn language_byte_and_raw_strings() {
    let value = run_string(
        r##"
        pub fn run() -> String {
            let a = b"hi\n\x00\xff";
            let s: &[u8] = b"ok";
            let raw = r#"say "hi" #now"#;
            let plain = r"back\slash";
            let svg = br#"<a "b">"#;
            let owned = String::from("yo").into_bytes();
            let mut pixels = vec![0u8; 4];
            pixels[3] = 255;
            let r = 1;
            let b = 2;
            format!("{a:?} {s:?}|{raw}|{plain}|{svg:?}|{owned:?}|{pixels:?}|{}", r + b)
        }
        run()
    "##,
    );
    assert_eq!(
        value,
        "[104, 105, 10, 0, 255] [111, 107]|say \"hi\" #now|back\\slash|\
         [60, 97, 32, 34, 98, 34, 62]|[121, 111]|[0, 0, 0, 255]|3"
    );
    rejected("pub fn run() -> i64 { let a = b\"é\"; 0 } run()");
}

#[test]
fn language_std_mem_swap_replace_take() {
    let value = run_string(
        r#"
        use std::mem::{replace, take};
        use std::mem;
        #[derive(Debug, Default)]
        struct P { a: Vec<i64>, b: Vec<i64>, name: String }
        fn rotate(x: &mut i64, y: &mut i64) { mem::swap(x, y); }
        pub fn run() -> String {
            let mut a = 1;
            let mut b = 2;
            std::mem::swap(&mut a, &mut b);
            let old = std::mem::replace(&mut a, 0);
            let mut v = vec![1];
            let t = std::mem::take(&mut v);
            let mut p = P { a: vec![1], b: vec![2, 3], name: String::from("n") };
            mem::swap(&mut p.a, &mut p.b);
            let n = take(&mut p.name);
            let first = replace(&mut p.a[0], 9);
            let (mut x, mut y) = (5, 6);
            rotate(&mut x, &mut y);
            format!("{} {} {} {:?} {:?} {:?} {} {} {} {}", a, b, old, t, v, p, n, first, x, y)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "0 1 2 [1] [] P { a: [9, 3], b: [1], name: \"\" } n 2 6 5"
    );
    // A crate's own `swap` is called as written.
    let own =
        run("fn swap(a: i64, b: i64) -> i64 { a - b } pub fn run() -> i64 { swap(5, 2) } run()");
    assert_eq!(own, 3);
    rejected("pub fn run() -> i64 { let mut a = 1; std::mem::swap(&mut a, &mut a); a } run()");
}

#[test]
fn language_let_else() {
    let value = run_string(
        r#"
        enum Shape { Circle(f64), Square(f64) }
        fn area(s: &Shape) -> f64 {
            let Shape::Circle(r) = s else { return 0.0; };
            3.0 * r * r
        }
        fn parse(t: &str) -> i64 {
            let Ok(n) = t.parse::<i64>() else { panic!("bad {}", t) };
            n
        }
        pub fn run() -> String {
            let Some(q) = Some(3) else { return String::new(); };
            let mut letters = String::new();
            for name in vec!["ab", "", "cd"] {
                let Some(mut c) = name.chars().next() else { continue; };
                c = c.to_ascii_uppercase();
                letters.push(c);
            }
            let x = if q > 2 { 1 } else { 2 };
            let None = Some(1) else { return format!("{} {} {} {} {}", q, letters, area(&Shape::Circle(1.0)), area(&Shape::Square(2.0)), parse("42") + x); };
            String::new()
        }
        run()
    "#,
    );
    assert_eq!(value, "3 AC 3 0 43");
    let error = rejected("pub fn run() -> i64 { let Some(x) = Some(1) else { 0 }; x } run()");
    assert!(error.contains("`!`"), "{error}");
    let error = rejected("pub fn run() -> i64 { let Some(x) = Some(1) else { return 0; }; } run()");
    assert!(!error.is_empty());
    rejected(
        "pub fn run() -> i64 { let Some(x) = Some(1) else { let y = x; return 0; }; x } run()",
    );
}

#[test]
fn language_nested_fn_items() {
    let value = run_string(
        r#"
        struct C { n: i64 }
        impl C {
            fn get(&self) -> i64 { fn add(a: i64, b: i64) -> i64 { a + b } add(self.n, 1) }
        }
        pub fn run() -> String {
            let first = twice(sq(3));
            fn sq(x: i64) -> i64 { x * x }
            fn twice(x: i64) -> i64 { fact(2) * x / 2 }
            fn fact(n: i64) -> i64 { if n <= 1 { 1 } else { n * fact(n - 1) } }
            let f: fn(i64) -> i64 = sq;
            let label = if true {
                fn inner() -> String { String::from("inner") }
                inner()
            } else {
                String::new()
            };
            format!("{} {} {} {}", first, f(5), label, C { n: 1 }.get())
        }
        run()
    "#,
    );
    assert_eq!(value, "9 25 inner 2");
}

#[test]
fn language_items_inside_block_expressions() {
    // A `static`, `const` or `fn` item in a block, nested blocks among
    // them, and a `&'static` borrow of a body's `static`.
    let value = run_string(
        r#"
        fn place() -> &'static u32 {
            static PLACE: u32 = 9;
            &PLACE
        }
        pub fn run() -> String {
            let after_static = { static N: u32 = 3; N + 1 };
            let after_const = { const M: u32 = 4; M * 2 };
            let after_fn = { fn double(value: u32) -> u32 { value * 2 } double(5) };
            let nested = {
                #[allow(dead_code)]
                static OUTER: u32 = { 1 };
                { const INNER: u32 = 20; OUTER + INNER }
            };
            format!("{after_static} {after_const} {after_fn} {nested} {}", place())
        }
        run()
    "#,
    );
    assert_eq!(value, "4 8 10 21 9");
}

#[test]
fn language_statics_are_named_in_their_blocks() {
    // Two blocks' statics of one name are two statics, as two expansions of
    // a macro that declares one are; a static names a sibling declared
    // after it; and a static shadows a module item.
    let value = run_string(
        r#"
        const N: u32 = 100;
        macro_rules! counted {
            ($value:expr) => {{ static COUNT: u32 = $value; COUNT }};
        }
        fn one() -> u32 { static N: u32 = 1; N }
        fn two() -> u32 { static N: u32 = 2; N }
        fn siblings() -> u32 {
            static FIRST: u32 = SECOND + 1;
            static SECOND: u32 = 20;
            FIRST
        }
        pub fn run() -> String {
            format!("{} {} {} {} {} {}", one(), two(), counted!(3), counted!(4), siblings(), N)
        }
        run()
    "#,
    );
    assert_eq!(value, "1 2 3 4 21 100");
}

#[test]
fn language_untyped_integers_are_i32() {
    let error = rejected("pub fn run() -> i64 { let f = (1..=20).fold(1, |a, b| a * b); println!(\"{}\", f); 0 } run()");
    assert!(
        error.contains("attempt to multiply with overflow"),
        "{error}"
    );
    let error = rejected("pub fn run() -> i64 { let mut x = 2147483600; for _ in 0..100 { x += 1; } println!(\"{}\", x); 0 } run()");
    assert!(error.contains("attempt to add with overflow"), "{error}");
    // A literal an `i64` binds is an `i64`, before or after the arithmetic.
    let value = run(r#"
        fn widen(x: i64) -> i64 { x }
        pub fn run() -> i64 {
            let mut x = 2147483600;
            x += 100;
            let y: i64 = 3_000_000_000 * 2;
            widen(x) + y
        }
        run()
    "#);
    assert_eq!(value, 2_147_483_700 + 6_000_000_000);
    let value = run_string(
        "pub fn run() -> String { let n = 7; let m = n * 6; format!(\"{} {}\", m, (1..=10).fold(1, |a, b| a * b)) } run()",
    );
    assert_eq!(value, "42 3628800");
}

#[test]
fn language_debug_escapes_strings_and_chars() {
    let value = run_string(
        r#"
        #[derive(Debug)]
        struct S { name: String, c: char }
        pub fn run() -> String {
            let s = "a\"b\n\t\\ é \u{7f} \u{301}x '";
            let v = vec![String::from("x\"y"), String::from("__rawr_z")];
            format!(
                "{:?}|{:?} {:?} {:?} {:?}|{:?} {:?}|{:?}|{:?}",
                s, '\'', '"', '\n', '\u{301}', v, Some("q\""),
                S { name: String::from("n\"m"), c: '\'' }, ("t\"", 'x')
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        r#""a\"b\n\t\\ é \u{7f} \u{301}x '"|'\'' '"' '\n' '\u{301}'|["x\"y", "__rawr_z"] Some("q\"")|S { name: "n\"m", c: '\'' }|("t\"", 'x')"#
    );
}

/// Every float method the checker accepts runs, and gives Rust's value.
#[test]
fn language_every_accepted_float_method_runs() {
    /// What a float method's call prints, as Rust computes it.
    type Expected = Box<dyn Fn(f64) -> String>;
    let unary = |name: &str, x: f64| -> String {
        match name {
            "abs" => format!("{:?}", x.abs()),
            "sqrt" => format!("{:?}", x.sqrt()),
            "floor" => format!("{:?}", x.floor()),
            "ceil" => format!("{:?}", x.ceil()),
            "round" => format!("{:?}", x.round()),
            "trunc" => format!("{:?}", x.trunc()),
            "is_nan" => format!("{:?}", x.is_nan()),
            "fract" => format!("{:?}", x.fract()),
            "is_finite" => format!("{:?}", x.is_finite()),
            "is_infinite" => format!("{:?}", x.is_infinite()),
            "sin" => format!("{:?}", x.sin()),
            "cos" => format!("{:?}", x.cos()),
            "tan" => format!("{:?}", x.tan()),
            "asin" => format!("{:?}", x.asin()),
            "acos" => format!("{:?}", x.acos()),
            "atan" => format!("{:?}", x.atan()),
            "sinh" => format!("{:?}", x.sinh()),
            "cosh" => format!("{:?}", x.cosh()),
            "tanh" => format!("{:?}", x.tanh()),
            "asinh" => format!("{:?}", x.asinh()),
            "acosh" => format!("{:?}", x.acosh()),
            "atanh" => format!("{:?}", x.atanh()),
            "exp" => format!("{:?}", x.exp()),
            "ln" => format!("{:?}", x.ln()),
            "log10" => format!("{:?}", x.log10()),
            "to_degrees" => format!("{:?}", x.to_degrees()),
            "to_radians" => format!("{:?}", x.to_radians()),
            "signum" => format!("{:?}", x.signum()),
            other => panic!("`{other}` is accepted on floats but this test does not know it"),
        }
    };
    let mut calls: Vec<(String, Expected)> = rawr_lower::FLOAT_UNARY_METHODS
        .iter()
        .map(|(name, _)| {
            let name = name.to_string();
            let expected: Expected = Box::new({
                let name = name.clone();
                move |x| unary(&name, x)
            });
            (format!("{name}()"), expected)
        })
        .collect();
    calls.push((
        "powi(3)".into(),
        Box::new(|x: f64| format!("{:?}", x.powi(3))),
    ));
    calls.push((
        "atan2(1.5)".into(),
        Box::new(|x: f64| format!("{:?}", x.atan2(1.5))),
    ));
    calls.push((
        "hypot(1.5)".into(),
        Box::new(|x: f64| format!("{:?}", x.hypot(1.5))),
    ));
    calls.push((
        "log(2.0)".into(),
        Box::new(|x: f64| format!("{:?}", x.log(2.0))),
    ));
    calls.push((
        "powf(0.5)".into(),
        Box::new(|x: f64| format!("{:?}", x.powf(0.5))),
    ));
    calls.push((
        "min(1.0)".into(),
        Box::new(|x: f64| format!("{:?}", x.min(1.0))),
    ));
    calls.push((
        "max(1.0)".into(),
        Box::new(|x: f64| format!("{:?}", x.max(1.0))),
    ));
    calls.push((
        "clamp(-1.0, 1.0)".into(),
        Box::new(|x: f64| format!("{:?}", x.clamp(-1.0, 1.0))),
    ));
    calls.push((
        "partial_cmp(&1.0)".into(),
        Box::new(|x: f64| format!("{:?}", x.partial_cmp(&1.0))),
    ));
    calls.push((
        "to_string()".into(),
        Box::new(|x: f64| format!("{:?}", x.to_string())),
    ));
    calls.push(("clone()".into(), Box::new(|x: f64| format!("{:?}", x))));
    for (call, expected) in &calls {
        for x in [2.25, -2.5, 0.5, -0.5, 3.0] {
            for ty in ["f64", "f32"] {
                let source = format!(
                    "pub fn run() -> String {{ let x: {ty} = {x:?}; format!(\"{{:?}}\", x.{call}) }} run()"
                );
                let value = Compiler::new(&Engine::new())
                    .eval::<String>(&source)
                    .unwrap_or_else(|error| panic!("{ty}::{call} of {x}: {error}"));
                // An `f32` result prints as an `f32`.
                let mut expected = expected(x);
                if ty == "f32" {
                    if let Ok(number) = expected.parse::<f64>() {
                        expected = format!("{:?}", number as f32);
                    } else if let Some(number) = expected
                        .strip_prefix('"')
                        .and_then(|text| text.strip_suffix('"'))
                        .and_then(|text| text.parse::<f64>().ok())
                    {
                        expected = format!("{:?}", (number as f32).to_string());
                    }
                }
                assert_eq!(value, expected, "{ty}::{call} of {x}");
            }
        }
    }
}

/// Every placeholder of std::fmt's grammar prints Rust's text: the table
/// is checked against the same program built by cargo.
#[test]
fn language_format_specs_match_rust() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
pub fn run() -> String {
    let digits: usize = 5;
    let width: usize = 8;
    let x: f64 = 3.14159;
    let n: i32 = 255;
    let neg: i32 = -42;
    let big: u64 = u64::MAX;
    let s = "hello";
    let c = 'z';
    let b = true;
    let v = vec![1, 2, 3];
    let f: f32 = 1.5;
    let name = "Rawr";
    let mut out = String::new();
    out = out + &format!("{:0digits$}", 1, digits = 5) + "\n";
    out = out + &format!("{:*^10}", "mid") + "\n";
    out = out + &format!("{:<8}|", "ab") + "\n";
    out = out + &format!("{:>8}|", "ab") + "\n";
    out = out + &format!("{:^9}|", "ab") + "\n";
    out = out + &format!("{:+}", 5) + "\n";
    out = out + &format!("{:+}", -5) + "\n";
    out = out + &format!("{:+.2}", x) + "\n";
    out = out + &format!("{:#x}", n) + "\n";
    out = out + &format!("{:#X}", n) + "\n";
    out = out + &format!("{:#o}", n) + "\n";
    out = out + &format!("{:#b}", 5u8) + "\n";
    out = out + &format!("{:x}", neg) + "\n";
    out = out + &format!("{:08.3}", x) + "\n";
    out = out + &format!("{:#010x}", n) + "\n";
    out = out + &format!("{:1$}|", 7, 4) + "\n";
    out = out + &format!("{:width$}|", 7) + "\n";
    out = out + &format!("{:>width$.prec$}", x, prec = 2) + "\n";
    out = out + &format!("{:.*}", 3, x) + "\n";
    out = out + &format!("{:.1$}", x, 1) + "\n";
    out = out + &format!("{0} {1} {0}", "a", "b") + "\n";
    out = out + &format!("{1:?} {0}", "a", "b") + "\n";
    out = out + &format!("{name} {digits}") + "\n";
    out = out + &format!("{x:>10.2}") + "\n";
    out = out + &format!("{:e}", 1234.5) + "\n";
    out = out + &format!("{:E}", 0.00012) + "\n";
    out = out + &format!("{:.2e}", 1234.5) + "\n";
    out = out + &format!("{:e}", 1500) + "\n";
    out = out + &format!("{:x?}", 255) + "\n";
    out = out + &format!("{:X?}", 255) + "\n";
    out = out + &format!("{:#?}", v) + "\n";
    out = out + &format!("{:?}", s) + "\n";
    out = out + &format!("{:>8?}|", s) + "\n";
    out = out + &format!("{:5}|", c) + "\n";
    out = out + &format!("{:>6}|", b) + "\n";
    out = out + &format!("{:.3}", "abcdef") + "\n";
    out = out + &format!("{:>8.3}|", "abcdef") + "\n";
    out = out + &format!("{:?}", x) + "\n";
    out = out + &format!("{:?}", f) + "\n";
    out = out + &format!("{}", big) + "\n";
    out = out + &format!("{:x}", big) + "\n";
    out = out + &format!("{:05}", -42) + "\n";
    out = out + &format!("{:<05}", 7) + "\n";
    out = out + &format!("{:^+9.1}|", x) + "\n";
    out = out + &format!("{:#b}", 0) + "\n";
    out = out + &format!("{{}} {}", 1) + "\n";
    out = out + &format!("{:-^7}", "") + "\n";
    out = out + &format!("{:.0}", 2.5) + "\n";
    out = out + &format!("{:10.3e}|", 123456.0) + "\n";
    out = out + &format!("{:05}|", "ab") + "\n";
    out = out + &format!("{:#x?}", 255) + "\n";
    out = out + &format!("{:+e}", 1234.5) + "\n";
    out = out + &format!("{:?} {}", s, s) + "\n";
    out
}
run()
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let expected = r#"00001
***mid****
ab      |
      ab|
   ab    |
+5
-5
+3.14
0xff
0xFF
0o377
0b101
ffffffd6
0003.142
0x000000ff
   7|
       7|
    3.14
3.142
3.1
a b a
"b" a
Rawr 5
      3.14
1.2345e3
1.2E-4
1.23e3
1.5e3
ff
FF
[
    1,
    2,
    3,
]
"hello"
"hello"|
z    |
  true|
abc
     abc|
3.14159
1.5
18446744073709551615
ffffffffffffffff
-0042
00007
  +3.1   |
0b0
{} 1
-------
2
   1.235e5|
ab   |
0xff
+1.2345e3
"hello" hello
"#;
    for (line, (actual, expected)) in value.lines().zip(expected.lines()).enumerate() {
        assert_eq!(actual, expected, "line {}", line + 1);
    }
    assert_eq!(value, expected);
}

#[test]
fn language_format_strings_are_checked_as_rustc_does() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            pub fn run() -> String {
                println!("{:0digits$}", 1, digits = 5);
                let width: usize = 6;
                let y = 2.5;
                format!("{:0digits$}|{y:>width$}|{:>1$}|{:.*}", 1, 7, 3, y, digits = 5)
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let (width, y) = (6usize, 2.5);
    assert_eq!(
        value,
        format!(
            "{:0digits$}|{y:>width$}|{:>1$}|{:.*}",
            1,
            7,
            3,
            y,
            digits = 5
        )
    );
    for source in [
        r#"format!("{} {}", 1)"#,
        r#"format!("{}", 1, 2)"#,
        r#"format!("{a}", b = 1)"#,
        r#"format!("{missing}")"#,
        r#"format!("{:1$}", 7)"#,
        r#"format!("{:.*}", 2.5)"#,
        r#"format!("{:x}", 2.5)"#,
        r#"format!("{:o}", "s")"#,
        r#"format!("{:e}", true)"#,
        r#"format!("{:width$}", 1, width = 2.5)"#,
        r#"format!("{:q}", 1)"#,
        r#"format!("{")"#,
        r#"format!("}")"#,
    ] {
        rejected(&format!(
            "pub fn run() -> i64 {{ let s = {source}; 0 }} run()"
        ));
    }
}

#[test]
fn language_builtin_functions_as_values() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            #[derive(Debug)]
            enum Word { Named(String) }
            pub fn run() -> String {
                let words: Vec<String> = vec!["a", "b"].into_iter().map(String::from).collect();
                let roots: Vec<f64> = vec![4.0, 9.0].into_iter().map(f64::sqrt).collect();
                let ones: Vec<i64> = vec![true, false].into_iter().map(i64::from).collect();
                let named: Vec<Word> = words.clone().into_iter().map(Word::Named).collect();
                let letters: Vec<char> = "ab".chars().collect();
                let upper: Vec<char> = letters.iter().map(char::to_ascii_uppercase).collect();
                format!("{:?} {:?} {:?} {:?} {:?}", words, roots, ones, named, upper)
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        value,
        r#"["a", "b"] [2.0, 3.0] [1, 0] [Named("a"), Named("b")] ['A', 'B']"#
    );
}

#[test]
fn language_fn_traits_with_lifetimes_and_auto_traits() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            fn apply<'a>(f: impl Fn(i64) -> i64 + 'a, x: i64) -> i64 {
                f(x)
            }
            fn twice(f: &dyn Fn(i64) -> i64, x: i64) -> i64 {
                f(f(x))
            }
            fn count(mut f: impl FnMut() -> i64 + Send) -> i64 {
                f() + f()
            }
            fn adder<'a>(n: &'a i64) -> impl Fn(i64) -> i64 + 'a {
                move |x| x + *n
            }
            fn boxed(n: i64) -> Box<dyn Fn(i64) -> i64 + Send + 'static> {
                Box::new(move |x| x * n)
            }
            pub fn run() -> String {
                let n = 5;
                let mut calls = 0;
                let a = apply(|x| x + 1, 1);
                let b = twice(&|x| x * 3, 2);
                let c = count(|| { calls += 1; calls });
                let d = adder(&n)(10);
                let e = boxed(3)(4);
                format!("{a} {b} {c} {d} {e}")
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    // The same program built by rustc prints `2 18 3 15 12`.
    assert_eq!(value, "2 18 3 15 12");
    // An `impl` function type takes any trait after it, as rustc's does:
    // a closure that captures nothing is `Clone`, so rustc prints `1`.
    assert_eq!(
        run_string("fn f(g: impl Fn(i64) -> i64 + Clone) -> i64 { g(1) } pub fn run() -> String { f(|x| x).to_string() } run()"),
        "1"
    );
    rejected("fn f(g: Box<dyn Fn(i64) -> i64 + Clone>) -> i64 { g(1) } pub fn run() -> i64 { f(Box::new(|x| x)) } run()");
}

#[test]
fn language_ranges_as_types_and_hand_written_hash() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
use std::collections::HashSet;
use std::hash::Hash;
use std::ops::{Range, RangeInclusive};

struct Bounds {
    span: RangeInclusive<i64>,
    half: Range<usize>,
    unit: RangeInclusive<f64>,
}

fn width(range: &RangeInclusive<i64>) -> i64 {
    range.end() - range.start()
}

fn make(n: i64) -> RangeInclusive<i64> {
    0..=n
}

#[derive(Debug, Eq, PartialEq)]
struct Tag {
    name: String,
}

impl Hash for Tag {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

#[derive(Debug, Hash, PartialEq, Eq)]
struct Pair(i64, i64);

pub fn run() -> String {
    let b = Bounds { span: 2..=9, half: 0..4, unit: 0.0..=1.0 };
    let copy = b.span.clone();
    let total: i64 = make(4).sum();
    let mut tags = HashSet::new();
    tags.insert(Tag { name: String::from("a") });
    tags.insert(Tag { name: String::from("a") });
    tags.insert(Tag { name: String::from("b") });
    let mut pairs = HashSet::new();
    pairs.insert(Pair(1, 2));
    pairs.insert(Pair(1, 2));
    format!(
        "{} {} {} {} {} {} {} {} {}",
        width(&b.span),
        b.half.len(),
        copy.contains(&5),
        total,
        *b.span.start(),
        b.unit.contains(&0.5),
        b.unit.end(),
        tags.len(),
        pairs.len()
    )
}
run()
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    // The same program built by rustc prints this.
    assert_eq!(value, "7 4 true 10 2 true 1 2 1");
}

#[test]
fn language_float_constants_and_compile_time_text() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            use std::f32::consts::TAU;
            use std::f64::consts;
            pub fn run() -> String {
                let text = concat!("ra", "wr", '-', 1, 2.5, true, stringify!(a + b));
                format!("{:.5} {:.5} {:.5} {}", std::f64::consts::PI, consts::E, TAU, text)
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        value,
        format!(
            "{:.5} {:.5} {:.5} {}",
            std::f64::consts::PI,
            std::f64::consts::E,
            std::f32::consts::TAU,
            concat!("ra", "wr", '-', 1, 2.5, true, stringify!(a + b))
        )
    );
    // Without a file on disk there is no project for `env!` or a path for
    // `include_str!` to name.
    let error = rejected(r#"pub fn run() -> i64 { let p = env!("CARGO_MANIFEST_DIR"); 0 } run()"#);
    assert!(error.contains("env!"), "{error}");
    let error = rejected(r#"pub fn run() -> i64 { let p = include_str!("x.txt"); 0 } run()"#);
    assert!(error.contains("not in one"), "{error}");
}

#[test]
fn language_impl_trait_with_associated_type_equalities() {
    let value = run(r#"
        trait Shape {
            type Output;
            fn area(&self) -> Self::Output;
        }
        struct Square(i64);
        impl Shape for Square {
            type Output = i64;
            fn area(&self) -> i64 { self.0 * self.0 }
        }
        fn total(shape: impl Shape<Output = i64>, extra: i64) -> i64 {
            shape.area() + extra
        }
        fn evens() -> impl Iterator<Item = i64> {
            vec![2, 4].into_iter()
        }
        pub fn run() -> i64 {
            total(Square(3), evens().sum::<i64>())
        }
        run()
    "#);
    assert_eq!(value, 15);
}

#[test]
fn language_statics_and_unsafe_blocks() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            static LIMIT: i64 = 40;
            pub static NAMES: [&str; 2] = ["a", "b"];
            pub fn run() -> String {
                let doubled = unsafe { LIMIT * 2 };
                format!("{} {} {}", LIMIT + 2, NAMES[1], doubled)
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    // The same program built by rustc prints `42 b 80`.
    assert_eq!(value, "42 b 80");
    let error = rejected("static mut COUNT: i64 = 0; pub fn run() -> i64 { 0 } run()");
    assert!(error.contains("static mut"), "{error}");
    let error = rejected("unsafe fn f() {} pub fn run() -> i64 { 0 } run()");
    assert!(error.contains("not supported in Rawr yet"), "{error}");
}

#[test]
fn language_range_bounds_take_the_element_kind() {
    let value = Compiler::new(&Engine::new())
        .eval::<f64>(
            r#"
            use std::ops::RangeInclusive;
            const SIZE: RangeInclusive<f32> = 200.0..=400.0;
            pub fn run() -> f32 {
                let middle: Option<f32> = true.then_some(SIZE.start() + (SIZE.end() - SIZE.start()) / 2.0);
                middle.unwrap()
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(value, 300.0);
}

/// iced's game_of_life (#1055): `a..=b` of any integer kind is a
/// `RangeInclusive` of that kind, a value that is also an iterator of it.
#[test]
fn language_an_inclusive_range_of_any_integer_kind_is_a_range_of_it() {
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            use std::ops::RangeInclusive;
            struct Region { first: isize, rows: isize }
            impl Region {
                fn rows(&self) -> RangeInclusive<isize> {
                    self.first..=self.first + self.rows
                }
            }
            pub fn run() -> String {
                let region = Region { first: -2, rows: 3 };
                let rows = region.rows();
                let total: isize = rows.clone().sum();
                let start: isize = *rows.start();
                let small: RangeInclusive<u8> = 1..=4;
                let bytes: Vec<u8> = small.clone().collect();
                let mut doubled = Vec::new();
                for row in region.rows() {
                    let row: isize = row * 2;
                    doubled.push(row);
                }
                format!(
                    "{} {} {} {} {:?} {:?} {}",
                    total,
                    start,
                    rows.end(),
                    rows.contains(&0),
                    bytes,
                    doubled,
                    small.count()
                )
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    // The same program built by rustc prints this.
    assert_eq!(value, "-2 -2 1 true [1, 2, 3, 4] [-4, -2, 0, 2] 4");
    // It is `Clone` and `Debug` where a bound asks, as `T` is.
    let value = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            use std::ops::RangeInclusive;
            fn shown<T: Clone + std::fmt::Debug>(value: T) -> String {
                format!("{:?} {:?}", value.clone(), value)
            }
            pub fn run() -> String {
                let rows: RangeInclusive<usize> = 2..=4;
                let back: RangeInclusive<isize> = -1..=1;
                format!("{} {:?}", shown(rows), back)
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(value, "2..=4 2..=4 -1..=1");
    // A range of one kind is not a range of another: rustc's E0308, whose
    // label names the types forced trimmed and whose note by their paths.
    let source = "use std::ops::RangeInclusive; \
         fn f(n: isize) -> RangeInclusive<isize> { 0..=n } \
         pub fn run() -> i64 { let r: RangeInclusive<u8> = f(3); 0 } run()";
    let error = Compiler::new(&Engine::new())
        .compile(source)
        .map(|_| ())
        .expect_err("Rust rejects this program");
    let evidence = rawr_runtime::diagnostic::Source::new("main.rs", source)
        .expect("a test source has an identity");
    let shown = rawr_runtime::diagnostic::render(
        &error.report(evidence).expect("the error is in the source"),
    );
    for part in [
        "^^^^ expected `RangeInclusive<u8>`, found `RangeInclusive<isize>`",
        "expected due to this",
        "  = note: expected struct `std::ops::RangeInclusive<u8>`\n             found struct \
         `std::ops::RangeInclusive<isize>`",
    ] {
        assert!(shown.contains(part), "{shown}");
    }
}

#[test]
fn language_mut_methods_through_field_and_element_places() {
    let value = run(r#"
        struct Counter { n: i64 }
        impl Counter { fn bump(&mut self) { self.n += 1; } }
        struct Inner { log: Vec<i64>, name: String, items: Vec<Counter> }
        struct State { text: String, inner: Inner, rows: Vec<String> }
        impl State {
            fn change(&mut self, x: &str) {
                self.text.push_str(&x);
                self.text.push('!');
                self.inner.name.push_str(x);
                self.inner.log.push(3);
                self.inner.log.sort();
                self.inner.log.sort_by_key(|n| -*n);
                self.rows[0].push_str("z");
                self.inner.items[0].bump();
                self.inner.items.iter_mut().for_each(|c| c.n *= 10);
            }
        }
        pub fn run() -> i64 {
            let mut s = State {
                text: String::new(),
                inner: Inner { log: vec![5, 1], name: String::from("n"), items: vec![Counter { n: 1 }] },
                rows: vec![String::from("a")],
            };
            s.change("ab");
            let mut v = vec![String::from("q")];
            v[0].push_str("rs");
            let ok = s.text == "ab!" && s.inner.name == "nab" && s.rows[0] == "az" && v[0] == "qrs";
            if ok { s.inner.log[0] * 100 + s.inner.log[2] * 10 + s.inner.items[0].n } else { -1 }
        }
        run()
    "#);
    assert_eq!(value, 5 * 100 + 10 + 20);
    let error = rejected(
        r#"
        struct S { text: String }
        impl S { fn f(&self) { self.text.push_str("x"); } }
        pub fn run() -> i64 { 0 }
        run()
    "#,
    );
    assert!(error.contains("self"), "{error}");
}

#[test]
fn language_patterns_on_mut_places_write_their_bindings_back() {
    let value = run(r#"
        enum Mode { Preview, Stream { content: String, offset: usize } }
        enum State { Idle, Ticking { last: i64, ticks: i64 } }
        struct App { mode: Mode, out: String, state: State, total: i64 }
        impl App {
            fn next(&mut self) {
                match &mut self.mode {
                    Mode::Preview => {}
                    Mode::Stream { content, offset } => {
                        if *offset >= content.len() {
                            self.mode = Mode::Preview;
                        } else if let Some(token) = content[*offset..].chars().next() {
                            self.out.push(token);
                            *offset += token.len_utf8();
                        }
                    }
                }
            }
            fn tick(&mut self, now: i64) -> i64 {
                if let State::Ticking { last, ticks } = &mut self.state {
                    self.total += now - *last;
                    *last = now;
                    *ticks += 1;
                    if *ticks == 2 { return 1; }
                }
                0
            }
        }
        fn grow(slots: &mut Vec<Option<i64>>) -> i64 {
            let mut total = 0;
            for slot in slots.iter_mut() {
                if let Some(n) = slot { *n *= 2; total += *n; }
            }
            match &mut slots[0] { Some(n) if *n > 100 => *n = 0, Some(n) => *n += 1, None => {} }
            total
        }
        pub fn run() -> i64 {
            let mut app = App {
                mode: Mode::Stream { content: String::from("héy"), offset: 0 },
                out: String::new(),
                state: State::Ticking { last: 1, ticks: 0 },
                total: 0,
            };
            for _ in 0..5 { app.next(); }
            let early = app.tick(5) * 10 + app.tick(9);
            let ticks = match &app.state { State::Ticking { ticks, .. } => *ticks, State::Idle => -1 };
            let mut slots = vec![Some(1), None, Some(5)];
            let doubled = grow(&mut slots);
            let mut opt = Some(0);
            while let Some(n) = &mut opt {
                *n += 1;
                if *n > 3 { break; }
            }
            let mut x = Some(1);
            match &mut x { Some(v) => *v += 1, None => {} }
            let preview = matches!(app.mode, Mode::Preview) && app.out == "héy";
            if !preview { return -1; }
            app.total * 1000000 + early * 10000 + ticks * 1000 + doubled * 10
                + slots[0].unwrap() + opt.unwrap() * 100 + x.unwrap() * 100000
        }
        run()
    "#);
    assert_eq!(
        value,
        8 * 1000000 + 10000 + 2 * 1000 + 12 * 10 + 3 + 4 * 100 + 2 * 100000
    );
}

#[test]
fn language_mut_pattern_write_back_keeps_a_nan_neighbour() {
    // The place is unchanged when the body leaves it alone, even though a
    // NaN field is never `==` to itself.
    let value = run(r#"
        enum State { Idle, Running { progress: f32, rate: f32 } }
        struct App { state: State }
        impl App {
            fn step(&mut self) {
                if let State::Running { progress, .. } = &mut self.state { *progress = 42.0; }
            }
        }
        pub fn run() -> i64 {
            let zero: f32 = 0.0;
            let mut app = App { state: State::Running { progress: 0.0, rate: zero / zero } };
            app.step();
            match app.state { State::Running { progress, .. } => progress as i64, State::Idle => -1 }
        }
        run()
    "#);
    assert_eq!(value, 42);
}

#[test]
fn language_let_patterns_on_mut_places_write_their_bindings_back() {
    let value = run(r#"
        struct P { x: i64, y: i64 }
        struct T { o: Option<i64>, p: P }
        impl T {
            fn set(&mut self) {
                let Some(x) = &mut self.o else { return; };
                *x = 5;
                let P { x, .. } = &mut self.p;
                *x += 10;
            }
        }
        pub fn run() -> i64 {
            let mut t = T { o: Some(1), p: P { x: 1, y: 2 } };
            t.set();
            let mut o = Some(1);
            let Some(n) = &mut o else { return 0; };
            *n = 6;
            let mut pair = (1, 2);
            let (a, b) = &mut pair;
            *a += 1;
            *b += 1;
            t.o.unwrap() * 1000 + t.p.x * 10 + o.unwrap() + pair.0 * 100000 + pair.1 * 1000000
        }
        run()
    "#);
    assert_eq!(value, 5 * 1000 + 11 * 10 + 6 + 2 * 100000 + 3 * 1000000);
    let error = rejected(
        "pub fn run() -> i64 { let mut o = Some(1); let Some(x) = &mut o; *x = 2; 0 } run()",
    );
    assert!(error.contains("refutable"), "{error}");
}

#[test]
fn language_patterns_on_a_mut_receiver_write_back() {
    let value = run(r#"
        enum S { A { x: i64 }, B(i64) }
        impl S {
            fn set(&mut self) { match self { S::A { x } => *x = 4, S::B(n) => *n += 1 } }
            fn bump(&mut self) { if let S::A { x } = self { *x += 10; } }
            fn get(&self) -> i64 { match self { S::A { x } => *x, S::B(n) => *n } }
        }
        pub fn run() -> i64 {
            let mut a = S::A { x: 1 };
            a.set();
            a.bump();
            let mut b = S::B(7);
            b.set();
            a.get() * 100 + b.get()
        }
        run()
    "#);
    assert_eq!(value, 14 * 100 + 8);
}

#[test]
fn language_slice_patterns_on_mut_places_write_back() {
    let value = run(r#"
        pub fn run() -> i64 {
            let mut v = vec![1, 2, 3, 4];
            if let [first, .., last] = &mut v[..] { *first = 5; *last = 9; }
            if let [a, b] = &mut v[1..3] { *a += 10; *b += 20; }
            match v.as_mut_slice() { [.., z] => *z += 100, [] => {} }
            v[0] * 1000000 + v[1] * 10000 + v[2] * 100 + v[3] - 100
        }
        run()
    "#);
    assert_eq!(value, 5 * 1000000 + 12 * 10000 + 23 * 100 + 9);
}

#[test]
fn language_ref_mut_in_match_and_if_let_writes_back() {
    let value = run(r#"
        struct H { o: Option<i64>, pair: (i64, i64) }
        impl H {
            fn f(&mut self) {
                if let Some(ref mut x) = self.o { *x = 8; }
                match self.pair { (ref mut a, _) => *a += 1 }
            }
        }
        pub fn run() -> i64 {
            let mut h = H { o: Some(1), pair: (4, 0) };
            h.f();
            let mut o = Some(1);
            match o { Some(ref mut x) => *x += 2, None => {} }
            h.o.unwrap() * 100 + h.pair.0 * 10 + o.unwrap()
        }
        run()
    "#);
    assert_eq!(value, 8 * 100 + 5 * 10 + 3);
    rejected("pub fn run() -> i64 { let o = Some(1); match o { Some(ref mut x) => *x += 2, None => {} } 0 } run()");
}

#[test]
fn language_mutable_loops_destructure_their_elements() {
    let value = run(r#"
        struct P { x: i64, y: i64 }
        pub fn run() -> i64 {
            let mut pairs = vec![(1, 2), (3, 4)];
            for (a, b) in pairs.iter_mut() { *a += 1; *b *= 2; }
            let mut points = vec![P { x: 1, y: 1 }, P { x: 2, y: 2 }];
            for P { x, .. } in &mut points { *x *= 10; }
            for (i, (a, _)) in pairs.iter_mut().enumerate() { *a += i as i64 * 100; }
            pairs[0].0 * 1000000 + pairs[1].0 * 10000 + pairs[1].1 * 1000 + points[1].x * 10 + points[0].y
        }
        run()
    "#);
    assert_eq!(value, 2 * 1000000 + 104 * 10000 + 8 * 1000 + 20 * 10 + 1);
}

#[test]
fn language_a_pattern_inside_a_mut_pattern_writes_back_through_both() {
    let value = run(r#"
        enum S { A(Option<i64>), B }
        struct H { s: S }
        impl H {
            fn f(&mut self) {
                match &mut self.s {
                    S::A(o) => {
                        let Some(x) = o else { return; };
                        *x = 9;
                    }
                    S::B => {}
                }
            }
        }
        pub fn run() -> i64 {
            let mut h = H { s: S::A(Some(1)) };
            h.f();
            match h.s { S::A(Some(x)) => x, _ => 0 }
        }
        run()
    "#);
    assert_eq!(value, 9);
}

#[test]
fn language_let_chains() {
    let value = run(r#"
        enum Shape { Dot, Circle(Option<i64>) }
        struct H { o: Option<i64>, shape: Shape }
        impl H {
            fn grow(&mut self) {
                if let Some(n) = &mut self.o && *n > 0 && let Shape::Circle(Some(r)) = &mut self.shape {
                    *n += 1;
                    *r *= 2;
                }
            }
        }
        fn first_even(v: &Vec<i64>) -> i64 {
            if let Some(x) = v.first() && *x % 2 == 0 { *x } else if v.len() > 1 && let Some(y) = v.last() { *y } else { -1 }
        }
        pub fn run() -> i64 {
            let mut h = H { o: Some(1), shape: Shape::Circle(Some(5)) };
            h.grow();
            let a = Some(3);
            let b: Option<i64> = None;
            let both = if let Some(x) = a && let Some(y) = b { x + y } else { 0 };
            let gated = if a.is_some() && let Some(x) = a && x > 2 { x * 100 } else { 0 };
            let mut stack = vec![1, 2, 3, 4];
            let mut taken = 0;
            while let Some(top) = stack.pop() && top > 2 { taken += top; }
            let r = match h.shape { Shape::Circle(Some(r)) => r, _ => 0 };
            h.o.unwrap() * 1000000 + r * 10000 + both + gated + taken * 10
                + first_even(&vec![4, 5]) * 1000 + first_even(&vec![3, 7]) * 100000
        }
        run()
    "#);
    assert_eq!(
        value,
        (2 * 1000000 + 10 * 10000) + 300 + 7 * 10 + 4 * 1000 + 7 * 100000
    );
    // A struct pattern's braces in a link are the pattern's, not the block.
    let value = run(r#"
        enum Preview { Loading, Ready { thumbnail: Option<i64>, size: i64 } }
        fn card(preview: &Preview) -> i64 {
            let shown = if let Preview::Ready { thumbnail, .. } = &preview
                && let Some(t) = thumbnail
            {
                *t
            } else {
                -1
            };
            shown
        }
        pub fn run() -> i64 {
            card(&Preview::Ready { thumbnail: Some(7), size: 2 }) * 100
                + card(&Preview::Ready { thumbnail: None, size: 2 }) * 10
                + card(&Preview::Loading)
        }
        run()
    "#);
    assert_eq!(value, 700 - 10 - 1);
    let error = rejected("pub fn run() -> i64 { let a = Some(1); if let Some(x) = a && x > 0 || true { 1 } else { 0 } } run()");
    assert!(error.contains("||"), "{error}");
}

#[test]
fn language_get_mut_and_iter_mut_find_lend_an_element() {
    let value = run(r#"
        struct D { id: i64, n: i64 }
        impl D { fn bump(&mut self) { self.n += 1; } }
        struct E { ds: Vec<D> }
        impl E {
            fn start(&mut self, index: usize) -> i64 {
                let Some(d) = self.ds.get_mut(index) else { return -1; };
                d.bump();
                d.n
            }
            fn set(&mut self, id: i64, n: i64) {
                if let Some(d) = self.ds.iter_mut().find(|d| d.id == id) { d.n = n; }
            }
        }
        pub fn run() -> i64 {
            let mut e = E { ds: vec![D { id: 7, n: 0 }, D { id: 9, n: 0 }] };
            let started = e.start(1);
            let missing = e.start(5);
            e.set(7, 40);
            e.set(3, 99);
            let mut v = vec![1, 2, 3];
            if let Some(x) = v.get_mut(2) { *x *= 10; }
            *v.get_mut(0).unwrap() += 4;
            match v.iter_mut().find(|x| **x == 2) { Some(x) => *x = 20, None => {} }
            let mut i = 0;
            while let Some(x) = v.get_mut(i) { *x += 1; i += 1; }
            e.ds[0].n * 1000000 + e.ds[1].n * 100000 + started * 10000 + missing
                + v[0] * 1000 + v[1] * 10 + v[2] - 31
        }
        run()
    "#);
    assert_eq!(
        value,
        40 * 1000000 + 100000 + 10000 - 1 + 6 * 1000 + 21 * 10 + 31 - 31
    );
}

#[test]
fn language_iter_mut_held_in_a_local_steps_with_next() {
    // `let mut it = v.iter_mut();` lends each element in turn to `next()`.
    let value = run_string(
        r#"
        struct P { n: i64 }
        struct Q { ps: Vec<P> }
        impl Q {
            fn first_two(&mut self) {
                let mut it = self.ps.iter_mut();
                if let Some(p) = it.next() { p.n += 100; }
                if let Some(p) = it.next() { p.n += 200; }
            }
        }
        pub fn run() -> String {
            let mut v = vec![1, 2, 3];
            let mut it = v.iter_mut();
            while let Some(x) = it.next() { *x *= 10; }
            let mut w = vec![String::from("a"), String::from("b")];
            let mut words = w.iter_mut();
            let first = words.next().unwrap();
            first.push('!');
            let past = match words.next() { Some(s) => { s.push('?'); words.next().is_none() } None => false };
            let mut q = Q { ps: vec![P { n: 1 }, P { n: 2 }, P { n: 3 }] };
            q.first_two();
            format!("{:?} {:?} {} {} {} {}", v, w, past, q.ps[0].n, q.ps[1].n, q.ps[2].n)
        }
        run()
    "#,
    );
    assert_eq!(value, "[10, 20, 30] [\"a!\", \"b?\"] true 101 202 3");
    // `next()` changes the iterator, which must be `mut`, as rustc says.
    let error = rejected(
        "pub fn run() -> i64 { let mut v = vec![1]; let it = v.iter_mut(); if let Some(x) = it.next() { *x = 2; } v[0] } run()",
    );
    assert!(
        error.contains("cannot borrow `it` as mutable, as it is not declared as mutable"),
        "{error}"
    );
}

#[test]
fn language_euclidean_division_of_floats_and_integers() {
    let value = Compiler::new(&Engine::new())
        .eval::<f64>(
            r#"
            pub fn run() -> f64 {
                let a: f32 = -7.5;
                let b: f64 = 7.5;
                let i: i64 = -7;
                a.rem_euclid(2.0) as f64 * 1000.0 + a.div_euclid(2.0) as f64 * 100.0
                    + b.rem_euclid(-2.0) * 10.0 + b.div_euclid(-2.0)
                    + (i.rem_euclid(3) * 10000 + i.div_euclid(3) * 100000) as f64
                    + f64::rem_euclid(b, 2.0) * 1000000.0
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    let (a, b, i) = (-7.5_f32, 7.5_f64, -7_i64);
    let expected = f64::from(a.rem_euclid(2.0)) * 1000.0
        + f64::from(a.div_euclid(2.0)) * 100.0
        + b.rem_euclid(-2.0) * 10.0
        + b.div_euclid(-2.0)
        + (i.rem_euclid(3) * 10000 + i.div_euclid(3) * 100000) as f64
        + f64::rem_euclid(b, 2.0) * 1000000.0;
    assert_eq!(value, expected);
}

#[test]
fn language_a_call_of_no_function_names_it() {
    let error = rejected("fn f() -> i64 { centre(1) } pub fn run() -> i64 { f() } run()");
    assert!(
        error.contains("cannot find function `centre` in this scope"),
        "{error}"
    );
}

#[test]
fn language_precise_capture_bounds_and_async_functions() {
    let value = run(r#"
        fn nums(limit: i64) -> impl Iterator<Item = i64> + use<> { (1..limit).map(|n| n * 2) }
        pub fn run() -> i64 { nums(4).sum::<i64>() }
        run()
    "#);
    assert_eq!(value, 12);
    for source in [
        "async fn go() -> i64 { 1 } pub fn run() -> i64 { 0 } run()",
        "struct S; impl S { async fn go(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    ] {
        // A program without the core's future has no future to give.
        rejected(source);
    }
}

#[test]
fn language_restricted_item_visibility() {
    let value = run(r#"
        pub(crate) struct Point { pub(crate) x: i64, pub(self) y: i64 }
        pub(crate) fn sum(p: &Point) -> i64 { p.x + p.y }
        pub(in crate) fn twice(n: i64) -> i64 { n * 2 }
        pub(self) fn one() -> i64 { 1 }
        pub fn run() -> i64 { twice(sum(&Point { x: 2, y: 3 })) + one() }
        run()
    "#);
    assert_eq!(value, 11);
}

#[test]
fn language_fieldless_enum_casts() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        enum Level { Low, Mid = 10, High, Negative = -3, After }
        pub fn run() -> i64 {
            let high = Level::High;
            (Level::Low as i64) + (Level::Mid as i32) as i64 * 100 + high as i64 * 10000
                + (Level::Negative as i64) * 1000000 + (Level::After as u8) as i64 * 100000000
        }
        run()
    "#);
    assert_eq!(
        value,
        (10 * 100) + 11 * 10000 + -3 * 1000000 + 254 * 100000000
    );
    rejected("enum E { A(i64) } pub fn run() -> i64 { E::A(1) as i64 } run()");
}

#[test]
fn language_fn_pointer_casts_and_trait_function_values() {
    let value = run(r#"
        struct Item(String);
        impl From<&str> for Item { fn from(s: &str) -> Self { Item(s.to_string()) } }
        fn double(x: i64) -> i64 { x * 2 }
        pub fn run() -> i64 {
            let f = double as fn(i64) -> i64;
            let g: fn(i64) -> i64 = From::from;
            let items: Vec<Item> = ["a", "bb"].into_iter().map(From::from).collect();
            let s: Vec<String> = vec![1, 2].iter().map(ToString::to_string).collect();
            let t: Vec<String> = ["a", "b"].into_iter().map(Into::into).collect();
            f(4) + g(3) + items[1].0.len() as i64 + s.len() as i64 + t.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 17);
}

/// A method or function path is a function value wherever Rust takes one,
/// a `&mut self` method and a `&mut` parameter among them, and a path call
/// `Type::method(&mut x, ..)` changes `x` (T218).
#[test]
fn language_method_paths_are_function_values() {
    let value = run(r#"
        #[derive(Default)]
        struct Counter { value: i64 }
        #[derive(Clone, Copy)]
        enum Message { Increment, Decrement }
        trait Grow { fn grow(&mut self, by: i64); fn size(&self) -> i64; }
        impl Counter {
            fn update(&mut self, message: Message) {
                match message {
                    Message::Increment => self.value += 1,
                    Message::Decrement => self.value -= 1,
                }
            }
            fn view(&self) -> i64 { self.value }
            fn tagged<T: std::fmt::Display>(&self, tag: T) -> String { format!("{tag}{}", self.value) }
            fn add_five(&mut self) { self.value += 5; }
        }
        impl Grow for Counter {
            fn grow(&mut self, by: i64) { self.value += by; }
            fn size(&self) -> i64 { self.value }
        }
        fn bump(counter: &mut Counter, by: i64) { counter.value += by; }
        fn drive<U: Fn(&mut Counter, Message), V: Fn(&Counter) -> i64>(update: U, view: V) -> i64 {
            let mut counter = Counter::default();
            update(&mut counter, Message::Increment);
            update(&mut counter, Message::Increment);
            update(&mut counter, Message::Decrement);
            view(&counter)
        }
        pub fn run() -> i64 {
            let driven = drive(Counter::update, Counter::view);
            let mut counter = Counter::default();
            let update = Counter::update;
            update(&mut counter, Message::Increment);
            let pointer: fn(&mut Counter, Message) = Counter::update;
            pointer(&mut counter, Message::Increment);
            let add: fn(&mut Counter, i64) = bump;
            add(&mut counter, 10);
            Counter::add_five(&mut counter);
            Grow::grow(&mut counter, 100);
            let grow = <Counter as Grow>::grow;
            grow(&mut counter, 1000);
            let tagged = Counter::tagged::<&str>;
            let tag = tagged(&counter, "n").len() as i64;
            let mut counters = vec![Counter::default(), Counter::default()];
            counters.iter_mut().for_each(Counter::add_five);
            Counter::update(&mut counters[1], Message::Increment);
            let sizes: i64 = counters.iter().map(Grow::size).sum();
            driven * 10000 + Counter::view(&counter) + tag * 100000 + sizes * 1000000
        }
        run()
    "#);
    assert_eq!(value, 11 * 1_000_000 + 5 * 100_000 + 10_000 + 1117);
}

#[test]
fn language_std_glob_imports_bind_the_module_names() {
    let value = run(r#"
        use std::collections::{self, *};
        use std::cmp::{self, *};
        pub fn run() -> i64 {
            let mut set: HashSet<i64> = HashSet::new();
            set.insert(3);
            let mut map = BTreeMap::new();
            map.insert(1, 2);
            let order = if max(1, 2) == 2 { Ordering::Less } else { Ordering::Greater };
            let less = if order == Ordering::Less { 10 } else { 0 };
            set.len() as i64 + map[&1] + less + cmp::min(4, 5) + min(0, 1)
        }
        run()
    "#);
    assert_eq!(value, 17);
}

#[test]
fn language_registered_rust_functions_are_typed() {
    let mut engine = Engine::new();
    engine.register_fn("double", |n: i64| n * 2);
    engine.register_fn("shout", |s: &str| s.to_uppercase());
    engine.register_fn("half", |x: f64| x / 2.0);
    let value = Compiler::new(&engine)
        .eval::<i64>(
            r#"
            pub fn run() -> i64 {
                let n: i64 = double(20);
                let s: String = shout("hi");
                let h: f64 = half(5.0);
                n + s.len() as i64 + h as i64
            }
            run()
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(value, 44);
}

#[test]
fn language_type_aliases() {
    let value = run(r#"
        use std::collections::HashMap;
        type Pair = (i64, i64);
        type Grid<T> = Vec<Vec<T>>;
        type Totals = HashMap<String, Total>;
        type Total = i64;
        type Res<T> = Result<T, String>;
        type At = Point;
        struct Point { x: i64, y: i64 }
        fn sum(pair: Pair) -> Total { pair.0 + pair.1 }
        fn corner(grid: &Grid<i64>) -> i64 { grid[0][0] }
        fn half(n: i64) -> Res<i64> { if n % 2 == 0 { Ok(n / 2) } else { Err("odd".to_string()) } }
        pub fn run() -> i64 {
            let pair: Pair = (2, 3);
            let mut totals: Totals = HashMap::new();
            totals.insert("a".to_string(), sum(pair));
            let grid: Grid<i64> = vec![vec![10]];
            let at: At = At { x: 100, y: 0 };
            totals["a"] + corner(&grid) + half(8).unwrap() + at.x + at.y
        }
        run()
    "#);
    assert_eq!(value, 5 + 10 + 4 + 100);
    rejected("type Pair = (i64, i64); pub fn run() -> i64 { let p: Pair = (1, true); p.0 } run()");
    rejected("type Grid<T> = Vec<T>; pub fn run() -> i64 { let g: Grid = vec![1]; g[0] } run()");
}

#[test]
fn language_field_and_variant_attributes_are_inert() {
    // Documentation and lint attributes mean nothing to Rawr, as rustc
    // leaves them inert. `#[cfg(..)]` still leaves a field out.
    let value = run(r#"
        #[derive(Debug, Clone, Default)]
        struct Task {
            #[doc = "The task's id."]
            id: i64,
            #[deprecated]
            #[allow(dead_code)]
            pub weight: i64,
            #[cfg(test)]
            missing: String,
        }
        struct Pair(#[allow(unused)] i64, i64);
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        enum Filter {
            #[doc(alias = "all")]
            #[default]
            All,
            Done { #[allow(unused)] count: i64 },
        }
        pub fn run() -> i64 {
            let task = Task { id: 1, weight: 20 };
            let pair = Pair(300, 4000);
            let done = match (Filter::Done { count: 50000 }) { Filter::Done { count } => count, Filter::All => 0 };
            let all = if Filter::default() == Filter::All { 600000 } else { 0 };
            task.id + task.weight + pair.0 + pair.1 + done + all
        }
        run()
    "#);
    assert_eq!(value, 654321);
}

#[test]
fn language_use_with_a_leading_path_separator() {
    let value = run(r#"
        use ::std::cmp::Ordering;
        use ::std::time::{Duration};
        pub fn run() -> i64 {
            let a = match 1.cmp(&2) { Ordering::Less => 1, _ => 0 };
            a + Duration::from_millis(20).as_millis() as i64
        }
        run()
    "#);
    assert_eq!(value, 21);
}

#[test]
fn language_paths_with_a_leading_path_separator() {
    let value = run(r#"
        use ::std::cmp::max as larger;
        fn wait(ms: u64) -> Option<::std::time::Duration> {
            Some(::std::time::Duration::from_millis(ms))
        }
        pub fn run() -> i64 {
            let a = ::std::cmp::max(1, 2);
            let b: Vec<::std::collections::HashMap<i64, i64>> =
                vec![::std::collections::HashMap::new()];
            larger(a, 0) + wait(30).unwrap().as_millis() as i64 + b.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 33);
    // A leading `::` names an outside crate, never a function or local.
    let error = rejected("fn seven() -> i64 { 7 } pub fn run() -> i64 { ::seven::f() } run()");
    assert!(error.contains("names an outside crate"), "{error}");
    let error = rejected("pub fn run() -> i64 { let n = 1; ::n::f() } run()");
    assert!(error.contains("names an outside crate"), "{error}");
    let error = rejected("struct Seven; pub fn run(x: ::Seven::Inner) -> i64 { 7 } 0");
    assert!(error.contains("names an outside crate"), "{error}");
}

/// A pattern's path may start with `::`, which names an outside crate, as
/// a macro's `$crate` writes core's.
#[test]
fn language_a_pattern_path_with_a_leading_path_separator() {
    let value = run(r#"
        pub fn run() -> i64 {
            match 1.cmp(&2) {
                ::std::cmp::Ordering::Less => 4,
                ::std::cmp::Ordering::Equal | ::std::cmp::Ordering::Greater => 0,
            }
        }
        run()
    "#);
    assert_eq!(value, 4);
}

/// A type alias named through its module, a file's or a block's, is its
/// target where a type goes.
#[test]
fn language_a_type_alias_named_through_its_module() {
    let value = run(r#"
        mod units {
            pub type Count = i64;
        }
        pub fn run() -> i64 {
            let n: units::Count = 3;
            let m = {
                mod inner {
                    pub(super) type Mask = u8;
                }
                let mask: inner::Mask = 4;
                mask as i64
            };
            n + m
        }
        run()
    "#);
    assert_eq!(value, 7);
}

/// A generic type named through two modules takes its arguments wherever
/// a type follows a pattern: a `let` with or without a value, a closure's
/// parameter, a type's argument; `let _: T;` binds nothing (#2333).
#[test]
fn language_a_generic_type_through_modules_after_a_pattern() {
    let value = run(r#"
        mod m {
            pub mod q {
                pub struct S<T>(pub T);
            }
            pub struct E<T>(pub T);
        }
        pub fn run() -> i64 {
            let _: i64;
            let _: m::E<i64>;
            let _: m::q::S<i64>;
            let late: m::q::S<i64>;
            late = m::q::S(5);
            let f = |s: m::q::S<i64>| s.0;
            let v: Vec<m::q::S<m::E<i64>>> = vec![m::q::S(m::E(3))];
            let (a, _): (i64, m::q::S<i64>) = (4, m::q::S(0));
            late.0 + f(m::q::S(1)) + v[0].0 .0 + a
        }
        run()
    "#);
    assert_eq!(value, 13);
}

#[test]
fn language_builtin_default_calls() {
    let value = run(r#"
        pub fn run() -> i64 {
            let mut text = String::default();
            text.push_str("abc");
            let n = u32::default() + 4;
            let on = if bool::default() { 0 } else { 50 };
            let x = f32::default();
            text.len() as i64 + n as i64 + on + x as i64
        }
        run()
    "#);
    assert_eq!(value, 57);
}

/// `<T as Default>::default` named as a value is the closure that calls
/// it, at `T`.
#[test]
fn language_a_qualified_default_named_as_a_value() {
    let value = run(r#"
        #[derive(Default)]
        struct Count { n: i64 }
        fn boot<T>(make: impl Fn() -> T) -> T { make() }
        pub fn run() -> i64 {
            let n = boot(<i64 as Default>::default) + 4;
            let made = <Count as Default>::default;
            let text = boot(<String as Default>::default);
            n + made().n + text.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 4);
}

/// `<T as Trait>::f` named as a value, of a program trait's function
/// without `self`, is the closure that calls it at `T`, with its inputs.
#[test]
fn language_a_qualified_trait_function_without_self_named_as_a_value() {
    let value = run(r#"
        trait Make { fn make() -> Self; fn scaled(by: i64) -> Self; }
        impl Make for i64 {
            fn make() -> Self { 7 }
            fn scaled(by: i64) -> Self { 10 * by }
        }
        fn boot<T>(make: impl Fn() -> T) -> T { make() }
        pub fn run() -> i64 {
            let scaled = <i64 as Make>::scaled;
            boot(<i64 as Make>::make) + scaled(3)
        }
        run()
    "#);
    assert_eq!(value, 37);
}

#[test]
fn language_block_like_statement_as_a_method_receiver() {
    let value = run_string(
        r#"
        use std::fmt;
        enum Plan { Basic, Pro }
        impl fmt::Display for Plan {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    Plan::Basic => "Basic",
                    Plan::Pro => "Pro",
                }
                .fmt(f)
            }
        }
        enum Color { Red, Blue }
        impl fmt::Display for Color {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(match self {
                    Color::Red => "red",
                    Color::Blue => "blue",
                })
            }
        }
        struct Name(String);
        impl fmt::Debug for Name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
        fn size(plan: Plan) -> usize {
            if true { plan.to_string() } else { String::new() }.len()
        }
        pub fn run() -> String {
            format!("{} {} {} {:?} {}{}", Plan::Basic, Plan::Pro, size(Plan::Pro), Name("a".into()), Color::Red, Color::Blue)
        }
        run()
    "#,
    );
    assert_eq!(value, "Basic Pro 3 \"a\" redblue");
}

#[test]
fn language_boxed_closure_field_as_a_function_value() {
    let value = run(r#"
        struct Input { on_change: Box<dyn Fn(Option<i64>) -> i64> }
        impl Input {
            fn parse(&self, text: &str) -> Option<i64> {
                text.parse().ok().map(Some).map(self.on_change.as_ref())
            }
        }
        pub fn run() -> i64 {
            let input = Input { on_change: Box::new(|value: Option<i64>| value.unwrap_or(0) * 2) };
            let f: &dyn Fn(Option<i64>) -> i64 = input.on_change.as_ref();
            input.parse("21").unwrap() + f(Some(100))
        }
        run()
    "#);
    assert_eq!(value, 242);
}

#[test]
fn language_closure_parameter_typed_by_a_later_call() {
    let value = run_string(
        r#"
        fn scaled(value: f32, by: f32) -> f32 { value * by }
        fn count(n: u64) -> u64 { n + 1 }
        pub fn run() -> String {
            let label = |name, value, n| {
                let text = format!("{name}: {:.2} {} {:?}", value, n, value);
                scaled(value, 2.0);
                count(n);
                text
            };
            let name: &str = "size";
            label(name, 1.5, 7)
        }
        run()
    "#,
    );
    assert_eq!(value, "size: 1.50 7 1.5");
    let value = run_string(
        r#"
        pub fn run() -> String {
            let show = |v| format!("<{}>", v);
            show(5u8)
        }
        run()
    "#,
    );
    assert_eq!(value, "<5>");
    rejected("pub fn run() -> i64 { let show = |v| format!(\"{}\", v); 0 } run()");
}

#[test]
fn language_closure_mutates_through_self() {
    let value = run(r#"
        struct Grid { level: i64 }
        impl Grid {
            fn topple(&mut self) -> bool { self.level -= 1; self.level > 0 }
        }
        struct App { grid: Grid, speed: i64, ticks: i64 }
        impl App {
            fn tick(&mut self) -> Option<i64> {
                let topples = (0..self.speed).find(|_| !self.grid.topple());
                (0..2).for_each(|_| self.ticks += 1);
                topples
            }
            fn count(&mut self) -> i64 {
                (0..3).filter(|_| { self.ticks += 10; true }).count() as i64
            }
        }
        pub fn run() -> i64 {
            let mut app = App { grid: Grid { level: 3 }, speed: 10, ticks: 0 };
            let found = app.tick().unwrap();
            let counted = app.count();
            found * 1000 + app.grid.level * 100 + app.ticks + counted * 10000
        }
        run()
    "#);
    assert_eq!(value, 30000 + 2000 + 32);
}

#[test]
fn language_items_declared_in_a_function_body() {
    let value = run_string(
        r#"
        use std::fmt;
        fn square(size: i64) -> String {
            #[derive(Debug, Clone, Copy)]
            struct Square { size: i64 }

            impl Square {
                fn area(&self) -> i64 { self.size * self.size }
            }

            impl fmt::Display for Square {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    write!(f, "square {}", self.area())
                }
            }

            enum Shade { Light, Dark }

            let shade = if size > 2 { Shade::Dark } else { Shade::Light };
            let name = match shade { Shade::Light => "light", Shade::Dark => "dark" };
            format!("{} {}", Square { size }, name)
        }
        pub fn run() -> String {
            square(3)
        }
        run()
    "#,
    );
    assert_eq!(value, "square 9 dark");
}

#[test]
fn language_matches_inside_an_if_inside_some() {
    let value = run(r#"
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Message { Next, Previous }
        fn pick(message: Message) -> Option<i64> {
            let mut turns = 0;
            while matches!(message, Message::Next) && turns < 3 { turns += 1; }
            Some(if matches!(message, Message::Next) { 1 } else { 2 } + turns * 100)
        }
        pub fn run() -> i64 {
            pick(Message::Next).unwrap() * 10 + pick(Message::Previous).unwrap()
        }
        run()
    "#);
    assert_eq!(value, 3012);
}

#[test]
fn language_derives_over_function_pointer_fields() {
    let value = run(r#"
        fn seven() -> i64 { 7 }
        #[derive(Debug, Clone, Copy, Eq)]
        struct Example { title: &'static str, view: fn() -> i64 }
        impl PartialEq for Example {
            fn eq(&self, other: &Self) -> bool { self.title == other.title }
        }
        #[derive(Debug)]
        struct Layout { example: Example }
        pub fn run() -> i64 {
            let example = Example { title: "a", view: seven };
            let copied = example;
            let layout = Layout { example };
            let _ = copied.title;
            let text = format!("{:?}", layout);
            let same = if layout.example == layout.example { 100 } else { 0 };
            (layout.example.view)() + same + if text.starts_with("Layout") { 1000 } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 1107);
    rejected("#[derive(Clone, Copy)] struct S { s: String } pub fn run() -> i64 { 0 } run()");
}

#[test]
fn language_builtin_to_string_as_a_value_takes_a_reference() {
    let value = run_string(
        r#"
        pub fn run() -> String {
            let value: Option<i32> = Some(42);
            let shown = value.as_ref().map(i32::to_string).unwrap_or_default();
            let all: Vec<String> = vec![1i64, 2].iter().map(i64::to_string).collect();
            format!("{shown} {}", all.join(","))
        }
        run()
    "#,
    );
    assert_eq!(value, "42 1,2");
}

#[test]
fn language_eq_and_ne_methods_on_builtins() {
    let value = run(r#"
        struct Item { name: String, size: i64 }
        impl PartialEq for Item {
            fn eq(&self, other: &Self) -> bool { self.name.eq(&other.name) }
        }
        pub fn run() -> i64 {
            let a = Item { name: "a".to_string(), size: 1 };
            let b = Item { name: "a".to_string(), size: 2 };
            let same = if a == b { 1 } else { 0 };
            let ne = if a.size.ne(&b.size) { 10 } else { 0 };
            let eq = if 'x'.eq(&'x') { 100 } else { 0 };
            same + ne + eq
        }
        run()
    "#);
    assert_eq!(value, 111);
}

#[test]
fn language_cfg_on_statements_and_cfg_macro() {
    let value = run(r#"
        pub fn run() -> i64 {
            let mut n = 0;
            #[cfg(target_arch = "wasm32")]
            {
                n += 100;
            }
            #[cfg(not(target_arch = "wasm32"))]
            n += 1;
            #[cfg(all(unix, not(windows)))]
            n += 10;
            #[cfg(feature = "anything")]
            if n > 0 { n += 1000; }
            if cfg!(target_arch = "wasm32") { n += 10000; }
            if cfg!(any(unix, windows)) { n += 20; }
            n
        }
        run()
    "#);
    assert_eq!(value, 31);
}

#[test]
fn language_cfg_on_fields_arms_elements_and_statements_follows_rustc() {
    // `rustc --print cfg` decides, as for `cargo run` on this host.
    let source = r#"
        struct Point {
            x: i64,
            #[cfg(target_os = "OS")]
            y: i64,
            #[cfg(not(target_os = "OS"))]
            z: i64,
        }
        fn one(value: i64) -> i64 { value }
        pub fn run() -> i64 {
            let p = Point {
                x: 1,
                #[cfg(target_os = "OS")]
                y: 10,
                #[cfg(not(target_os = "OS"))]
                z: 5,
            };
            let array = [
                100,
                #[cfg(target_os = "OS")] 200,
                #[cfg(target_os = "nowhere")] 7,
                #[cfg_attr(target_os = "OS", cfg(target_os = "nowhere"))] 9,
            ];
            let tuple = (#[cfg(target_os = "nowhere")] 7, 1000, #[cfg(target_os = "OS")] 2000);
            let arm = match p.x {
                #[cfg(target_os = "nowhere")]
                1 => 7,
                #[cfg(target_os = "OS")]
                1 => { 10000 }
                _ => 0,
            };
            let mut n = p.x + p.y + array[0] + array[1] + array.len() as i64
                + tuple.0 + tuple.1 + arm
                + one(#[cfg(target_os = "nowhere")] 7, 20000);
            #[cfg(target_os = "OS")]
            n += 100000;
            #[cfg(target_os = "nowhere")]
            n += 7;
            if cfg!(target_os = "OS") { n += 1000000; }
            if cfg!(unix) { n += 10000000; }
            n
        }
        run()
    "#
    .replace("\"OS\"", &format!("{:?}", std::env::consts::OS));
    let unix = if cfg!(unix) { 10_000_000 } else { 0 };
    let fields = 1 + 10;
    let elements = 100 + 200 + 2 + 1000 + 2000;
    assert_eq!(
        run(&source),
        fields + elements + 10_000 + 20_000 + 100_000 + 1_000_000 + unix
    );
}

#[test]
fn language_block_before_a_left_out_tail_is_the_tail() {
    // iced's pokedex's `fetch_image` (#1684): rustc removes the `cfg`'d-out
    // tail, so the block before it is the body's tail.
    let value = run(r#"
        fn fetch(n: i64) -> Result<i64, String> {
            #[cfg(not(target_os = "nowhere"))]
            {
                let doubled = n * 2;
                Ok(doubled)
            }
            #[cfg(target_os = "nowhere")]
            Ok(n)
        }
        pub fn run() -> i64 {
            let inner = {
                #[cfg(not(target_os = "nowhere"))]
                if true { 30 } else { 0 }
                #[cfg(target_os = "nowhere")]
                let _ = 1;
                #[cfg(target_os = "nowhere")]
                7
            };
            fetch(6).unwrap() + inner
        }
        run()
    "#);
    assert_eq!(value, 42);
}

#[test]
fn language_phantom_data_is_a_field_of_no_value() {
    let value = run(r#"
        use std::marker::PhantomData;
        #[derive(Default, Clone, Copy)]
        struct Picker<C> { space: PhantomData<C> }
        #[derive(Clone, Copy)]
        struct Rgb;
        pub fn run() -> i64 {
            let a: Picker<Rgb> = Picker::default();
            let b: Picker<Rgb> = Picker { space: PhantomData };
            let c: std::marker::PhantomData<i64> = PhantomData;
            let _ = (a, b.space, c);
            7
        }
        run()
    "#);
    assert_eq!(value, 7);
}

#[test]
fn language_a_map_entry_held_in_a_local_writes_the_map() {
    let value = run(r#"
        use std::collections::HashMap;
        struct Grid { sand: HashMap<i64, u32> }
        impl Grid {
            fn add(&mut self, cell: i64, amount: u32) {
                let grains = self.sand.entry(cell).or_default();
                *grains += amount;
            }
            fn topple(&mut self, cell: i64) -> u32 {
                let grains = self.sand.entry(cell).or_default();
                let amount = *grains / 4;
                *grains %= 4;
                amount
            }
        }
        pub fn run() -> i64 {
            let mut grid = Grid { sand: HashMap::new() };
            grid.add(1, 9);
            grid.add(1, 2);
            let moved = grid.topple(1);
            let mut local: HashMap<i64, i64> = HashMap::new();
            let slot = local.entry(5).or_insert(10);
            *slot += 1;
            (grid.sand[&1] as i64) * 1000 + (moved as i64) * 100 + local[&5]
        }
        run()
    "#);
    assert_eq!(value, 3211);
}

#[test]
fn language_ref_cell_borrows_and_changes_through_a_shared_reference() {
    let value = run(r#"
        use std::cell::RefCell;
        struct Counter { hits: RefCell<Vec<i64>> }
        impl Counter {
            fn hit(&self, n: i64) {
                let mut hits = self.hits.borrow_mut();
                hits.push(n);
                if hits.len() > 2 {
                    hits.remove(0);
                }
            }
            fn total(&self) -> i64 {
                self.hits.borrow().iter().sum()
            }
        }
        pub fn run() -> i64 {
            let counter = Counter { hits: RefCell::new(Vec::new()) };
            counter.hit(1);
            counter.hit(20);
            counter.hit(300);
            counter.hits.borrow_mut().push(4000);
            let cell = RefCell::new(5);
            *cell.borrow_mut() += 1;
            let old = cell.replace(7);
            counter.total() * 100 + old * 10 + cell.into_inner()
        }
        run()
    "#);
    assert_eq!(value, 432000 + 60 + 7);
}

#[test]
fn language_ref_cell_panics_on_a_conflicting_borrow() {
    let error = Compiler::new(&Engine::new())
        .eval::<i64>(
            r#"
            use std::cell::RefCell;
            pub fn run() -> i64 {
                let cell = RefCell::new(1);
                let first = cell.borrow_mut();
                let second = cell.borrow();
                *second
            }
            run()
        "#,
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("already mutably borrowed"), "{error}");
    // A borrow ends with its block, as Rust's does.
    let value = run(r#"
        use std::cell::RefCell;
        pub fn run() -> i64 {
            let cell = RefCell::new(1);
            {
                let mut first = cell.borrow_mut();
                *first += 1;
            }
            let second = cell.borrow();
            *second
        }
        run()
    "#);
    assert_eq!(value, 2);
}

/// rustc evaluates an assignment's value before its place: the shared
/// borrow the value takes ends before `borrow_mut` lends the place, as
/// ferris's `*rotation.radians_mut() = rotation.radians() + ..` (#1945).
#[test]
fn language_an_assignment_evaluates_its_value_before_its_place() {
    let value = run(r#"
        use std::cell::RefCell;
        pub fn run() -> i64 {
            let cell = RefCell::new(5);
            *cell.borrow_mut() = { let old = *cell.borrow(); old * 2 + 1 };
            let pair = RefCell::new((1, 2));
            pair.borrow_mut().0 = { let old = pair.borrow().1; old + 10 };
            *cell.borrow() * 100 + pair.borrow().0
        }
        run()
    "#);
    assert_eq!(value, 1112);
}

#[test]
fn language_one_variant_enum_let_is_irrefutable() {
    let value = run(r#"
        enum Wrapper { W(i64) }
        enum Named { N { a: i64, b: i64 } }
        pub fn run() -> i64 {
            let w = Wrapper::W(5);
            let Wrapper::W(x) = w;
            let Named::N { a, b } = Named::N { a: 10, b: 100 };
            let (Wrapper::W(y), z) = (Wrapper::W(1000), 10000);
            x + a + b + y + z
        }
        run()
    "#);
    assert_eq!(value, 11115);
    let error =
        rejected("enum Two { A(i64), B } pub fn run() -> i64 { let Two::A(x) = Two::B; x } run()");
    assert!(error.contains("refutable pattern"), "{error}");
}

#[derive(Clone)]
struct UiTask;

/// An iced-shaped `Task<M>` with `none`, `done` and `map`.
fn task_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<UiTask>("Task", &["Message"], &[]).unwrap();
    let message = || type_ref::Type::parameter("Message").unwrap();
    let task = |ty| type_ref::Type::applied("Task", [ty]).unwrap();
    let mut none = signature::Builder::new();
    none.type_parameter("Message", &[]).unwrap();
    none.output(task(message()));
    builder
        .item(item::Definition::associated_function("Task::none", none.finish()).unwrap())
        .unwrap();
    let mut done = signature::Builder::new();
    done.type_parameter("Message", &[]).unwrap();
    done.parameter(message()).output(task(message()));
    builder
        .item(item::Definition::associated_function("Task::done", done.finish()).unwrap())
        .unwrap();
    let mut map = signature::Builder::new();
    map.type_parameter("Message", &[]).unwrap();
    map.type_parameter("Parent", &[]).unwrap();
    let parent = || type_ref::Type::parameter("Parent").unwrap();
    map.parameter(type_ref::Type::callable(message(), parent()))
        .output(task(parent()));
    builder
        .item(
            item::Definition::method(
                "Task::map",
                rawr_runtime::receiver::Mode::Owned,
                map.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    builder.finish().unwrap()
}

#[test]
fn language_variant_constructor_keeps_its_payload_type_as_a_host_callable() {
    let mut engine = Engine::new();
    engine.register_host_facade(task_facade()).unwrap();
    Compiler::new(&engine)
        .compile_executable(
            r#"
use ui::Task;
#[derive(Debug, Clone)]
enum Message { Number(u32), Byte(u8), Pair(u32, bool) }
fn count() -> Task<u32> { Task::done(7) }
pub fn numbers() -> Task<Message> { count().map(Message::Number) }
pub fn bytes() -> Task<Message> { Task::done(7u8).map(Message::Byte) }
pub fn none() -> Task<Message> { Task::<Message>::none() }
pub fn discarded() -> i64 { let _ = Task::<Message>::none(); 1 }
pub fn unit() -> Task<Message> { let none = Task::<()>::none(); none.map(|_| Message::Byte(1)) }
"#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
}

/// A host function's turbofish is its own, not the call's in its argument:
/// `kept::<i64>(four())` gives `four` no type arguments.
#[test]
fn language_a_host_calls_turbofish_is_not_its_arguments_calls() {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
    let mut kept = signature::Builder::new();
    kept.type_parameter("T", &[]).unwrap();
    kept.parameter(type_ref::Type::parameter("T").unwrap())
        .output(type_ref::Type::parameter("T").unwrap());
    builder
        .item(item::Definition::function("kept", kept.finish()).unwrap())
        .unwrap();
    let mut four = signature::Builder::new();
    four.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(item::Definition::function("four", four.finish()).unwrap())
        .unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(builder.finish().unwrap())
        .unwrap();
    Compiler::new(&engine)
        .compile_executable("pub fn run() -> i64 { ui::kept::<i64>(ui::four()) }")
        .unwrap_or_else(|error| panic!("{error}"));
}

/// The message and the line and column of the error compiling `source`.
fn rejected_at(source: &str) -> (String, Option<usize>, Option<usize>) {
    let error = Compiler::new(&Engine::new())
        .compile(source)
        .expect_err("Rust rejects this program");
    let position = error.position();
    (
        error.kind().to_string(),
        position.line(),
        position.position(),
    )
}

#[test]
fn language_unknown_call_is_an_error_at_its_name() {
    let (error, line, column) = rejected_at("pub fn run() -> i64 { nonexistent(1) }");
    assert!(
        error.contains("cannot find function `nonexistent` in this scope"),
        "{error}"
    );
    assert_eq!((line, column), (Some(1), Some(23)), "{error}");
}

#[test]
fn language_unknown_call_bound_to_a_local_is_an_error_at_its_name() {
    let (error, line, column) =
        rejected_at("fn main() {\n    let x = nonexistent(1);\n    println!(\"{x}\");\n}");
    assert!(
        error.contains("cannot find function `nonexistent` in this scope"),
        "{error}"
    );
    assert!(!error.contains("dynamic"), "{error}");
    assert_eq!((line, column), (Some(2), Some(13)), "{error}");
}

#[test]
fn language_method_on_an_unknown_call_is_an_error_at_its_name() {
    let (error, line, column) =
        rejected_at("pub fn run() -> i64 { nonexistent_widget(1).scale(2.0); 0 }");
    assert!(
        error.contains("cannot find function `nonexistent_widget` in this scope"),
        "{error}"
    );
    assert!(!error.contains("non-nominal"), "{error}");
    assert_eq!((line, column), (Some(1), Some(23)), "{error}");
}

#[test]
fn language_unknown_variable_is_an_error_at_its_name() {
    let (error, line, column) = rejected_at("pub fn run() -> i64 { let y = missing + 1; y }");
    assert!(
        error.contains("cannot find value `missing` in this scope"),
        "{error}"
    );
    assert_eq!((line, column), (Some(1), Some(31)), "{error}");
}

#[test]
fn language_untyped_parameter_is_rustcs_parse_error() {
    let error = Compiler::new(&Engine::new())
        .compile("fn sink(value) {}")
        .expect_err("a parameter needs a type");
    let text = error.to_string();
    assert!(
        text.contains("expected one of `:`, `@`, or `|`, found `)`"),
        "{text}"
    );
    assert!(
        text.contains("help: if this is a parameter name, give it a type"),
        "{text}"
    );
}

#[test]
fn language_parameterless_helper_is_rust() {
    // A tail value needs `->`, as in Rust; overloading by arity and reading
    // the script's variables are Rust's errors.
    assert_eq!(run("fn helper() -> i64 { 42 } helper()"), 42);
    rejected("fn helper() { 42 } helper()");
    rejected("fn f() -> i64 { 1 } fn f(x: i64) -> i64 { x } f()");
    rejected("let x = 1; fn f() -> i64 { x } f()");
}

#[test]
fn language_registered_function_is_known_to_the_checker() {
    let mut engine = Engine::new();
    engine.register_fn("triple", |x: i64| x * 3);
    let value = Compiler::new(&engine)
        .eval::<i64>("pub fn run() -> i64 { let x = triple(2); x + 1 } run()")
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(value, 7);
}

thread_local! {
    /// How many `Guard`s are alive on this test's thread.
    static GUARDS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// A host value whose drop is seen: `alive()` counts the live ones.
struct Guard;

impl Guard {
    fn new() -> Self {
        GUARDS.with(|alive| alive.set(alive.get() + 1));
        Self
    }
}

impl Clone for Guard {
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        GUARDS.with(|alive| alive.set(alive.get() - 1));
    }
}

/// A facade with `guard() -> Guard` and `alive() -> i64`.
fn guard_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("drops", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .type_::<Guard>("Guard", &[], &[rawr_runtime::capability::Kind::Clone])
        .unwrap();
    let mut guard = signature::Builder::new();
    guard.output(type_ref::Type::registered("Guard").unwrap());
    builder
        .item(item::Definition::function("guard", guard.finish()).unwrap())
        .unwrap();
    let mut alive = signature::Builder::new();
    alive.output(type_ref::Type::builtin(type_ref::Builtin::I64));
    builder
        .item(item::Definition::function("alive", alive.finish()).unwrap())
        .unwrap();
    builder.finish().unwrap()
}

/// `run()` of `source`, which uses `drops::{guard, alive, Guard}`.
fn run_guarded(source: &str) -> i64 {
    let mut engine = Engine::new();
    engine.register_host_facade(guard_facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let source = format!("use drops::{{alive, guard, Guard}};\n{source}");
    let authority = crate::program::compile::authority(&engine, &source)
        .unwrap_or_else(|error| panic!("{error}"));
    let mut runtime = rawr_runtime::host::runtime::Builder::new(guard_facade());
    runtime
        .bind("drops::guard", |_| {
            Ok(rawr_runtime::Dynamic::from(Guard::new()))
        })
        .unwrap();
    runtime
        .bind("drops::alive", |_| {
            Ok(rawr_runtime::Dynamic::from(
                GUARDS.with(std::cell::Cell::get),
            ))
        })
        .unwrap();
    let mut registry = rawr_runtime::host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let run = authority
        .items()
        .find(|item| item.key().name() == "run")
        .unwrap()
        .clone();
    let output = authority
        .invoke_bound(&run, &mut [], rawr_runtime::Shared::new(registry))
        .unwrap_or_else(|error| panic!("{error}"));
    output.as_int().unwrap()
}

#[test]
fn language_a_value_moved_into_a_call_drops_there() {
    let value = run_guarded(
        r#"
fn take(guard: Guard) -> i64 { alive() }
struct Holder { guard: Guard }
pub fn run() -> i64 {
    let first = guard();
    let inside = take(first);
    let after = alive();
    let second = guard();
    let holder = Holder { guard: second };
    let held = alive();
    drop(holder);
    inside * 1000 + after * 100 + held * 10 + alive()
}
"#,
    );
    assert_eq!(value, 1000 + 10);
}

#[test]
fn language_a_value_moved_into_a_move_closure_drops_with_it() {
    let value = run_guarded(
        r#"
fn look(guard: &Guard) -> i64 { 1 }
pub fn run() -> i64 {
    let kept = guard();
    {
        let closure = move || look(&kept);
        closure();
    }
    alive()
}
"#,
    );
    assert_eq!(value, 0);
}

#[test]
fn language_a_returned_value_lives_with_its_caller() {
    let value = run_guarded(
        r#"
fn pass(guard: Guard) -> Guard { let moved = guard; moved }
pub fn run() -> i64 {
    let returned = pass(guard());
    let held = alive();
    drop(returned);
    held * 10 + alive()
}
"#,
    );
    assert_eq!(value, 10);
}

#[test]
fn language_a_value_drops_at_the_end_of_its_block_and_loop_body() {
    let value = run_guarded(
        r#"
pub fn run() -> i64 {
    {
        let inner = guard();
    }
    let after_block = alive();
    let mut seen = 0;
    for _ in 0..3 {
        let each = guard();
        seen += alive();
    }
    let outer = guard();
    {
        let moved = outer;
    }
    after_block * 100 + seen * 10 + alive()
}
"#,
    );
    assert_eq!(value, 30);
}

#[test]
fn language_a_clone_stays_alive_when_the_original_moves() {
    let value = run_guarded(
        r#"
pub fn run() -> i64 {
    let original = guard();
    let copy = original.clone();
    drop(original);
    let kept = alive();
    let both = (copy.clone(), copy);
    kept * 10 + alive()
}
"#,
    );
    assert_eq!(value, 12);
}

#[test]
fn language_use_of_a_moved_value_is_rejected() {
    for source in [
        "pub fn run() -> i64 { let v = vec![1]; let w = v; v.len() as i64 } run()",
        "fn eat(v: Vec<i64>) -> i64 { 0 } \
         pub fn run() -> i64 { let v = vec![1]; eat(v); v.len() as i64 } run()",
        "pub fn run() -> i64 { let v = vec![1]; let f = move || v.len(); v.len() as i64 } run()",
        "pub fn run() -> i64 { let v = vec![1]; for _ in 0..2 { drop(v); } 0 } run()",
        "pub fn run() -> i64 { let s = String::new(); let t = (s, 1); s.len() as i64 } run()",
        "pub fn run(c: bool) -> i64 { let v = vec![1]; if c { drop(v); } v.len() as i64 } run(true)",
    ] {
        let error = rejected(source);
        assert!(error.contains("moved value 'v'") || error.contains("moved value 's'"), "{error}");
    }
}

#[test]
fn language_moves_keep_what_rust_accepts() {
    let value = run(r#"
        fn eat(v: Vec<i64>) -> i64 { v.len() as i64 }
        pub fn run(c: bool) -> i64 {
            let n = 2;
            let m = n;
            let v = vec![1, 2];
            if c {
                return eat(v);
            }
            let mut w = vec![3];
            let first = eat(w);
            w = vec![4, 5, 6];
            let pair = (v, w.clone());
            let mut total = 0;
            loop {
                let x = vec![7];
                if total > 2 {
                    total += eat(x);
                    break;
                }
                total += 1;
            }
            n + m + first + eat(w) + pair.0.len() as i64 + total
        }
        run(false)
    "#);
    assert_eq!(value, 2 + 2 + 1 + 3 + 2 + 4);
}

/// What a program prints, line by line, as `?play` shows it.
fn printed(source: &str) -> String {
    printed_with(source, rawr_runtime::Access::none())
}

/// What `source` prints on an engine granted `access`, as `rawr run`
/// grants everything (D683.4).
fn printed_with(source: &str, access: rawr_runtime::Access) -> String {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    engine.set_access(access);
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    Compiler::new(&engine)
        .run(source)
        .unwrap_or_else(|error| panic!("{error}"));
    lines.lock().unwrap().clone()
}

#[test]
fn language_moves_andys_loop_snippet_prints_what_rustc_prints() {
    let source = r#"
use std::mem;

fn main() {
    fn parse(line: &str) -> Option<(String, i32)> {
        let Some((name, score)) = line.split_once('=') else {
            return None;
        };
        Some((name.trim().to_string(), score.trim().parse().ok()?))
    }

    let mut best = (String::from("nobody"), i32::MIN);
    for line in ["ferris = 42", "say \"hi\"", "dyno=99", "gopher=7"] {
        let shown = format!("{:?}", line);
        let Some(entry) = parse(line) else {
            println!("skipping {}", shown);
            continue;
        };
        if entry.1 > best.1 {
            let old = mem::replace(&mut best, entry);
            println!("{} takes the lead from {}", best.0, old.0);
        }
    }

    let label = {
        let mut s = best.0.clone();
        s.insert(0, '@');
        s
    };

    assert_eq!(label, "@dyno");
    println!("{} wins with {}", label, best.1);
}
main();
"#;
    assert_eq!(
        printed(source),
        "ferris takes the lead from nobody\n\
         skipping \"say \\\"hi\\\"\"\n\
         dyno takes the lead from ferris\n\
         @dyno wins with 99\n"
    );
}

#[test]
fn language_moves_never_move_a_shared_reference_or_a_copy_value() {
    // The repros: a `&str` passed twice, a `&str` loop pattern, and a
    // `String` loop pattern moved in each iteration.
    assert_eq!(
        printed(
            "fn take(s: &str) -> usize { s.len() }\n\
             let line: &str = \"a\";\n\
             println!(\"{} {}\", take(line), take(line));"
        ),
        "1 1\n"
    );
    assert_eq!(
        printed(
            "fn take(s: &str) -> usize { s.len() }\n\
             for line in [\"a\", \"bb\"] {\n    println!(\"{}\", take(line));\n}"
        ),
        "1\n2\n"
    );
    // Every shared reference, `&str` in item headers and from `str`
    // methods, primitives, and tuples and arrays of `Copy` values.
    let value = run(r#"
        struct Named { name: &'static str }
        fn peek(s: &str) -> i64 { s.len() as i64 }
        fn twice(s: &str) -> i64 { peek(s) + peek(s) }
        fn first(s: &str) -> &str { s }
        fn sum(v: &[i64]) -> i64 { v.iter().sum() }
        fn count(v: &Vec<String>) -> i64 { v.len() as i64 }
        fn pair(p: (i64, char)) -> i64 { p.0 }
        fn all(a: [i64; 2]) -> i64 { a[0] + a[1] }
        pub fn run() -> i64 {
            let owned = String::from("abc");
            let r = &owned;
            let t = owned.as_str().trim();
            let w = first(t);
            let parts: Vec<&str> = "a,bb".split(',').collect();
            let head = parts[0];
            let again = parts[0];
            let (k, v) = "k=vv".split_once('=').unwrap();
            let named = Named { name: "n" };
            let n = named.name;
            let m = named.name;
            let words = vec![String::from("x")];
            let borrowed = &words;
            let numbers = vec![1, 2];
            let slice = &numbers[..];
            let p = (1, 'c');
            let a = [2, 3];
            let x = 4;
            twice("ab") + peek(r) + peek(r) + peek(t) + peek(w) + peek(w)
                + peek(head) + peek(again) + peek(k) + peek(v) + peek(n) + peek(m)
                + count(borrowed) + count(borrowed) + sum(slice) + sum(slice)
                + pair(p) + pair(p) + all(a) + all(a) + x + x
        }
        run()
    "#);
    assert_eq!(
        value,
        4 + 3 + 3 + 3 + 3 + 3 + 1 + 1 + 1 + 2 + 1 + 1 + 1 + 1 + 3 + 3 + 1 + 1 + 5 + 5 + 4 + 4
    );
}

#[test]
fn language_moves_loop_patterns_bind_fresh_values_each_iteration() {
    assert_eq!(
        printed(
            "fn take(s: String) -> usize { s.len() }\n\
             for line in [String::from(\"a\"), String::from(\"bb\")] {\n    println!(\"{}\", take(line));\n}"
        ),
        "1\n2\n"
    );
    // `while let`, a `let` inside `loop`, and a pattern that shadows an
    // outer local, which keeps its value.
    let value = run(r#"
        fn take(s: String) -> i64 { s.len() as i64 }
        pub fn run() -> i64 {
            let line = String::from("outer");
            let mut total = 0;
            for line in [String::from("a"), String::from("bb")] {
                total += take(line);
            }
            for (word, n) in [(String::from("ccc"), 1)] {
                total += take(word) * n;
            }
            let mut it = vec![String::from("dddd")].into_iter();
            while let Some(w) = it.next() {
                total += take(w);
            }
            let mut rounds = 0;
            loop {
                let w = String::from("eeeee");
                total += take(w);
                rounds += 1;
                if rounds == 2 {
                    break;
                }
            }
            total * 10 + take(line)
        }
        run()
    "#);
    assert_eq!(value, (1 + 2 + 3 + 4 + 5 + 5) * 10 + 5);
}

/// A moved local `format!` names is a borrow of it, as rustc words it, at
/// the name in the string; one used by value is a use. Either names the
/// local's type, which isn't `Copy`, at its declaration.
#[test]
fn language_a_use_after_a_move_is_worded_and_placed_as_rustc_does() {
    let source = "fn consume(words: Vec<String>) -> usize {\n    words.len()\n}\n\
                  pub fn run() -> i64 {\n    let words = vec![String::from(\"a\")];\n    \
                  let n = consume(words);\n    println!(\"{n} {words:?}\");\n    0\n}";
    let error = Compiler::new(&Engine::new())
        .compile(source)
        .expect_err("rustc rejects this program");
    let position = error.position();
    let rendered = error.to_string();
    assert!(
        rendered.contains("borrow of moved value: `words`"),
        "{rendered}"
    );
    assert!(
        rendered.contains("value borrowed here after move"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "move occurs because `words` has type `Vec<String>`, which does not implement the \
             `Copy` trait"
        ),
        "{rendered}"
    );
    assert_eq!((position.line(), position.position()), (Some(7), Some(20)));

    // A positional argument borrows the local as an inline one does.
    let error = Compiler::new(&Engine::new())
        .compile(source.replace("{words:?}\")", "{:?}\", words)"))
        .expect_err("rustc rejects this program")
        .to_string();
    assert!(error.contains("borrow of moved value: `words`"), "{error}");
    assert!(error.contains("value borrowed here after move"), "{error}");

    let error = Compiler::new(&Engine::new())
        .compile("pub fn run() -> i64 { let s = String::new(); let t = s; let u = s; 0 }")
        .expect_err("rustc rejects this program")
        .to_string();
    assert!(error.contains("use of moved value: `s`"), "{error}");
    assert!(error.contains("value used here after move"), "{error}");
    assert!(
        error.contains("move occurs because `s` has type `String`"),
        "{error}"
    );
}

#[test]
fn language_moves_out_of_a_loop_are_moved_in_its_previous_iteration() {
    // A local declared outside the loop and moved inside it is moved on
    // the next iteration: rustc's E0382, at the move.
    for source in [
        "fn take(s: String) -> usize { s.len() }\n\
         pub fn run() -> i64 {\n    let s = String::from(\"a\");\n    for _ in 0..2 {\n        take(s);\n    }\n    0\n}",
        "fn take(s: String) -> usize { s.len() }\n\
         pub fn run() -> i64 {\n    let s = String::from(\"a\");\n    let mut it = vec![1].into_iter();\n    while let Some(_) = it.next() {\n        take(s);\n    }\n    0\n}",
        "fn take(s: String) -> usize { s.len() }\n\
         pub fn run() -> i64 {\n    let s = String::from(\"a\");\n    loop {\n        let t = String::from(\"b\");\n        take(t);\n        take(s);\n    }\n}",
    ] {
        let error = Compiler::new(&Engine::new())
            .compile(source)
            .expect_err("rustc rejects this program")
            .to_string();
        assert!(error.contains("use of moved value: `s`"), "{source}\n{error}");
        assert!(
            error.contains("value moved here, in previous iteration of loop"),
            "{source}\n{error}"
        );
        assert!(error.contains("take(s);"), "{source}\n{error}");
    }
    // A loop pattern may shadow the local, which is still moved by `for`.
    let error = rejected(
        "pub fn run() -> i64 { let v = vec![String::new()]; for v in v { drop(v); } v.len() as i64 } run()",
    );
    assert!(error.contains("moved value 'v'"), "{error}");
}

#[test]
fn language_unsafe_impl_of_an_auto_trait() {
    let value = run(r#"
        struct Wide<T>(T);
        unsafe impl<T> Sync for Wide<T> {}
        impl Unpin for Wide<i64> {}
        pub fn run() -> i64 {
            struct Local { n: i64 }
            unsafe impl Send for Local {}
            let n = unsafe { 2 };
            Local { n }.n * 10 + Wide(3).0
        }
        run()
    "#);
    assert_eq!(value, 23);
    for (source, code) in [
        ("struct T; impl Send for T {} pub fn run() -> i64 { 1 } run()", "E0200"),
        ("struct T; pub fn run() -> i64 { unsafe impl Clone for T { fn clone(&self) -> T { T } } 1 } run()", "E0199"),
        ("struct T; unsafe impl Unpin for T {} pub fn run() -> i64 { 1 } run()", "E0199"),
        ("struct T; pub fn run() -> i64 { unsafe impl T {} 1 } run()", "E0197"),
        ("struct T; unsafe impl Send for T { fn f() {} } pub fn run() -> i64 { 1 } run()", "E0407"),
    ] {
        let error = rejected(source);
        assert!(error.contains(code), "{source}: {error}");
    }
}

#[test]
fn language_partial_match_concat_and_closure_moves_are_rejected() {
    for (source, name) in [
        (
            "struct P { name: String, age: i64 } \
             pub fn run() -> i64 { let p = P { name: String::new(), age: 1 }; let n = p.name; \
             p.name.len() as i64 } run()",
            "p.name",
        ),
        (
            "struct P { name: String, age: i64 } \
             pub fn run() -> i64 { let p = P { name: String::new(), age: 1 }; let n = p.name; \
             let q = p; 0 } run()",
            "p",
        ),
        (
            "pub fn run() -> i64 { let o = Some(String::new()); \
             match o { Some(s) => {}, None => {} } o.is_some() as i64 } run()",
            "o",
        ),
        (
            "pub fn run() -> i64 { let a = String::new(); let b = a + \"b\"; a.len() as i64 } run()",
            "a",
        ),
        (
            "pub fn run() -> i64 { let a = String::new(); let f = || drop(a); f(); a.len() as i64 } run()",
            "a",
        ),
        ("pub fn run() -> i64 { let a = String::new(); let f = || drop(a); f(); f(); 0 } run()", "f"),
        (
            "pub fn run() -> i64 { let a = String::new(); let f = move || a.len(); drop(f); f() as i64 } run()",
            "f",
        ),
        (
            "pub fn run() -> i64 { let a = String::new(); let b = a; let c = format!(\"{a}\"); 0 } run()",
            "a",
        ),
    ] {
        let error = rejected(source);
        assert!(error.contains(&format!("moved value '{name}'")), "{source}: {error}");
    }
}

#[test]
fn language_partial_match_concat_and_closure_moves_keep_what_rust_accepts() {
    let value = run(r#"
        struct P { name: String, age: i64 }
        pub fn run() -> i64 {
            let mut p = P { name: String::from("ab"), age: 3 };
            let n = p.name;
            let age = p.age;
            p.name = String::from("xyz");
            let q = p;
            let o = Some(String::from("o"));
            let inside = match o {
                Some(s) => s.len() as i64,
                None => o.is_none() as i64,
            };
            let r = Some(String::from("rr"));
            match &r {
                Some(s) => {}
                None => {}
            }
            let a = String::from("a");
            let b = a + "bc";
            let kept = String::from("kk");
            let f = || kept.len() as i64;
            let g = f;
            let k = 5;
            let h = move || k + 1;
            let h2 = h;
            n.len() as i64 * 1000 + q.name.len() as i64 * 100 + age * 10 + inside
                + r.unwrap().len() as i64 + b.len() as i64 + f() + g() + h() + h2()
        }
        run()
    "#);
    assert_eq!(value, 2000 + 300 + 30 + 1 + 2 + 3 + 2 + 2 + 6 + 6);
}

#[test]
fn language_a_closure_drops_what_it_moved_in() {
    let value = run_guarded(
        r#"
fn look(guard: &Guard) -> i64 { 1 }
pub fn run() -> i64 {
    let first = guard();
    let f = || drop(first);
    f();
    let after_call = alive();
    let second = guard();
    let g = move || look(&second);
    drop(g);
    after_call * 10 + alive()
}
"#,
    );
    assert_eq!(value, 0);
}

#[test]
fn language_fx_hash_collections_are_rawr_maps() {
    let value = run(r#"
        use rustc_hash::FxHashMap;
        use rustc_hash::FxHashSet;
        struct Life { cells: FxHashSet<(i64, i64)> }
        pub fn run() -> i64 {
            let mut counts = FxHashMap::default();
            counts.insert((0, 1), 2);
            *counts.entry((0, 1)).or_insert(0) += 1;
            let mut life = Life { cells: FxHashSet::default() };
            life.cells.insert((1, 1));
            life.cells.insert((1, 1));
            let typed: FxHashMap<i64, i64> = FxHashMap::default();
            counts[&(0, 1)] * 10 + life.cells.len() as i64 + typed.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 31);
}

#[test]
fn language_debug_builders_write_what_std_writes() {
    let text = Compiler::new(&Engine::new())
        .eval::<String>(
            r#"
            use std::fmt;
            struct Life { cells: Vec<i64> }
            impl fmt::Debug for Life {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.debug_struct("Life").field("cells", &self.cells.len()).finish()
                }
            }
            struct Pair(i64, String);
            impl fmt::Debug for Pair {
                fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.debug_tuple("Pair").field(&self.0).field(&self.1).finish()
                }
            }
            struct Hidden;
            impl fmt::Debug for Hidden {
                fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.debug_struct("Hidden").finish_non_exhaustive()
                }
            }
            struct Few(Vec<i64>);
            impl fmt::Debug for Few {
                fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.debug_list().entry(&self.0[0]).entry(&self.0[1]).finish()
                }
            }
            struct None_;
            impl fmt::Debug for None_ {
                fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.debug_list().finish()
                }
            }
            let life = Life { cells: vec![1, 2, 3] };
            format!("{:?}|{:?}|{:?}|{:?}|{:?}|{:#?}", life, Pair(1, "a".to_string()), Hidden,
                Few(vec![4, 5]), None_, life)
        "#,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        text,
        "Life { cells: 3 }|Pair(1, \"a\")|Hidden { .. }|[4, 5]|[]|Life {\n    cells: 3,\n}"
    );
}

#[test]
fn language_drain_and_clear_empty_a_map_or_set() {
    let value = run(r#"
        use std::collections::{HashMap, HashSet};
        struct State { births: HashSet<i64>, ages: HashMap<i64, i64> }
        impl State {
            fn settle(&mut self, life: &mut Vec<i64>) {
                self.births.drain().for_each(|cell| life.push(cell));
                self.ages.clear();
            }
        }
        pub fn run() -> i64 {
            let mut state = State { births: HashSet::new(), ages: HashMap::new() };
            state.births.insert(4);
            state.births.insert(5);
            state.ages.insert(1, 2);
            let mut life = Vec::new();
            state.settle(&mut life);
            let mut local = HashMap::new();
            local.insert(3, 30);
            let total: i64 = local.drain().map(|(k, v)| k + v).sum();
            life.sort();
            life[0] * 1000 + life[1] * 100 + total
                + (state.births.len() + state.ages.len() + local.len()) as i64
        }
        run()
    "#);
    assert_eq!(value, 4000 + 500 + 33);
}

#[test]
fn language_rc_and_arc_are_shared_pointers() {
    let value = run(r#"
        use std::rc::Rc;
        use std::sync::Arc;
        struct NoClone { size: i64 }
        #[derive(Clone)]
        enum Error { Failed(Arc<NoClone>) }
        #[derive(Clone)]
        struct Holder { shared: Arc<NoClone>, text: Arc<String> }
        fn total(values: &[i64]) -> i64 { values.iter().sum() }
        fn length(text: &str) -> i64 { text.len() as i64 }
        pub fn run() -> i64 {
            let big = Arc::new(NoClone { size: 3 });
            let holder = Holder { shared: Arc::clone(&big), text: Arc::new(String::from("hi")) };
            let copy = holder.clone();
            let wrapped: Option<Arc<String>> = Some(String::from("abc")).map(Arc::new);
            let error = Error::Failed(Arc::new(NoClone { size: 4 })).clone();
            let Error::Failed(inner) = error;
            let numbers = Rc::new(vec![1, 2, 3]);
            let other = numbers.clone();
            copy.shared.size * 1000
                + length(&holder.text) * 100
                + wrapped.map(|text| text.len() as i64).unwrap_or(0) * 10
                + total(&other)
                + inner.size
        }
        run()
    "#);
    assert_eq!(value, 3240);
}

#[test]
fn language_pointer_kinds_do_not_mix() {
    let error = rejected(
        r#"
        use std::sync::Arc;
        pub fn run() -> i64 {
            let shared: Arc<i64> = Box::new(1);
            *shared
        }
        run()
    "#,
    );
    assert!(
        error.contains("expected `Arc<i64>`, found `Box<"),
        "{error}"
    );
    let error = rejected(
        r#"
        pub fn run() -> i64 {
            let shared = Arc::new(1);
            *shared
        }
        run()
    "#,
    );
    assert!(error.contains("Arc"), "{error}");
}

#[test]
fn language_collect_into_a_type_that_implements_from_iterator() {
    let value = run(r#"
        use std::collections::HashSet;
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        struct Cell { i: i64, j: i64 }
        struct Life { cells: HashSet<Cell> }
        impl std::iter::FromIterator<Cell> for Life {
            fn from_iter<I: IntoIterator<Item = Cell>>(iter: I) -> Self {
                Life { cells: iter.into_iter().collect() }
            }
        }
        struct Total(i64);
        impl FromIterator<i64> for Total {
            fn from_iter<T: IntoIterator<Item = i64>>(iter: T) -> Self {
                Total(iter.into_iter().sum())
            }
        }
        fn size(life: Life) -> i64 { life.cells.len() as i64 }
        impl Life {
            fn size(life: Life) -> i64 { life.cells.len() as i64 }
        }
        pub fn run() -> i64 {
            let life: Life = vec![(1, 2), (3, 4), (1, 2)].into_iter().map(|(i, j)| Cell { i, j }).collect();
            let passed = size(vec![Cell { i: 0, j: 0 }].into_iter().collect());
            let associated = Life::size(vec![Cell { i: 0, j: 0 }].into_iter().collect());
            let direct = Life::from_iter(vec![Cell { i: 5, j: 5 }]);
            let total = (1..=4).collect::<Total>();
            life.cells.len() as i64 * 10000
                + associated * 1000
                + passed * 100
                + direct.cells.len() as i64 * 10
                + total.0
        }
        run()
    "#);
    assert_eq!(value, 21120);
}

#[test]
fn language_collect_into_a_type_checks_the_item() {
    let error = rejected(
        r#"
        struct Total(i64);
        impl FromIterator<i64> for Total {
            fn from_iter<T: IntoIterator<Item = i64>>(iter: T) -> Self {
                Total(iter.into_iter().sum())
            }
        }
        pub fn run() -> i64 {
            let total: Total = vec![true].into_iter().collect();
            total.0
        }
        run()
    "#,
    );
    assert!(error.contains("mismatch"), "{error}");
}

#[test]
fn language_an_iterator_clones_into_a_second_pass() {
    let value = run(r#"
        pub fn run() -> i64 {
            let n: isize = 4;
            let rows = -n / 2..=n / 2;
            let columns = -n / 2..=n / 2;
            let doubled = columns.clone().map(|column| column * 2);
            let mut total = 0;
            for row in rows {
                for column in columns.clone() {
                    total += (row * column + 1) as i64;
                }
            }
            let range = 1..=3;
            let again = range.clone();
            total * 100 + doubled.clone().count() as i64 * 10 + again.sum::<i64>() - 6
        }
        run()
    "#);
    assert_eq!(value, 2550);
}

#[test]
fn language_a_closure_takes_its_parameter_types_from_impl_fn() {
    let value = run(r#"
        fn apply<'a>(value: f32, update: impl Fn(f32) -> f64 + 'a) -> f64 {
            update(value)
        }
        pub fn run() -> i64 {
            let scale = 4.0;
            apply(0.5, move |x| x as f64 * scale) as i64
        }
        run()
    "#);
    assert_eq!(value, 2);
}

/// A module named `global` is a module like any other: the old engine's
/// `global::` root is gone. rustc prints `3 2`.
#[test]
fn language_a_module_named_global_is_a_module() {
    let source = r#"
mod global {
    pub const N: i64 = 2;
    pub fn f() -> i64 { N + 1 }
}
fn main() {
    println!("{} {}", global::f(), global::N);
}
main();
"#;
    assert_eq!(printed(source), "3 2\n");
}

/// `?` before `.`, `[` or another `?` is Rust's `?` and then the next
/// token, never one of the old engine's operators. rustc prints
/// `Some(7) Some(3) Some(4)`.
#[test]
fn language_a_try_before_a_member_index_or_try_is_rusts() {
    let source = r#"
fn first(v: Option<Vec<i64>>) -> Option<i64> { Some(v?[0]) }
fn len(s: Option<String>) -> Option<usize> { Some(s?.len()) }
fn flat(o: Option<Option<i64>>) -> Option<i64> { Some(o??) }
fn main() {
    println!("{:?} {:?} {:?}", first(Some(vec![7])), len(Some("abc".to_string())), flat(Some(Some(4))));
}
main();
"#;
    assert_eq!(printed(source), "Some(7) Some(3) Some(4)\n");
}

/// Words the old dialect reserved that Rust doesn't are ordinary names.
/// rustc prints `42 49` for this program.
#[test]
fn language_dialect_words_are_ordinary_names() {
    let source = r#"
fn eval(x: i64) -> i64 { x * 2 }
fn main() {
    let call = 3;
    let this = 4;
    let print = 5;
    let debug = 6;
    let curry = 7;
    let type_of = 8;
    let go = 9;
    let is_shared = 1;
    let is_def_var = 1;
    let is_def_fn = 1;
    let throw = 1;
    let goto = 1;
    let var = 1;
    let null = 1;
    let spawn = 1;
    let thread = 1;
    println!("{} {}", eval(21), call + this + print + debug + curry + type_of + go + is_shared
        + is_def_var + is_def_fn + throw - goto + var + null + spawn + thread);
}
main();
"#;
    assert_eq!(printed(source), "42 49\n");
    // `throw` is a name, so a value after it is rustc's parse error.
    let error =
        rejected(r#"fn f(flag: bool) -> i64 { if flag { throw "branch" } else { 0 } } f(true)"#);
    assert!(
        error.contains(
            "expected one of `!`, `.`, `::`, `;`, `?`, `{`, `}`, or an operator, found `\"branch\"`"
        ),
        "{error}"
    );
}

/// Deref coercion at an argument: `&&u8` where `&u8` is expected, and
/// `&&String` or `&&&str` where `&str` is. rustc prints `1 2 3 2`.
#[test]
fn language_arguments_deref_through_nested_references() {
    assert_eq!(
        printed(
            r#"
fn takes(x: &str) -> usize { x.len() }
fn byte(x: &u8) -> u8 { *x }
let word = b"rhythm";
let n = word.iter().filter(|b| b"aeiouy".contains(b)).count();
let s = String::from("hi");
let r = &s;
let k: &&u8 = &&3u8;
println!("{} {} {} {}", n, takes(r), byte(k), takes(&&s));
"#
        ),
        "1 2 3 2\n"
    );
    // A `&&u8` where a `u8` is expected stays rustc's E0308.
    let error = rejected("fn byte(x: u8) -> i64 { x as i64 } let k: &&u8 = &&3u8; byte(k)");
    assert!(error.contains("mismatch"), "{error}");
}

/// A reborrow at an argument: a `&mut T` passed where `&T` is expected
/// reads the same value, and the caller's later writes still land. rustc
/// prints `2 3`.
#[test]
fn language_arguments_reborrow_a_mutable_reference_as_shared() {
    assert_eq!(
        printed(
            r#"
struct Game { score: i64 }
fn score(game: &Game) -> i64 { game.score }
fn step(game: &mut Game) -> i64 {
    game.score += 1;
    let seen = score(game);
    game.score += 1;
    seen
}
let mut game = Game { score: 1 };
let seen = step(&mut game);
println!("{} {}", seen, game.score);
"#
        ),
        "2 3\n"
    );
}

/// `self` in a `&mut self` method passed on to a `&mut` parameter: the
/// function's changes land in the receiver, and so do a `&mut` parameter's
/// passed on again. rustc prints `12 13`.
#[test]
fn language_mutable_self_passes_on_to_a_mutable_parameter() {
    assert_eq!(
        printed(
            r#"
struct Game { score: i64 }
fn bump(game: &mut Game, by: i64) { game.score += by; }
fn twice(game: &mut Game) { bump(game, 1); bump(game, 1); }
impl Game {
    fn update(&mut self) -> i64 {
        bump(self, 10);
        twice(self);
        self.score
    }
}
let mut game = Game { score: 0 };
let seen = game.update();
game.score += 1;
println!("{} {}", seen, game.score);
"#
        ),
        "12 13\n"
    );
}

/// `Vec::swap_remove` moves the last item into the hole, through a field
/// too, and panics past the end as Rust does. rustc prints `2 [1, 4, 3] 1
/// [3, 4]`.
#[test]
fn language_vec_swap_remove() {
    assert_eq!(
        printed(
            r#"
struct Game { shots: Vec<i64> }
let mut v = vec![1, 2, 3, 4];
let gone = v.swap_remove(1);
let mut game = Game { shots: v.clone() };
let first = game.shots.swap_remove(0);
println!("{} {:?} {} {:?}", gone, v, first, game.shots);
"#
        ),
        "2 [1, 4, 3] 1 [3, 4]\n"
    );
    let error =
        rejected("pub fn run() -> i64 { let mut v: Vec<i64> = vec![1]; v.swap_remove(1) } run()");
    assert!(
        error.contains("swap_remove index (is 1) should be < len (is 1)"),
        "{error}"
    );
}

/// A bare match arm that calls a method on a field of a `&mut` parameter,
/// such as `Key::Char(c) => app.input.push(c)`, keeps its change to itself:
/// another arm's `clear()` of the same field stays cleared. rustc prints
/// `[] 1 [y] [new!] 2 [xz]`.
#[test]
fn language_a_bare_match_arm_through_a_mut_parameter_keeps_other_arms_changes() {
    assert_eq!(
        printed(
            r#"
struct App { input: String, n: i64 }
enum Key { Char(char), Enter }
fn update(app: &mut App, key: Key) {
    match key {
        Key::Char(c) => app.input.push(c),
        Key::Enter => {
            app.input.clear();
            app.n += 1;
        }
    }
}
fn assign(app: &mut App, key: Key) {
    match key {
        Key::Enter => app.input = String::from("new"),
        Key::Char(c) => app.input.push(c),
    }
}
fn length(app: &mut App, key: Key) -> usize {
    match key {
        Key::Char(c) => {
            app.input.push(c);
            app.input.len()
        }
        Key::Enter => app.input.len(),
    }
}
let mut app = App { input: String::from("x"), n: 0 };
update(&mut app, Key::Enter);
print!("[{}] {} ", app.input, app.n);
update(&mut app, Key::Char('y'));
print!("[{}] ", app.input);
assign(&mut app, Key::Enter);
assign(&mut app, Key::Char('!'));
print!("[{}] ", app.input);
let mut app = App { input: String::from("x"), n: 0 };
let n = length(&mut app, Key::Char('z'));
println!("{} [{}]", n, app.input);
"#
        ),
        "[] 1 [y] [new!] 2 [xz]\n"
    );
}

/// A closure parameter annotated with a nested reference, and the `&&T`
/// that `min_by_key` and kin pass over `v.iter()`. rustc prints
/// `[2, 4] -7 -7 2 ["bb"]`.
#[test]
fn language_closure_parameters_take_nested_references() {
    assert_eq!(
        printed(
            r#"
let v: Vec<u32> = vec![1, 2, 3, 4];
let evens: Vec<&u32> = v.iter().filter(|x: &&u32| **x % 2 == 0).collect();
let w: Vec<i64> = vec![4, -7, 2];
let m = w.iter().min_by_key(|x| **x).unwrap();
let a = w.iter().max_by_key(|x: &&i64| x.abs()).unwrap();
let c = w.iter().filter(|&&x| x > 0).count();
let s: Vec<&str> = vec!["a", "bb"];
let long: Vec<&&str> = s.iter().filter(|w: &&&str| w.len() > 1).collect();
println!("{:?} {} {} {} {:?}", evens, m, a, c, long);
"#
        ),
        "[2, 4] -7 -7 2 [\"bb\"]\n"
    );
}

/// `Ord::cmp(&self, other: &Self)` on a `&str` receiver is `str`'s, so
/// `other` is a `&str`: `a.0.cmp(b.0)`. A `&&str` receiver takes a
/// `&&str`, and a longer reference derefs to it. rustc prints
/// `Greater Greater Less Greater Less Greater Some(Greater) Greater
/// [("apple", 2), ("fig", 3), ("pear", 1)]`.
#[test]
fn language_cmp_takes_a_reference_to_the_receivers_type() {
    assert_eq!(
        printed(
            r#"
let a = ("b", 1);
let b = ("a", 2);
let x: &str = "q";
let y: &&str = &"r";
let s = String::from("m");
let t = String::from("n");
let n = 5;
let mut v = vec![("pear", 1), ("apple", 2), ("fig", 3)];
v.sort_by(|p, q| p.0.cmp(q.0));
println!("{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}", a.0.cmp(b.0), a.0.cmp(&b.0),
    x.cmp(*y), y.cmp(&&"a"), s.cmp(&t), "z".cmp("y"), a.0.partial_cmp(b.0), n.cmp(&&3), v);
"#
        ),
        "Greater Greater Less Greater Less Greater Some(Greater) Greater \
         [(\"apple\", 2), (\"fig\", 3), (\"pear\", 1)]\n"
    );
    // An integer is not a `&str`: rustc's E0308.
    let error = rejected(r#"let a = "b"; a.cmp(1); 0"#);
    assert!(error.contains("mismatch"), "{error}");
}

/// An inline `format!` argument names any value in scope, as rustc
/// resolves it: a `const`, a `static` and an imported constant, with a
/// width or precision of their own or from a `const`. rustc prints
/// `hello 10`, `   hello|0010|6.3`, `3 hello`, `1 3.14 ["a", "b"] [     7]`.
#[test]
fn language_inline_format_arguments_name_consts_and_statics() {
    assert_eq!(
        printed(
            r#"
use std::f64::consts::PI;
const GREETING: &str = "hello";
static LIMIT: u32 = 10;
const PI2: f64 = 6.28;
const WIDTH: usize = 6;
const NAMES: [&str; 2] = ["a", "b"];
fn main() {
    println!("{GREETING} {LIMIT}");
    println!("{GREETING:>8}|{LIMIT:04}|{PI2:.1}");
    let local = 3;
    println!("{local} {GREETING}");
    let n = format!("{WIDTH}").len();
    println!("{n} {PI:.2} {NAMES:?} [{:>WIDTH$}]", 7);
}
main();
"#
        ),
        "hello 10\n   hello|0010|6.3\n3 hello\n1 3.14 [\"a\", \"b\"] [     7]\n"
    );
    // A name that is no value in scope: rustc's E0425 text.
    let error = rejected(r#"fn main() { println!("{MISSING}"); } 0"#);
    assert!(
        error.contains("cannot find value `MISSING` in this scope"),
        "{error}"
    );
}

/// `Send`, `Sync` and the other auto traits are bounds rustc reads on a
/// generic parameter, in a `where` clause, on an `impl`, as a supertrait
/// and in `impl Trait`, bare or by their `std::marker` path. rustc prints
/// `5 s 2.5 7 5 5`.
#[test]
fn language_send_and_sync_are_bounds() {
    assert_eq!(
        printed(
            r#"
fn needs_send<T: Send>(value: T) -> T { value }
fn needs_both<T>(value: T) -> T where T: Send + Sync { value }
struct Wrapper<T: Send> { inner: T }
impl<T: Send> Wrapper<T> { fn get(self) -> T { self.inner } }
trait Job: Send + Sync { fn run(&self) -> i32; }
struct J;
impl Job for J { fn run(&self) -> i32 { 7 } }
fn full<T: std::marker::Send + Clone + 'static>(value: T) -> T { value.clone() }
fn shown(value: impl Send + std::fmt::Display) -> String { format!("{value}") }
fn main() {
    let job: Box<dyn Job> = Box::new(J);
    println!("{} {} {} {} {} {}", needs_send(5), needs_both(String::from("s")),
        Wrapper { inner: 2.5 }.get(), job.run(), full(5), shown(5));
}
main();
"#
        ),
        "5 s 2.5 7 5 5\n"
    );
}

/// `TryFromIntError` and `FromUtf8Error` print as rustc prints them:
/// `{:?}` names the overflow's side or the bytes and the `Utf8Error`, and
/// `{}` is std's message. The expected lines are rustc's.
#[test]
fn language_std_errors_print_as_rustc_prints_them() {
    assert_eq!(
        printed(
            r#"
use std::num::TryFromIntError;
fn narrow(x: i64) -> Result<u8, TryFromIntError> { u8::try_from(x) }
fn main() {
    let r: Result<u8, _> = u8::try_from(300i32);
    println!("{:?}", r);
    println!("{:?}", i8::try_from(-200i64));
    let t: Result<u16, _> = 70000i64.try_into();
    println!("{:?} {:?}", t, u8::try_from(7i64));
    if let Err(e) = u8::try_from(300i32) { println!("{e} | {e:?} | {}", e.to_string()); }
    println!("{:?} {}", narrow(-1), narrow(-1) == narrow(-2));
    println!("{}", narrow(256) == narrow(-1));
    let e = String::from_utf8(vec![0x41, 0xff, 0x42]).unwrap_err();
    println!("{e} | {e:?}");
    let e = String::from_utf8(vec![0x41, 0xe2, 0x82]).unwrap_err();
    println!("{e} | {e:?} | {}", e.to_string());
    println!("{:?} {:?}", String::from_utf8(vec![0x68, 0x69]), "x1".parse::<i32>());
}
main();
"#
        ),
        "Err(TryFromIntError(PosOverflow))\n\
         Err(TryFromIntError(NegOverflow))\n\
         Err(TryFromIntError(PosOverflow)) Ok(7)\n\
         out of range integral type conversion attempted | TryFromIntError(PosOverflow) | \
         out of range integral type conversion attempted\n\
         Err(TryFromIntError(NegOverflow)) true\n\
         false\n\
         invalid utf-8 sequence of 1 bytes from index 1 | FromUtf8Error { bytes: [65, 255, 66], \
         error: Utf8Error { valid_up_to: 1, error_len: Some(1) } }\n\
         incomplete utf-8 byte sequence from index 1 | FromUtf8Error { bytes: [65, 226, 130], \
         error: Utf8Error { valid_up_to: 1, error_len: None } } | incomplete utf-8 byte sequence \
         from index 1\n\
         Ok(\"hi\") Err(ParseIntError { kind: InvalidDigit })\n"
    );
}

/// std's `path`, `ffi` and `io` types are every engine's, not only an iced
/// app's (D528.4): a plain program prints what rustc prints.
#[test]
fn language_std_path_and_io_types_need_no_host() {
    assert_eq!(
        printed(
            r#"
use std::io;
use std::path::{Path, PathBuf};

fn stem(path: &Path) -> String {
    path.file_stem().unwrap().to_string_lossy().to_string()
}

fn main() {
    let p = PathBuf::from("a/b.txt");
    println!("{:?} {:?}", p.extension(), p.file_name());
    let mut q = PathBuf::new();
    q.push("dir");
    q.push("x.tar.gz");
    println!("{} {} {:?}", q.display(), stem(&q), q.parent());
    let e = io::Error::new(io::ErrorKind::NotFound, "gone");
    println!("{e} {:?} {}", e.kind(), io::ErrorKind::TimedOut);
}
main();
"#
        ),
        "Some(\"txt\") Some(\"b.txt\")\n\
         dir/x.tar.gz x.tar Some(\"dir\")\n\
         gone NotFound timed out\n"
    );
}

/// std's `PathBuf` and `io::Error` behave as rustc's (D683.3): `Path::new`
/// borrows text as a path, `join` and `display` give what rustc gives,
/// `io::Result<T>` is std's alias, and `?` passes an `io::Error` on, whose
/// `kind` is the operating system's.
#[test]
fn language_std_path_and_io_error_behave_as_rustcs() {
    assert_eq!(
        printed_with(
            r#"
use std::io;
use std::path::{Path, PathBuf};

fn read(path: &Path) -> io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(text)
}

fn size(path: &Path) -> Result<usize, io::Error> {
    Ok(read(path)?.len())
}

fn first(path: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad {}", path.display())))
}

fn main() {
    let root = Path::new("data");
    let joined = root.join("notes").join("a.txt");
    println!("{} {:?}", joined.display(), joined.extension());
    println!("{:?} {:?}", joined.parent(), Path::new("x.rs").file_stem());
    let mut owned: PathBuf = root.to_path_buf();
    owned.push("b");
    println!("{}", owned.display());
    let error = size(Path::new("no/such/file")).unwrap_err();
    println!("{:?} {}", error.kind(), error.kind() == io::ErrorKind::NotFound);
    let invalid = first(&joined).unwrap_err();
    println!("{} | {:?}", invalid, invalid.kind());
    let other = io::Error::other("plain");
    println!("{other} {:?}", other.kind());
}
main();
"#,
            rawr_runtime::Access::all(),
        ),
        "data/notes/a.txt Some(\"txt\")\n\
         Some(\"data/notes\") Some(\"x\")\n\
         data/b\n\
         NotFound true\n\
         bad data/notes/a.txt | InvalidData\n\
         plain Other\n"
    );
}

/// A CLI tool's std (D531): `env::args()` is an iterator of the process's
/// arguments, `fs::read_to_string` gives an `io::Result`, a reader appends
/// to the `&mut String` it borrows, and `str` trims by a pattern. rustc
/// prints the same; stdin itself is read only under `rawr run`.
#[test]
fn language_std_env_fs_and_stdin_for_a_cli_tool() {
    assert_eq!(
        printed_with(
            r#"
use std::io::{BufRead, Read, Write};

fn read(buffer: &mut String) -> usize {
    std::io::stdin().lock().read_line(buffer).unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    println!("{} {}", !args.is_empty(), std::env::args().skip(100_000).count());
    let missing = std::fs::read_to_string("/no/such/file/rawr");
    println!("{:?}", missing.map_err(|error| error.kind()));
    println!("[{}] [{}] [{}]", "x\n\n".trim_end_matches('\n'), "--a--".trim_matches('-'), "abab c".trim_start_matches("ab"));
    std::io::stdout().flush().unwrap();
    if args.len() > 100_000 {
        let mut line = String::new();
        println!("{}", read(&mut line));
    }
}
main();
"#,
            rawr_runtime::Access::all(),
        ),
        "true 0\nErr(NotFound)\n[x] [a] [ c]\n"
    );
}

/// A generic struct's literal takes a turbofish's types, as iced's
/// screenshot writes `Rectangle::<u32> { .. }`: its fields are typed at
/// them, a field of another type is rustc's E0308, and more arguments than
/// the struct takes are its E0107.
#[test]
fn language_a_struct_literal_takes_a_turbofish() {
    let structs = "#[derive(Debug)] struct Point<T> { x: T, y: T }";
    assert_eq!(
        printed(&format!(
            "{structs} fn main() {{ let point = Point::<u8> {{ x: 1, y: 2 }}; \
             let other = Point::<f32> {{ x: 1.5, y: 2.0 }}; println!(\"{{point:?}} {{other:?}}\"); }} main();"
        )),
        "Point { x: 1, y: 2 } Point { x: 1.5, y: 2.0 }\n"
    );
    let mismatched = rejected(&format!(
        "{structs} fn main() {{ let point = Point::<u8> {{ x: 1, y: \"two\" }}; }} main();"
    ));
    assert!(mismatched.contains("mismatched types"), "{mismatched}");
    let arity = rejected(&format!(
        "{structs} fn main() {{ let point = Point::<u8, u8> {{ x: 1, y: 2 }}; }} main();"
    ));
    assert!(
        arity.contains("struct takes 1 generic argument but 2 generic arguments were supplied"),
        "{arity}"
    );
}

/// `env::current_dir()` gives the working directory as an
/// `io::Result<PathBuf>`, as iced's todos joins its save path onto it, and
/// a program its engine grants no environment fails with
/// `PermissionDenied`.
#[test]
fn language_std_env_current_dir_is_the_working_directory() {
    let program = r#"
fn main() {
    let directory = std::env::current_dir().unwrap_or_default();
    let path = directory.join("todos.json");
    let shown = path.display().to_string();
    println!("{} {}", shown.ends_with("/todos.json"), shown.len() > "/todos.json".len());
    println!("{:?}", std::env::current_dir().map_err(|error| error.kind()).is_ok());
}
main();
"#;
    assert_eq!(
        printed_with(program, rawr_runtime::Access::all()),
        "true true\ntrue\n"
    );
    assert_eq!(
        printed_with(
            r#"
fn main() {
    println!("{:?}", std::env::current_dir().map_err(|error| error.kind()));
}
main();
"#,
            rawr_runtime::Access::none(),
        ),
        "Err(PermissionDenied)\n"
    );
}

/// `std::fs::read` gives a file's bytes as a `Vec<u8>` in an `io::Result`,
/// as a program reads a font file to load it, and a missing file's error
/// kind, as rustc gives them.
#[test]
fn language_std_fs_read_gives_bytes() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(
        printed_with(
            &format!(
                r#"
fn main() {{
    let bytes: Vec<u8> = std::fs::read(String::from({path:?})).unwrap();
    println!("{{}} {{}}", bytes.len(), bytes[0]);
    let missing = std::fs::read(String::from("/no/such/file/rawr"));
    println!("{{:?}}", missing.map_err(|error| error.kind()));
}}
main();
"#
            ),
            rawr_runtime::Access::all(),
        ),
        format!("{} {}\nErr(NotFound)\n", bytes.len(), bytes[0])
    );
}

/// The std facade's items have std's signatures (D711 step 6): a
/// parameter std bounds by `AsRef<Path>` or `AsRef<OsStr>` takes every type
/// std gives it, `From` is each of std's impls, and `io::Error::from` of
/// an error is the error, as rustc prints.
#[test]
fn language_std_items_take_what_stds_bounds_give() {
    assert_eq!(
        printed_with(
            r#"
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

fn main() {
    let os = OsString::from("a");
    let path = PathBuf::from(os.clone()).join(&os).join(String::from("b.txt"));
    println!("{}", path.display());
    let borrowed: &Path = Path::new("a");
    println!("{:?} {:?}", borrowed.to_str(), OsString::from(path.clone()).to_str());
    let missing = std::fs::read_to_string(&path).unwrap_err();
    let same = io::Error::from(missing);
    println!("{:?}", same.kind());
}
main();
"#,
            rawr_runtime::Access::all(),
        ),
        "a/a/b.txt\nSome(\"a\") Some(\"a/a/b.txt\")\nNotFound\n"
    );
}

/// `std::process::id()` is the running process's id, a `u32`, as rustc
/// gives it.
#[test]
fn language_std_process_id() {
    assert_eq!(
        printed_with(
            r#"
fn main() {
    let id: u32 = std::process::id();
    println!("{}", id == std::process::id() && id > 0);
}
main();
"#,
            rawr_runtime::Access::all(),
        ),
        "true\n"
    );
}

/// A file whose `mod` items are inline compiles as a crate root without a
/// file or a project, as `?play` and rawr-web compile a snippet: nested
/// modules, `super::`, `use` of a module's type, and `main` callable by
/// its name. rustc prints `6 2.25`. A runtime error in a module maps to
/// the file's own position, and a file module stays the single-file
/// compiler's refusal.
#[test]
fn language_inline_modules_compile_from_one_file() {
    let source = r#"mod geometry {
    pub(crate) fn area(w: f64, h: f64) -> f64 {
        w * h
    }

    pub mod shapes {
        pub struct Square(pub f64);

        impl Square {
            pub fn area(&self) -> f64 {
                super::area(self.0, self.0)
            }
        }
    }

    pub fn first(v: &[i64]) -> i64 {
        v[3]
    }
}

use geometry::shapes::Square;

fn main() {
    let a = geometry::area(2.0, 3.0);
    println!("{a} {}", Square(1.5).area());
}

fn fails() -> i64 {
    geometry::first(&[1])
}
"#;
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    let evidence = rawr_runtime::diagnostic::Source::new("play.rs", source).unwrap();
    let unit = engine.parse_unit(source).unwrap();
    let (ast, positions) = Compiler::new(&engine)
        .compile_unit_with_positions(unit, evidence.clone())
        .unwrap_or_else(|error| panic!("{error}"));
    let mut scope = rawr_runtime::Scope::new();
    engine
        .call_fn::<()>(&mut scope, &ast, "main", ())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(lines.lock().unwrap().as_str(), "6 2.25\n");
    let failed = ast
        .iter_functions()
        .find(|function| function.name.ends_with("::fails"))
        .map(|function| function.name.to_string())
        .expect("the root's `fails`");
    let error = engine
        .call_fn::<i64>(&mut scope, &ast, &failed, ())
        .unwrap_err();
    let span = positions.translate(&error).expect("a position in the file");
    // `v[3]`, on line 17 of the file.
    assert_eq!(span.start().line(), Some(17), "{span:?}");

    let file_module = "mod util;\nfn main() {}\n";
    let unit = engine.parse_unit(file_module).unwrap();
    let error = Compiler::new(&engine)
        .compile_unit(
            unit,
            rawr_runtime::diagnostic::Source::new("play.rs", file_module).unwrap(),
        )
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("file modules require project/package compilation"),
        "{error}"
    );
}

/// A leading `self::` names the current module, as `super::` and
/// `crate::` do: a value, a call, a pattern, a type and a `use`, in the
/// root and in a nested module, with `self::super::` too (#1342). `cargo
/// run` prints `20 [ab] primary secondary 21 [c][c] 1`. `self` after a
/// path's first segment is rustc's E0433.
#[test]
fn language_self_paths_name_the_current_module() {
    let source = r#"mod parts {
    pub mod badge {
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub enum Kind {
            Primary,
            Secondary,
        }

        impl Kind {
            pub fn weight(self) -> i64 {
                match self {
                    self::Kind::Primary => 1,
                    self::Kind::Secondary => 2,
                }
            }
        }

        pub struct Secondary;

        impl Secondary {
            pub fn weight(&self) -> i64 {
                self::Kind::Secondary.weight() * 10
            }
        }

        pub fn badge(text: &str) -> String {
            format!("[{text}]")
        }

        pub fn twice(text: &str) -> String {
            let one: self::Kind = self::Kind::Primary;
            format!("{}{} {}", self::badge(text), self::super::badge::badge(text), one.weight())
        }
    }
}

use self::parts::badge::{self as b, Kind};

fn label(kind: self::parts::badge::Kind) -> &'static str {
    match kind {
        self::parts::badge::Kind::Secondary => "secondary",
        b::Kind::Primary => "primary",
    }
}

fn unit(value: self::parts::badge::Secondary) -> i64 {
    match value {
        self::parts::badge::Secondary => value.weight() + 1,
    }
}

fn main() {
    let w = self::parts::badge::Secondary.weight();
    let s = self::parts::badge::badge("ab");
    println!(
        "{w} {s} {} {} {} {}",
        label(Kind::Primary),
        label(b::Kind::Secondary),
        unit(b::Secondary),
        self::parts::badge::twice("c")
    );
}
"#;
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    let evidence = rawr_runtime::diagnostic::Source::new("play.rs", source).unwrap();
    let unit = engine.parse_unit(source).unwrap();
    let ast = Compiler::new(&engine)
        .compile_unit(unit, evidence)
        .unwrap_or_else(|error| panic!("{error}"));
    engine
        .call_fn::<()>(&mut rawr_runtime::Scope::new(), &ast, "main", ())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        lines.lock().unwrap().as_str(),
        "20 [ab] primary secondary 21 [c][c] 1\n"
    );

    let misplaced =
        "mod parts { pub fn f() -> i64 { 1 } }\nfn main() { let _ = parts::self::f(); }\n";
    let unit = engine.parse_unit(misplaced).unwrap();
    let error = Compiler::new(&engine)
        .compile_unit(
            unit,
            rawr_runtime::diagnostic::Source::new("play.rs", misplaced).unwrap(),
        )
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`self` in paths can only be used in start position"),
        "{error}"
    );
}

#[test]
fn language_unit_pattern_matches_the_unit_value() {
    let value = run(r#"
        fn check(result: Result<(), String>) -> i64 {
            match result {
                Ok(()) => 1,
                Err(_) => 2,
            }
        }
        pub fn run() -> i64 {
            check(Ok(())) * 10 + check(Err("no".to_string()))
        }
        run()
    "#);
    assert_eq!(value, 12);
}

#[test]
fn language_float_exclusive_range_is_a_value() {
    // `a..b` of floats is Rust's `Range<f32>` or `Range<f64>`, a value
    // rand's `random_range` takes; integer ranges still iterate.
    let value = run(r#"
        fn half(width: f32) -> i64 {
            let _stars = (-width / 2.0)..(width / 2.0);
            1
        }
        pub fn run() -> i64 {
            let _size = 0.5..1.0;
            let mut n = half(1024.0);
            for i in 0..4 {
                n += i;
            }
            n
        }
        run()
    "#);
    assert_eq!(value, 7);
    let range = Compiler::new(&Engine::new())
        .eval::<rawr_runtime::Dynamic>("pub fn run() -> i64 { 0 } let r = 0.5..1.5; r")
        .unwrap();
    assert_eq!(
        range.try_cast::<std::ops::Range<rawr_runtime::FLOAT>>(),
        Some(0.5..1.5)
    );
    rejected("pub fn run() -> i64 { let _r = 0.5..1; 0 } run()");
}

/// A callable native code holds runs a new generation's body when it
/// rebinds by its stable identity (D553.5, D553.9 check 1): a named
/// function and a closure with the same captures do, and the closure stays
/// in its own generation once a closure written before it renumbers it, or
/// once its captures change.
#[cfg(feature = "rust-import")]
#[test]
fn language_held_callables_rebind_to_a_new_generation_by_stable_identity() {
    let generation = |source: &str| {
        let mut engine = Engine::new();
        engine.register_host_facade(style_facade()).unwrap();
        let engine = rawr_runtime::Shared::new(engine);
        let executable = Compiler::new(&engine)
            .compile_executable(source)
            .unwrap_or_else(|error| panic!("{error}"));
        let authority = crate::program::Authority::new(&engine, executable).unwrap();
        let items = authority.items().cloned().collect::<Vec<_>>();
        let program = rawr_runtime::island::shared(rawr_runtime::Shared::new(
            crate::reload::BoundCatalog::new(
                authority,
                rawr_runtime::Shared::new(rawr_runtime::host::runtime::Registry::new()),
            ),
        ));
        (program, items)
    };
    let (first, items) = generation(
        r#"
use ui::{Button, button};
fn shade(base: i64, pressed: bool) -> i64 { if pressed { base } else { 0 } }
pub fn view(k: i64) -> Button { button().style(move |base, pressed| shade(base, pressed) + k) }
"#,
    );
    let (edited, _) = generation(
        r#"
use ui::{Button, button};
fn shade(base: i64, pressed: bool) -> i64 { if pressed { base * 10 } else { 0 } }
pub fn view(k: i64) -> Button { button().style(move |base, pressed| shade(base, pressed) + k * 2) }
"#,
    );
    let (inserted, _) = generation(
        r#"
use ui::{Button, button};
fn shade(base: i64, pressed: bool) -> i64 { if pressed { base * 10 } else { 0 } }
pub fn view(k: i64) -> Button { button().style(|base, _| base).style(move |base, pressed| shade(base, pressed) + k * 2) }
"#,
    );
    let (recaptured, _) = generation(
        r#"
use ui::{Button, button};
fn shade(base: i64, pressed: bool) -> i64 { if pressed { base * 10 } else { 0 } }
pub fn view(j: i64) -> Button { button().style(move |base, pressed| shade(base, pressed) + j * 2) }
"#,
    );
    // What the first generation gave native code: `shade`, and the closure
    // with its capture `k = 3`.
    let item = |name: &str| {
        items
            .iter()
            .find(|item| item.key().name().starts_with(name))
            .unwrap_or_else(|| panic!("no `{name}`"))
            .clone()
    };
    let shade = item("shade");
    let closure = item("view{closure#").bind(vec![rawr_runtime::Dynamic::from(3_i64)]);
    let call = |program: &rawr_runtime::future::Program, function: &rawr_runtime::item::Value| {
        program
            .invoke(
                function,
                &mut [
                    rawr_runtime::Dynamic::from(5_i64),
                    rawr_runtime::Dynamic::from(true),
                ],
            )
            .unwrap()
            .as_int()
            .unwrap()
    };
    assert_eq!(call(&first, &shade), 5);
    assert_eq!(call(&first, &closure), 5 + 3);
    // A body edit: both run the new bodies, the closure with its capture.
    assert!(edited.rebinds(&shade, first.as_ref()));
    assert!(edited.rebinds(&closure, first.as_ref()));
    assert_eq!(call(&edited, &shade), 50);
    assert_eq!(call(&edited, &closure), 50 + 6);
    // A closure written before it renumbers it: it stays pinned, while the
    // named function still rebinds.
    assert!(inserted.rebinds(&shade, first.as_ref()));
    assert!(!inserted.rebinds(&closure, first.as_ref()));
    // A capture renamed: its fingerprint differs.
    assert!(!recaptured.rebinds(&closure, first.as_ref()));
}

#[test]
fn language_const_fn_is_a_function() {
    let value = run(r#"
        const fn double(x: i64) -> i64 { x * 2 }
        const SIZE: i64 = double(21);
        pub struct P { x: i64 }
        impl P {
            pub const fn new(x: i64) -> Self { P { x } }
        }
        pub const fn triple(x: i64) -> i64 { x * 3 }
        pub fn run() -> i64 {
            const fn local(x: i64) -> i64 { x - 1 }
            SIZE + P::new(5).x + triple(2) + local(1)
        }
        run()
    "#);
    assert_eq!(value, 42 + 5 + 6);
}

#[test]
fn language_use_imports_enum_variants() {
    // One file: the single-unit resolver.
    let value = run(r#"
        #[derive(Clone, Copy, PartialEq)]
        pub enum Op { Add, Sub, Scale(i64), Move { by: i64 } }
        use Op::*;
        use std::cmp::Ordering::{self, Greater};
        use std::cmp::Ordering::*;
        pub fn apply(op: Op, n: i64) -> i64 {
            match op {
                Add => n + 1,
                Sub => n - 1,
                Scale(k) => n * k,
                Move { by } => n + by,
            }
        }
        pub fn sign(o: Ordering) -> i64 {
            match o { Less => -1, Equal => 0, Greater => 1 }
        }
        pub fn run() -> i64 {
            let ops = vec![Add, Scale(10), Sub, Move { by: 100 }];
            let mut n = 0;
            for op in ops {
                n = apply(op, n);
            }
            let scales: Vec<Op> = vec![2, 3].into_iter().map(Scale).collect();
            n + sign(3.cmp(&1)) + sign(Less) + if scales[1] == Scale(3) { 1000 } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 109 + 1 - 1 + 1000);
    // A file with modules: the package resolver.
    let source = r#"mod shapes {
    #[derive(Debug, Clone, Copy)]
    pub enum Shape { Dot, Square(f64) }
    pub mod sides {
        use super::Shape::*;
        pub fn sides(s: super::Shape) -> i64 {
            match s { Dot => 0, Square(_) => 4 }
        }
    }
}

use shapes::Shape::*;
use self::shapes::sides::sides;

fn main() {
    println!("{:?} {} {}", Square(1.5), sides(Dot), sides(Square(2.0)));
}
"#;
    let lines = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = lines.clone();
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    let evidence = rawr_runtime::diagnostic::Source::new("play.rs", source).unwrap();
    let unit = engine.parse_unit(source).unwrap();
    let ast = Compiler::new(&engine)
        .compile_unit(unit, evidence)
        .unwrap_or_else(|error| panic!("{error}"));
    engine
        .call_fn::<()>(&mut rawr_runtime::Scope::new(), &ast, "main", ())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(lines.lock().unwrap().as_str(), "Square(1.5) 0 4\n");
    // A name that is no variant stays unknown, as in rustc.
    rejected(r#"pub enum K { A } use K::B; pub fn run() -> i64 { 0 } run()"#);
    // A turbofish on a name that is no value is an error, not a crash.
    let error = rejected(r#"pub fn run() -> i64 { let x = Nope::<i64>; 0 } run()"#);
    assert!(error.contains("Nope"), "{error}");
}

/// `write!` and `writeln!` into a `String` through `std::fmt::Write`: a
/// local, `&mut s`, a field, an element and a `&mut String` parameter, each
/// returning a `fmt::Result`.
#[test]
fn language_write_into_a_string() {
    assert_eq!(
        printed(
            r#"
use std::fmt::{self, Write};
struct Log { buf: String }
impl Log {
    fn add(&mut self, n: i32) { writeln!(self.buf, "n={n}").unwrap(); }
}
fn fill(out: &mut String, k: u8) -> fmt::Result {
    write!(out, "[{k:02}]")?;
    writeln!(out)?;
    Ok(())
}
fn main() {
    let mut s = String::new();
    write!(s, "{}-{}", 1, 2).unwrap();
    writeln!(s, " end").unwrap();
    write!(&mut s, "{:>4}", 7).unwrap();
    let _ = write!(s, ".");
    println!("{s:?}");
    let mut l = Log { buf: String::new() };
    l.add(1);
    print!("{}", l.buf);
    let mut t = String::from("x");
    println!("{} {t:?}", fill(&mut t, 3).is_ok());
    let mut v = vec![String::new()];
    write!(v[0], "{}", 9).unwrap();
    println!("{v:?}");
}
main();
"#
        ),
        "\"1-2 end\\n   7.\"\nn=1\ntrue \"x[03]\\n\"\n[\"9\"]\n"
    );
}

/// `std::cell::Cell`: a value copied in and out through `&self`, as a field
/// too, with `Debug` naming it `Cell`. Cloning a struct that holds a cell
/// is refused, since the copy would share the cell.
#[test]
fn language_cell_changes_through_a_shared_reference() {
    assert_eq!(
        printed(
            r#"
use std::cell::Cell;
#[derive(Debug, Default)]
struct Counter { hits: Cell<u32>, name: String }
impl Counter {
    fn hit(&self) { self.hits.set(self.hits.get() + 1); }
}
fn bump(c: &Cell<i32>) { c.set(c.get() * 2); }
fn main() {
    let c = Counter { hits: Cell::new(0), name: "x".to_string() };
    c.hit();
    c.hit();
    println!("{} {:?}", c.hits.get(), c);
    let t: Cell<i32> = Cell::new(4);
    bump(&t);
    println!("{} {}", t.take(), t.get());
    let a = Cell::new(1);
    let b = Cell::new(2);
    a.swap(&b);
    let d = a.clone();
    d.set(5);
    println!("{} {} {} {}", a.get(), b.get(), d.get(), a == Cell::new(2));
    let s = std::cell::Cell::new(String::from("hi"));
    let old = s.replace(String::from("yo"));
    println!("{} {}", old, s.into_inner());
}
main();
"#
        ),
        "2 Counter { hits: Cell { value: 2 }, name: \"x\" }\n8 0\n2 1 5 true\nhi yo\n"
    );
    let error = rejected(
        r#"
use std::cell::Cell;
#[derive(Clone)]
struct Pair { a: Cell<i32> }
fn main() { let p = Pair { a: Cell::new(1) }; let q = p.clone(); }
main();
0
"#,
    );
    assert!(error.contains("contains a `Cell` or `RefCell`"), "{error}");
}

/// `Box<dyn Iterator<Item = T>>` is Rawr's iterator of `T`, as `impl
/// Iterator` is: a value, a return type and a struct field, with adapters,
/// `next` on a local and on a field, and `for`.
#[test]
fn language_a_boxed_dyn_iterator_is_an_iterator() {
    assert_eq!(
        printed(
            r#"
fn evens(n: i32) -> Box<dyn Iterator<Item = i32>> {
    Box::new((0..n).filter(|x| x % 2 == 0))
}
struct Wrap { inner: Box<dyn Iterator<Item = i32>> }
impl Wrap {
    fn pull(&mut self) -> Option<i32> { self.inner.next() }
}
fn main() {
    let total: i32 = evens(10).map(|x| x * 10).sum();
    println!("{:?} {total}", evens(7).collect::<Vec<_>>());
    let mut it: Box<dyn Iterator<Item = i32>> = Box::new(vec![5, 6, 7].into_iter());
    println!("{:?}", it.next());
    for x in it { println!("rest {x}"); }
    let mut w = Wrap { inner: Box::new(vec![1, 2].into_iter().map(|x| x + 1)) };
    println!("{:?} {:?} {:?}", w.pull(), w.pull(), w.pull());
}
main();
"#
        ),
        "[0, 2, 4, 6] 200\nSome(5)\nrest 6\nrest 7\nSome(2) Some(3) None\n"
    );
}

/// `Box<dyn std::error::Error>`: `?` boxes a crate error, a std parse error
/// and a `String`, as do `Err(Box::new(e))` and `Err("text".into())` in
/// either arm of an `if`; `{e}`, `{e:?}`, `to_string` and `source` print
/// and answer as Rust's.
#[test]
fn language_box_dyn_error_holds_any_error() {
    assert_eq!(
        printed(
            r#"
use std::error::Error;
use std::fmt;
#[derive(Debug)]
enum AppErr { Bad(u8), Worse { code: i32 } }
impl fmt::Display for AppErr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            AppErr::Bad(n) => write!(f, "bad {n}"),
            AppErr::Worse { code } => write!(f, "worse {code}"),
        }
    }
}
impl Error for AppErr {}
fn check(n: i32) -> Result<i32, AppErr> {
    if n > 10 { Err(AppErr::Worse { code: n }) } else if n < 0 { Err(AppErr::Bad(1)) } else { Ok(n) }
}
fn run(s: &str) -> Result<i32, Box<dyn Error + Send + Sync>> {
    let x: f64 = s.parse()?;
    let n = check(x as i32)?;
    let words: Result<i32, String> = if n == 4 { Err("four".to_string()) } else { Ok(n) };
    Ok(words? * 2)
}
fn boxed(n: i32) -> Result<(), Box<dyn std::error::Error>> {
    if n == 0 { Err(Box::new(AppErr::Bad(0))) } else { Err("plain".into()) }
}
fn main() {
    for s in ["2", "x", "11", "4"] {
        match run(s) {
            Ok(v) => println!("ok {v}"),
            Err(e) => println!("{e} | {e:?} | {} | {}", e.to_string(), e.source().is_none()),
        }
    }
    let e = boxed(0).unwrap_err();
    println!("{e} {e:?} {:?}", boxed(1).map_err(|e| e.to_string()));
}
main();
"#
        ),
        "ok 4\n\
         invalid float literal | ParseFloatError { kind: Invalid } | invalid float literal | true\n\
         worse 11 | Worse { code: 11 } | worse 11 | true\n\
         four | \"four\" | four | true\n\
         bad 0 Bad(0) Err(\"plain\")\n"
    );
}

/// `std::collections::VecDeque` is Rawr's `Vec` with a deque's
/// `push_front`, `pop_front`, `push_back`, `pop_back`, `front` and `back`,
/// as a local, a field, a parameter and a collect target.
#[test]
fn language_vec_deque_is_a_vec_with_a_front() {
    assert_eq!(
        printed(
            r#"
use std::collections::VecDeque;
struct Queue { items: VecDeque<String> }
fn fill(q: &mut VecDeque<i32>, n: i32) { for i in 0..n { q.push_back(i); } }
fn main() {
    let mut q = Queue { items: VecDeque::new() };
    q.items.push_back("a".to_string());
    q.items.push_front("z".to_string());
    let first = q.items.pop_front();
    println!("{:?} {:?}", first, q.items);
    let mut d = VecDeque::with_capacity(4);
    fill(&mut d, 4);
    d[0] = 100;
    let back = d.pop_back();
    println!("{d:?} {:?} {:?} {:?}", d.front(), d.back(), back);
    let e: std::collections::VecDeque<char> = "abc".chars().collect();
    println!("{:?} {}", e.iter().rev().collect::<String>(), e.contains(&'b'));
    let mut f: VecDeque<u8> = VecDeque::new();
    println!("{:?}", f.pop_front());
    f.extend(vec![1, 2]);
    let all: Vec<u8> = f.drain(..).collect();
    println!("{all:?} {}", f.is_empty());
}
main();
"#
        ),
        "Some(\"z\") [\"a\"]\n[100, 1, 2] Some(100) Some(2) Some(3)\n\"cba\" true\nNone\n[1, 2] true\n"
    );
}

/// `VecDeque`'s own `remove` (an `Option`), `swap_remove_back`,
/// `swap_remove_front`, `rotate_left`, `rotate_right`, `range`,
/// `as_slices` and `make_contiguous` run on rawr's array, with std's
/// panic and borrows: `make_contiguous`'s slice holds the deque mutably.
#[test]
fn language_vec_deque_runs_its_own_methods() {
    assert_eq!(
        printed(
            r#"
use std::collections::VecDeque;
fn main() {
    let mut d: VecDeque<i32> = (1..=6).collect();
    println!("{:?} {:?}", d.remove(1), d.remove(10));
    d.rotate_left(2);
    println!("{d:?}");
    d.rotate_right(1);
    println!("{d:?}");
    println!("{:?}", d.swap_remove_back(0));
    println!("{d:?}");
    println!("{:?} {:?}", d.swap_remove_front(2), d.swap_remove_front(9));
    println!("{d:?}");
    let total: i32 = d.range(1..).sum();
    println!("{total} {:?}", d.range(..2).collect::<Vec<_>>());
    let (front, back) = d.as_slices();
    println!("{} {}", front.len() + back.len(), front.iter().chain(back).count());
    d.push_front(9);
    d.make_contiguous().sort();
    let all = d.make_contiguous();
    println!("{all:?}");
    println!("{d:?}");
    let mut names: VecDeque<String> = VecDeque::new();
    names.push_back("a".to_string());
    names.push_back("b".to_string());
    names.rotate_left(1);
    let first = names.remove(0);
    println!("{first:?} {names:?}");
}
main();
"#
        ),
        "Some(2) None\n[4, 5, 6, 1, 3]\n[3, 4, 5, 6, 1]\nSome(3)\n[1, 4, 5, 6]\nSome(5) None\n\
         [4, 1, 6]\n7 [4, 1]\n3 3\n[1, 4, 6, 9]\n[1, 4, 6, 9]\nSome(\"b\") [\"a\"]\n"
    );
    let error = rejected(
        "use std::collections::VecDeque;\n\
         pub fn run() -> i64 { let mut d: VecDeque<i64> = VecDeque::new(); d.rotate_right(1); 0 }\n\
         run()",
    );
    assert!(
        error.contains("assertion failed: n <= self.len()"),
        "{error}"
    );
    // The slice `make_contiguous` lends, the iterators `range` and
    // `drain` make, each held past a change of the deque.
    for (held, code) in [
        (
            "let all = d.make_contiguous(); d.push_back(1); all.len()",
            "E0499",
        ),
        ("let r = d.range(..); d.push_back(1); r.count()", "E0502"),
        ("let r = d.drain(..); d.push_back(1); r.count()", "E0499"),
    ] {
        let error = rejected(&format!(
            "use std::collections::VecDeque;\n\
             pub fn run() -> i64 {{ let mut d: VecDeque<i64> = VecDeque::new(); {held} as i64 }}\n\
             run()"
        ));
        assert!(error.contains(code), "{held}: {error}");
    }
}

/// A program's impls of one trait for `[T]` and for `Vec<T>` are two
/// impls, as in Rust: a `Vec` finds its own first, then its slice's through
/// `Deref`, and a slice finds only its own (an impl for `Vec<T>` on a
/// `&[T]` is rustc's E0599).
#[test]
fn language_slice_and_vec_impls_are_each_their_own() {
    assert_eq!(
        printed(
            r#"
trait Total { fn total(&self) -> i64; }
trait Named { fn name() -> &'static str; }
impl Total for [i64] {
    fn total(&self) -> i64 { self.iter().sum() }
}
impl Total for Vec<i64> {
    fn total(&self) -> i64 { 100 + self.len() as i64 }
}
impl Named for Vec<i64> {
    fn name() -> &'static str { "vec" }
}
trait Head { fn head(&self) -> Option<&i64>; }
impl Head for [i64] {
    fn head(&self) -> Option<&i64> { self.first() }
}
fn sum_of<T: Total>(t: &T) -> i64 { t.total() }
fn main() {
    let v = vec![1, 2, 3];
    let s: &[i64] = &v;
    println!("{} {} {}", v.total(), s.total(), v[..2].total());
    println!("{} {:?} {:?}", (&v[1..]).total(), v.head(), s[2..].head());
    println!("{} {}", <Vec<i64> as Named>::name(), sum_of(&v));
}
main();
"#
        ),
        "103 6 3\n5 Some(1) Some(3)\nvec 103\n"
    );
    let error = Compiler::new(&Engine::new())
        .compile(
            "trait Total { fn total(&self) -> i64; }\n\
             impl Total for Vec<i64> { fn total(&self) -> i64 { self.len() as i64 } }\n\
             fn main() { let v = vec![1, 2]; let s: &[i64] = &v; println!(\"{}\", s.total()); }\n\
             main();",
        )
        .map(|_| ())
        .expect_err("rustc refuses an impl for `Vec<T>` on a `&[T]`")
        .to_string();
    assert!(
        error.contains("no method named `total` found for `&[i64]`"),
        "{error}"
    );
}

#[test]
fn language_mut_ref_outputs_borrow_their_receiver() {
    let value = run_string(
        r#"
        #[derive(Debug)]
        struct Inner { v: Vec<i64>, x: i64 }
        impl Inner {
            fn add(&mut self, n: i64) { self.v.push(n); }
        }
        struct Counter { counts: Vec<i64>, name: String, inner: Inner, calls: i64 }
        impl Counter {
            fn slot(&mut self, i: usize) -> &mut i64 { &mut self.counts[i] }
            fn name_mut(&mut self) -> &mut String { &mut self.name }
            fn inner_mut(&mut self) -> &mut Inner { &mut self.inner }
            fn last(&mut self) -> Option<&mut i64> { self.counts.last_mut() }
            fn find(&mut self, n: i64) -> Option<&mut i64> {
                self.counts.iter_mut().find(|x| **x == n)
            }
            fn pick(&mut self, first: bool) -> &mut i64 {
                if first { &mut self.counts[0] } else { self.slot(1) }
            }
            fn next(&mut self) -> &mut i64 {
                self.calls += 1;
                match self.calls % 2 { 0 => &mut self.counts[0], _ => &mut self.inner.x }
            }
            fn push(&mut self, n: i64) -> &mut Self { self.counts.push(n); self }
        }
        fn biggest(v: &mut Vec<i64>) -> &mut i64 {
            let mut idx = 0;
            for i in 0..v.len() { if v[i] > v[idx] { idx = i; } }
            &mut v[idx]
        }
        fn bump(x: &mut i64) { *x += 100; }
        pub fn run() -> String {
            let mut c = Counter {
                counts: vec![0, 0, 0],
                name: String::from("c"),
                inner: Inner { v: Vec::new(), x: 0 },
                calls: 0,
            };
            *c.slot(1) += 5;
            c.name_mut().push_str("ount");
            c.inner_mut().add(3);
            c.inner_mut().x = 4;
            if let Some(l) = c.last() { *l = 9; }
            if let Some(f) = c.find(5) { *f += 1; }
            let r = c.slot(0);
            *r = 7;
            *r += 1;
            *c.pick(false) *= 2;
            bump(c.slot(2));
            *c.next() += 10;
            *c.next() += 20;
            c.push(1).push(2);
            let mut v = vec![3, 8, 2];
            *biggest(&mut v) = 0;
            format!("{:?} {} {:?} {} {:?}", c.counts, c.name, c.inner, c.calls, v)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[28, 12, 109, 1, 2] count Inner { v: [3], x: 14 } 2 [3, 0, 2]"
    );
    let error = rejected(
        r#"
        struct S { v: Vec<i64> }
        impl S { fn all(&mut self) -> Vec<&mut i64> { Vec::new() } }
        pub fn run() -> i64 { 0 } run()
    "#,
    );
    assert!(error.contains("not supported in Rawr yet"), "{error}");
}

#[test]
fn language_mut_borrows_of_a_tuples_members_are_apart() {
    let value = run(r#"
        struct S { pair: (i64, i64) }
        fn two(a: &mut i64, b: &mut i64) { *a += 1; *b += 10; }
        pub fn run() -> i64 {
            let mut pair = (1, 2);
            std::mem::swap(&mut pair.0, &mut pair.1);
            let mut s = S { pair: (3, 4) };
            std::mem::swap(&mut s.pair.0, &mut s.pair.1);
            two(&mut s.pair.0, &mut s.pair.1);
            pair.0 * 10000 + pair.1 * 1000 + s.pair.0 * 10 + s.pair.1
        }
        run()
    "#);
    assert_eq!(value, 20000 + 1000 + 50 + 13);
    let error = rejected(
        "pub fn run() -> i64 { let mut a = [1, 2]; std::mem::swap(&mut a[0], &mut a[1]); a[0] } \
         run()",
    );
    assert!(error.contains("E0499"), "{error}");
    let error = rejected(
        "pub fn run() -> i64 { let mut p = (1, 2); std::mem::swap(&mut p.0, &mut p.0); p.0 } run()",
    );
    assert!(error.contains("E0499"), "{error}");
}

/// Two `&mut` borrows of fields below a `&mut` local that a runtime local
/// of its own holds where it refers to, as one given a new borrow later
/// or a lent borrow of a class-held value (`let internal =
/// tree.state.downcast_mut()` in iced_widget's `ComboBox::overlay`), are
/// apart as the fields are (E0499).
#[test]
fn language_mut_borrows_of_two_fields_through_a_selected_local_are_apart() {
    let value = run(r#"
        struct S { x: i64, y: i64 }
        fn two(a: &mut i64, b: &mut i64) { *a += 1; *b += 10; }
        pub fn run() -> i64 {
            let mut first = S { x: 1, y: 2 };
            let mut second = S { x: 3, y: 4 };
            let mut r = &mut first;
            two(&mut r.x, &mut r.y);
            r = &mut second;
            two(&mut r.x, &mut r.y);
            first.x * 1000 + first.y * 100 + second.x * 10 + second.y
        }
        run()
    "#);
    assert_eq!(value, 2000 + 1200 + 40 + 14);
    let error = rejected(
        "struct S { x: i64 } fn two(a: &mut i64, b: &mut i64) { *a += *b; } \
         pub fn run() -> i64 { let mut s = S { x: 1 }; let mut t = S { x: 2 }; \
         let mut r = &mut s; two(&mut r.x, &mut r.x); r = &mut t; r.x } run()",
    );
    assert!(error.contains("E0499"), "{error}");
}

/// A `&mut` a struct's field holds, bound by a pattern that takes the
/// struct apart, is stored in another struct as it is, as iced_widget's
/// `List::new` takes `Menu`'s `hovered_option` by `let Menu { .. } = menu`
/// and builds `List { hovered_option, .. }`.
#[test]
fn language_a_stored_mut_borrow_taken_out_of_a_struct_is_stored_again() {
    let value = run(r#"
        struct Menu<'a> { hovered: &'a mut Option<usize>, count: u8 }
        struct List<'a> { hovered: &'a mut Option<usize> }
        fn listed<'a>(menu: Menu<'a>) -> List<'a> {
            let Menu { hovered, count } = menu;
            *hovered = Some(count as usize);
            List { hovered }
        }
        pub fn run() -> i64 {
            let mut hovered = None;
            let list = listed(Menu { hovered: &mut hovered, count: 2 });
            *list.hovered = list.hovered.map(|at| at + 1);
            hovered.unwrap() as i64
        }
        run()
    "#);
    assert_eq!(value, 3);
}

/// A path whose first segment a `use` binds to a module named as a
/// primitive type is the primitive type where the module lacks the rest,
/// as rustc resolves it: iced_widget's `List::layout` writes `use
/// std::f32;` and then `f32::from(text_line_height)`.
#[test]
fn language_a_module_named_as_a_primitive_falls_back_to_the_type() {
    let value = run(r#"
        struct Pixels(f32);
        impl From<Pixels> for f32 { fn from(pixels: Pixels) -> f32 { pixels.0 } }
        pub fn run() -> i64 {
            use std::f32;
            let height = f32::from(Pixels(2.5)) + f32::from(3u8);
            (height * 2.0) as i64 + f32::MAX.is_finite() as i64
        }
        run()
    "#);
    assert_eq!(value, 12);
}

#[test]
fn language_circle_std_string_and_vec_methods() {
    // `rsplitn`, `String::retain`, `Vec::capacity` and the chunk methods
    // give rustc's results.
    let value = run_string(
        r#"
        pub fn run() -> String {
            let parts: Vec<&str> = "a,b,c,d".rsplitn(2, ',').collect();
            let mut s = String::from("héllo wörld");
            s.retain(|c| c.is_ascii() && c != 'l');
            let mut v: Vec<i32> = Vec::with_capacity(3);
            let reserved = v.capacity();
            for i in 0..4 { v.push(i); }
            let exact: Vec<&[i32]> = v.chunks_exact(3).collect();
            let back: Vec<&[i32]> = v.rchunks(3).collect();
            format!("{:?} {s} {reserved} {} {:?} {:?}", parts, v.capacity(), exact, back)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        r#"["d", "a,b,c"] ho wrd 3 6 [[0, 1, 2]] [[1, 2, 3], [0]]"#
    );
    let refused =
        rejected("fn cap(v: &Vec<i64>) -> usize { v.capacity() } pub fn run() -> i64 { 0 } run()");
    assert!(refused.contains("`capacity()`"), "{refused}");
}

/// `Vec::reserve` and `reserve_exact` make room that `capacity()` reads
/// back, on a local, a field and a `Vec` behind `&mut`; rustc prints the
/// same `10 1 31 31 [1, 2, 3]`.
#[test]
fn language_vec_reserve_makes_room_capacity_reads_back() {
    let value = run_string(
        r#"
        struct Holder { items: Vec<i64> }

        pub fn run() -> String {
            let mut v: Vec<i64> = Vec::new();
            v.reserve(10);
            let reserved = v.capacity();
            v.push(1);
            v.reserve_exact(30);
            let exact = v.capacity();
            v.reserve(2);
            let mut holder = Holder { items: vec![1, 2, 3] };
            holder.items.reserve(5);
            let items = &mut holder.items;
            items.reserve_exact(1);
            format!("{reserved} {} {exact} {} {:?}", v.len(), v.capacity(), holder.items)
        }
        run()
    "#,
    );
    assert_eq!(value, "10 1 31 31 [1, 2, 3]");
}

/// `f64::total_cmp` and `f32::total_cmp` order by IEEE 754's total order,
/// through a borrowed receiver and as a sort's comparator: rustc prints
/// `Less Greater Equal [NaN, -inf, -0.0, 0.0, 1.0, 3.0, NaN] Equal Less`.
#[test]
fn language_float_total_cmp_orders_every_value() {
    let value = run_string(
        r#"
        pub fn run() -> String {
            let (a, b) = (1.5f64, 2.5f64);
            let borrowed = &a;
            let mut v = vec![3.0f64, f64::NAN, -0.0, 0.0, -f64::NAN, 1.0, f64::NEG_INFINITY];
            v.sort_by(|a, b| a.total_cmp(b));
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?}",
                borrowed.total_cmp(&b),
                b.total_cmp(&a),
                a.total_cmp(&a),
                v,
                1.0f32.total_cmp(&1.0),
                (-0.0f32).total_cmp(&0.0),
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Less Greater Equal [NaN, -inf, -0.0, 0.0, 1.0, 3.0, NaN] Equal Less"
    );
}

/// A method returns a `&mut` that a `match` on `&mut self.state` binds, or
/// a `ref mut` binding of `self.state`, as iced's widget trees hand out
/// their state: the binding is a part below the receiver, and a write
/// through the returned reference changes it. rustc gives 42, 5 and 14.
#[test]
fn language_a_mut_binding_of_a_match_on_a_field_of_self_is_returned() {
    let value = run(r#"
        enum State { Idle, Busy(i64), Named { count: i64 } }
        struct Widget { state: State, spare: i64 }
        impl Widget {
            fn slot(&mut self) -> &mut i64 {
                match &mut self.state {
                    State::Busy(n) => n,
                    State::Named { count } => count,
                    State::Idle => &mut self.spare,
                }
            }
            fn by_ref(&mut self) -> Option<&mut i64> {
                match self.state {
                    State::Busy(ref mut n) => Some(n),
                    _ => None,
                }
            }
        }
        pub fn run() -> i64 {
            let mut widget = Widget { state: State::Busy(1), spare: 0 };
            *widget.slot() += 40;
            *widget.by_ref().unwrap() += 1;
            let busy = match widget.state { State::Busy(n) => n, _ => 0 };
            widget.state = State::Idle;
            *widget.slot() += 5;
            let mut widgets = vec![Widget { state: State::Named { count: 7 }, spare: 0 }];
            *widgets[0].slot() *= 2;
            let named = match widgets[0].state { State::Named { count } => count, _ => 0 };
            busy * 10000 + widget.spare * 100 + named
        }
        run()
    "#);
    assert_eq!(value, 420514);
}

/// `&mut *b` of a `Box` place lends the boxed value where it is: a local
/// `Box<C>`, a `Box<dyn Trait>` local, and a struct's `Box<dyn Trait>`
/// field a method lends as `&mut *self.widget`, as iced's `Element` lends
/// its widget. rustc gives 10, 1, 6 and 2.
#[test]
fn language_a_mut_borrow_of_a_deref_box_place_lends_its_value() {
    let value = run(r#"
        trait Widget { fn bump(&mut self) -> i64; }
        struct Counter { n: i64 }
        impl Widget for Counter {
            fn bump(&mut self) -> i64 { self.n += 1; self.n }
        }
        struct Element { widget: Box<dyn Widget> }
        impl Element {
            fn widget_mut(&mut self) -> &mut dyn Widget { &mut *self.widget }
        }
        pub fn run() -> i64 {
            let mut boxed = Box::new(Counter { n: 9 });
            let counter = &mut *boxed;
            counter.n += 1;
            let mut element = Element { widget: Box::new(Counter { n: 0 }) };
            let lent = &mut *element.widget;
            let first = lent.bump();
            let mut object: Box<dyn Widget> = Box::new(Counter { n: 5 });
            let borrowed = &mut *object;
            let sixth = borrowed.bump();
            boxed.n * 1000 + first * 100 + sixth * 10 + element.widget_mut().bump()
        }
        run()
    "#);
    assert_eq!(value, 10162);
}

/// A derived `Default` of a struct with a field of a generic struct's
/// instance, as iced's layout node's `size: Size<f32>`, is each field's
/// default at the instance's arguments, called directly or through a
/// generic `T::default()`. rustc prints the same text.
#[test]
fn language_a_derived_default_with_a_generic_structs_instance_field() {
    let value = run_string(
        r#"
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        struct Size<T = f32> { width: T, height: T }
        #[derive(Debug, Default)]
        struct Node { size: Size<f32>, count: Size<i64>, children: Vec<Node> }
        fn made<T: Default>() -> T { T::default() }
        pub fn run() -> String {
            let node = Node::default();
            let generic: Node = made();
            format!("{node:?} {}", generic.count.width)
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "Node { size: Size { width: 0.0, height: 0.0 }, count: Size { width: 0, height: 0 }, \
         children: [] } 0"
    );
}

#[test]
fn language_circle_std_debug_specs_reach_each_leaf() {
    // A `{:?}` width, precision, sign or `x?` applies to each number
    // inside, as Rust's derives pass the formatter down; strings ignore it.
    let value = run_string(
        r#"
        #[derive(Debug)]
        struct P { a: i32, b: &'static str, f: f32 }
        pub fn run() -> String {
            let p = P { a: -1, b: "q", f: 0.1 };
            format!(
                "[{:>8?}] [{:<5?}] [{:x?}] [{:X?}] [{:4?}] [{:.2?}] [{:#6?}] {:?}",
                Some(1), (1, "ab"), vec![10, 255], p, p, Some(1.5), Some(1), vec![0.1f32]
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        "[Some(       1)] [(1    , \"ab\")] [[a, ff]] [P { a: FFFFFFFF, b: \"q\", f: 0.1 }] \
         [P { a:   -1, b: \"q\", f:  0.1 }] [Some(1.50)] [Some(\n         1,\n)] [0.1]"
    );
}

#[test]
fn language_circle_std_float_constants_and_rc_counts() {
    let value = run_string(
        r#"
        pub fn run() -> String {
            format!(
                "{} {} {:?} {} {} {} {}",
                f64::MIN_POSITIVE, f32::EPSILON, f64::EPSILON, f64::INFINITY,
                f32::NEG_INFINITY, f64::NAN.is_nan(), f32::MAX
            )
        }
        run()
    "#,
    );
    assert_eq!(
        value,
        format!(
            "{} {} {:?} {} {} {} {}",
            f64::MIN_POSITIVE,
            f32::EPSILON,
            f64::EPSILON,
            f64::INFINITY,
            f32::NEG_INFINITY,
            f64::NAN.is_nan(),
            f32::MAX
        )
    );
    // An `Rc` counts its pointers (D712.2); an `Rc` function std has and
    // rawr doesn't run yet is the not-yet error (D712.1).
    let counted = run(
        "use std::rc::Rc; pub fn run() -> i64 { let a = Rc::new(1); let _b = a.clone(); Rc::strong_count(&a) as i64 } run()",
    );
    assert_eq!(counted, 2);
    let refused = rejected(
        "use std::rc::Rc; pub fn run() -> i64 { let a = Rc::new(1); let p = Rc::as_ptr(&a); 0 } run()",
    );
    assert!(
        refused.contains("rawr doesn't run `Rc::as_ptr` yet"),
        "{refused}"
    );
}

#[test]
fn language_circle_std_size_of_and_sleep() {
    let value = run(r#"
        use std::thread;
        use std::time::Duration;
        pub fn run() -> i64 {
            let x = 5;
            let c = 'c';
            thread::sleep(Duration::from_millis(1));
            std::thread::sleep(Duration::ZERO);
            (std::mem::size_of_val(&x) * 1000 + size_of::<[u16; 3]>() * 100
                + std::mem::size_of_val(&c) * 10 + std::mem::size_of::<()>()) as i64
        }
        run()
    "#);
    assert_eq!(value, 4640);
    let refused = rejected(
        "pub fn run() -> i64 { let s = String::new(); std::mem::size_of_val(&s) as i64 } run()",
    );
    assert!(refused.contains("size_of_val"), "{refused}");
}

#[test]
fn a_trait_impl_for_every_callable_of_a_signature_runs_on_functions_and_closures() {
    let value = run(r#"
        trait View<S> { fn view(&self, state: &S) -> i64; }
        impl<S, T> View<S> for T where T: Fn(&S) -> i64 {
            fn view(&self, state: &S) -> i64 { self(state) * 10 }
        }
        trait Update<S, M> { fn update(&self, state: &mut S, message: M) -> Vec<M>; }
        impl<S, M, C, T> Update<S, M> for T where T: Fn(&mut S, M) -> C, C: Into<Vec<M>> {
            fn update(&self, state: &mut S, message: M) -> Vec<M> { self(state, message).into() }
        }
        fn double(x: &i64) -> i64 { x * 2 }
        fn through(view: fn(&i64) -> i64) -> i64 { view.view(&4) }
        fn bump(state: &mut i64, by: i64) -> Vec<i64> { *state += by; vec![by] }
        fn drive(update: fn(&mut i64, i64) -> Vec<i64>, state: &mut i64) -> Vec<i64> {
            update.update(state, 1000)
        }
        pub fn run() -> i64 {
            let plus = |x: &i64| *x + 1;
            let mut state = 0;
            let sent = drive(bump, &mut state);
            double.view(&1) + plus.view(&2) + through(plus) + state + sent.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 20 + 30 + 50 + 1000 + 1);
}

#[test]
fn a_bound_on_a_callable_parameter_fixes_what_its_blanket_impl_leaves_open() {
    let value = run_string(
        r#"
        trait Widget<M> { fn label(&self) -> String; }
        struct Text(String);
        impl<M> Widget<M> for Text { fn label(&self) -> String { self.0.clone() } }
        trait ViewFn<'a, S, M> { fn view(&self, state: &'a S) -> impl Widget<M> + 'a; }
        impl<'a, T, S, M, W> ViewFn<'a, S, M> for T
        where T: Fn(&'a S) -> W, S: 'static, M: 'static, W: Widget<M> + 'a {
            fn view(&self, state: &'a S) -> impl Widget<M> + 'a { self(state) }
        }
        fn shown(n: &i64) -> Text { Text(format!("n{n}")) }
        fn run_it<V: for<'a> ViewFn<'a, i64, ()>>(view: V) -> String { let s = 5; view.view(&s).label() }
        fn run_lifted<S: Default + 'static, M>(view: impl for<'a> ViewFn<'a, S, M> + 'static) -> String {
            let s = S::default();
            let widget = view.view(&s);
            widget.label()
        }
        pub fn run() -> String { run_it(shown) + &run_lifted::<i64, ()>(shown) }
        run()
    "#,
    );
    assert_eq!(value, "n5n0");
}

#[test]
fn two_traits_of_one_name_in_two_modules_each_call_their_own_blanket_impl() {
    let value = run_string(
        r#"
        mod shown {
            pub trait View<S> { fn view(&self, state: &S) -> String; }
            impl<S, T> View<S> for T where T: Fn(&S) -> i64 {
                fn view(&self, state: &S) -> String { format!("shown {}", self(state)) }
            }
        }
        mod counted {
            pub trait View<S> { fn view(&self, state: &S) -> String; }
            impl<S, T> View<S> for T where T: Fn(&S) -> i64 {
                fn view(&self, state: &S) -> String { format!("counted {}", self(state) * 10) }
            }
            pub fn through(view: impl View<i64>) -> String { view.view(&3) }
        }
        fn double(n: &i64) -> i64 { n * 2 }
        fn first() -> String { use shown::View; double.view(&1) }
        fn second() -> String { use counted::View; double.view(&2) }
        pub fn run() -> String {
            format!("{} {} {}", first(), second(), counted::through(double))
        }
        run()
    "#,
    );
    assert_eq!(value, "shown 2 counted 40 counted 60");
}

#[test]
fn option_flatten_gives_the_inner_option() {
    let value = run_string(
        r#"
        pub fn run() -> String {
            let pressed = |hit: bool, message: Option<i64>| hit.then(|| message).flatten();
            format!("{:?} {:?} {:?}", pressed(true, Some(4)), pressed(true, None), pressed(false, Some(4)))
        }
        run()
    "#,
    );
    assert_eq!(value, "Some(4) None None");
    let error = rejected("pub fn run() -> i64 { Some(1i64).flatten().unwrap_or(0) } run()");
    assert!(error.contains("flatten"), "{error}");
}

#[test]
fn a_unit_pattern_parameter_and_a_trait_after_an_impl_fn_type_parse() {
    let value = run_string(
        r#"
        trait Marker {}
        impl<T> Marker for T {}
        struct Task(i64);
        impl From<()> for Task { fn from((): ()) -> Self { Task(7) } }
        fn twice(f: impl Fn(i64) -> i64 + Marker) -> i64 { f(f(1)) }
        pub fn run() -> String { format!("{} {}", Task::from(()).0, twice(|n| n * 3)) }
        run()
    "#,
    );
    assert_eq!(value, "7 9");
}

#[test]
fn std_any_type_name_spells_a_known_type_as_rustc_does() {
    let value = run_string(
        r#"
        use std::any::type_name;
        struct Point<T>(T);
        pub fn run() -> String {
            let _ = Point(1u8).0;
            [
                type_name::<i32>(),
                std::any::type_name::<&str>(),
                type_name::<Vec<Option<String>>>(),
                type_name::<(bool, [u8; 2])>(),
                type_name::<Point<u8>>(),
            ]
            .join(" | ")
        }
        run()
    "#,
    );
    let (std, point) = value.rsplit_once(" | ").expect("five names");
    assert_eq!(
        std,
        "i32 | &str | alloc::vec::Vec<core::option::Option<alloc::string::String>> | (bool, [u8; 2])"
    );
    assert!(point.ends_with("::Point<u8>"), "{point}");
}

#[test]
fn language_circle_std_char_ranges_iterate() {
    let value = run_string(
        r#"
        pub fn run() -> String {
            let letters: String = ('a'..='e').collect();
            let back: String = ('x'..'z').rev().collect();
            let mut looped = String::new();
            for c in 'p'..='r' { looped.push(c); }
            let c = 'm';
            format!(
                "{letters} {back} {looped} {} {} {} {}",
                ('a'..='z').contains(&c), ('a'..'m').contains(&c),
                ('a'..='z').count(), (0..10).contains(&10)
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "abcde yx pqr true false 26 false");
}

#[test]
fn language_circle_std_nul_escapes() {
    let value = run_string(
        r#"
        pub fn run() -> String {
            let s = "a\0b";
            format!("{:?} {} {:?} {:?} {}", s, s.len(), '\0', "\u{0}", '\0' as u32)
        }
        run()
    "#,
    );
    assert_eq!(value, r#""a\0b" 3 '\0' "\0" 0"#);
}

#[test]
fn language_circle_std_source_macros() {
    let value = run_string(
        r#"pub fn run() -> String {
    let at = (line!(), column!());
    format!(
        "{:?} {:?} {} {} {}",
        at,
        option_env!("RAWR_SURELY_UNSET_VAR"),
        stringify!(Vec<i32>, x  .  len(), a + b),
        concat!("x", 1u8, -2, stringify!()),
        line!()
    )
}
run()"#,
    );
    assert_eq!(value, "(2, 24) None Vec<i32>, x.len(), a + b x1-2 9");
}

#[test]
fn language_std_macros_by_their_paths() {
    // std's macro by its path is std's, though the program's own of its
    // name shadows the bare name (#1548).
    let value = run_string(
        r#"macro_rules! line {
    () => { 0 };
}
pub fn run() -> String {
    let text = format_args!("{} {}", 1, "a").to_string();
    format!("{} {} {} {text}", std::concat!("x", core::stringify!(y)), std::line!(), line!())
}
run()"#,
    );
    assert_eq!(value, "xy 6 0 1 a");
}

#[test]
fn language_a_laid_out_expansions_line_is_where_rustc_puts_it() {
    // A call whose expansion names a path is laid out past the file's
    // lines. Its own `line!()` and `column!()` are where its outermost
    // call is, and a `line!()` its caller passes in is where the caller
    // wrote it, as rustc reads them.
    let value = run_string(
        r#"macro_rules! at {
    ($value:expr) => { (std::line!(), core::column!(), line!(), $value) };
}
macro_rules! outer {
    () => { at!(line!()) };
}
pub fn run() -> String {
    let first = at!(line!());
    let second = at!(
        line!()
    );
    let nested = outer!();
    format!("{first:?} {second:?} {nested:?}")
}
run()"#,
    );
    assert_eq!(value, "(8, 17, 8, 8) (9, 18, 9, 10) (12, 18, 12, 12)");
}

#[test]
fn language_format_args_writes_its_text_as_fmt_arguments_does() {
    // `fmt::Arguments`'s `Debug` and `Display` both write the text, never
    // quoted, and ignore width and precision (#1561).
    let value = run_string(
        r#"pub fn run() -> String {
    let count = 2;
    let copied = format_args!("c{}", count);
    format!(
        "{:?} [{:>6}] [{:.1}] {} {}",
        format_args!("a \"{}\"", count),
        format_args!("b"),
        format_args!("long"),
        copied,
        copied.to_string().len()
    )
}
run()"#,
    );
    assert_eq!(value, "a \"2\" [b] [long] c2 2");
}

/// The `Noisy` type the drop tests share: its `drop` prints its name.
const NOISY: &str = r#"
struct Noisy(&'static str);
impl Drop for Noisy {
    fn drop(&mut self) {
        println!("drop {}", self.0);
    }
}
"#;

/// What `body`, after `NOISY` and with `main()` called, prints.
fn dropped(body: &str) -> String {
    printed(&format!("{NOISY}{body}\nmain();"))
}

/// The error `body`, after `NOISY`, gives.
fn drop_refused(body: &str) -> String {
    match Compiler::new(&Engine::new()).run(&format!("{NOISY}{body}\nmain();")) {
        Ok(()) => panic!("Rawr runs this program, which it should refuse: {body}"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn language_drop_runs_where_rustc_drops() {
    // Each expected text is what the program built by rustc prints.
    let printed = dropped(
        r#"
fn main() {
    let _a = Noisy("a");
    {
        let _b = Noisy("b");
        println!("inner");
    }
    let c = Noisy("c");
    drop(c);
    let v = vec![Noisy("v1"), Noisy("v2")];
    println!("len {}", v.len());
    drop(v);
    std::mem::drop(Noisy("w"));
    let _x = Noisy("x");
    let _y = Noisy("y");
    println!("end");
}
"#,
    );
    assert_eq!(
        printed,
        "inner\ndrop b\ndrop c\nlen 2\ndrop v1\ndrop v2\ndrop w\nend\ndrop y\ndrop x\ndrop a\n"
    );
}

#[test]
fn language_drop_of_a_let_without_a_value_runs_on_the_paths_that_gave_it_one() {
    // Each expected text is what the program built by rustc prints.
    let printed = dropped(
        r#"
fn pick(c: bool) {
    let n;
    if c {
        n = Noisy("a");
        println!("assigned");
    }
    println!("end {c}");
}
fn main() {
    pick(true);
    pick(false);
    let n = Noisy("outer");
    let n;
    n = Noisy("inner");
    println!("shadowed {}", n.0);
    for i in 0..2 {
        let k;
        match i {
            0 => k = Noisy("zero"),
            _ => k = Noisy("other"),
        }
        println!("k {}", k.0);
    }
    let taken;
    taken = Noisy("taken");
    drop(taken);
    println!("end");
}
"#,
    );
    assert_eq!(
        printed,
        "assigned\nend true\ndrop a\nend false\nshadowed inner\nk zero\ndrop zero\nk other\n\
         drop other\ndrop taken\nend\ndrop inner\ndrop outer\n"
    );
}

#[test]
fn language_a_tuple_let_without_a_value_declares_each_name() {
    let printed = printed(
        "fn main() {\n    let (a, (mut b, _)): (i32, (String, u8));\n    let (c, d);\n    a = \
         1;\n    b = String::from(\"x\");\n    b.push('y');\n    c = 'c';\n    d = 2.5;\n    \
         println!(\"{a} {b} {c} {d}\");\n}\nmain();",
    );
    assert_eq!(printed, "1 xy c 2.5\n");
}

#[test]
fn language_drop_ends_top_level_statements_as_a_body() {
    // A snippet of statements is a body: its locals drop at its end, after
    // its final value.
    let printed = printed(&format!(
        r#"{NOISY}
let _a = Noisy("a");
{{
    let _b = Noisy("b");
    println!("inner");
}}
let c = Noisy("c");
drop(c);
let _ = Noisy("d");
let v = vec![Noisy("e"), Noisy("f")];
println!("end {{}}", v.len());
"#
    ));
    assert_eq!(
        printed,
        "inner\ndrop b\ndrop c\ndrop d\nend 2\ndrop e\ndrop f\ndrop a\n"
    );
    let value = Compiler::new(&Engine::new())
        .eval::<i64>(&format!(
            "{NOISY}\nlet _a = Noisy(\"a\");\nlet n = 2;\nn + 1"
        ))
        .unwrap();
    assert_eq!(value, 3);
}

#[test]
fn language_inner_attributes_open_a_text_of_items_or_statements() {
    for source in [
        "#![allow(dead_code)]\nfn main() { println!(\"ok\"); }\nmain();",
        "#![allow(dead_code)]\n#![cfg_attr(test, allow(unused))]\nprintln!(\"ok\");",
    ] {
        assert_eq!(printed(source), "ok\n", "{source}");
    }
}

#[test]
fn language_drop_temporaries_and_assignments() {
    let printed = dropped(
        r#"
struct Holder {
    n: Noisy,
}
fn make(s: &'static str) -> Noisy {
    Noisy(s)
}
fn main() {
    Noisy("t");
    let _ = Noisy("u");
    let _x = Noisy("x");
    let n = make("n").0;
    println!("{} {}", n, make("p").0);
    let mut a = Noisy("a1");
    a = Noisy("a2");
    let mut h = Holder { n: Noisy("h1") };
    h.n = Noisy("h2");
    let mut c = Noisy("c1");
    let d = c;
    c = Noisy("c2");
    println!("{} {} {}", a.0, c.0, d.0);
}
"#,
    );
    assert_eq!(
        printed,
        "drop t\ndrop u\ndrop n\nn p\ndrop p\ndrop a1\ndrop h1\na2 c2 c1\n\
         drop c1\ndrop c2\ndrop h2\ndrop a2\ndrop x\n"
    );
}

#[test]
fn language_drop_fields_and_holders_in_order() {
    let printed = dropped(
        r#"
struct Outer {
    name: &'static str,
    first: Noisy,
    second: Noisy,
}
impl Drop for Outer {
    fn drop(&mut self) {
        println!("drop outer {}", self.name);
    }
}
enum E {
    A(Noisy),
    B { x: Noisy, y: Noisy },
}
fn main() {
    let _o = Outer { name: "o", first: Noisy("f1"), second: Noisy("f2") };
    let _e = E::B { x: Noisy("ex"), y: Noisy("ey") };
    let _f = E::A(Noisy("ea"));
    let _t = (Noisy("t1"), 5, Noisy("t2"));
    let _b = Box::new(Noisy("box"));
    let _s = Some(Noisy("some"));
    let _r: Result<Noisy, i32> = Ok(Noisy("ok"));
    println!("end");
}
"#,
    );
    assert_eq!(
        printed,
        "end\ndrop ok\ndrop some\ndrop box\ndrop t1\ndrop t2\ndrop ea\ndrop ex\ndrop ey\n\
         drop outer o\ndrop f1\ndrop f2\n"
    );
}

#[test]
fn language_drop_moves_and_jumps() {
    let printed = dropped(
        r#"
fn take(n: Noisy) {
    println!("took {}", n.0);
}
fn early(flag: bool) -> i32 {
    let _a = Noisy("ea");
    if flag {
        let _b = Noisy("eb");
        return 1;
    }
    2
}
fn tried(fail: bool) -> Result<i32, String> {
    let _q = Noisy("q");
    let r: Result<i32, String> = if fail { Err("bad".to_string()) } else { Ok(3) };
    let v = r?;
    Ok(v)
}
fn main() {
    let a = Noisy("a");
    take(a);
    println!("r {}", early(true));
    for i in 0..3 {
        let _l = Noisy("loop");
        if i == 1 {
            break;
        }
    }
    println!("q {:?}", tried(true));
    let o = Some(Noisy("o"));
    if let Some(n) = o {
        println!("got {}", n.0);
    }
    let v = vec![Noisy("v1"), Noisy("v2"), Noisy("v3")];
    for n in v {
        if n.0 == "v2" {
            break;
        }
    }
    println!("end");
}
"#,
    );
    assert_eq!(
        printed,
        "took a\ndrop a\ndrop eb\ndrop ea\nr 1\ndrop loop\ndrop loop\ndrop q\n\
         q Err(\"bad\")\ngot o\ndrop o\ndrop v1\ndrop v2\ndrop v3\nend\n"
    );
}

#[test]
fn language_drop_refuses_what_it_cannot_drop_exactly() {
    let error = drop_refused(
        "use std::rc::Rc;\nfn main() { let a = Rc::new(Noisy(\"rc\")); let _b = a.clone(); }",
    );
    assert!(error.contains("inside an `Rc`"), "{error}");
    assert!(error.contains("not supported in Rawr yet"), "{error}");
    let error = drop_refused(
        "fn main() { let n = Noisy(\"n\"); let f = move || { let m = &n; println!(\"{}\", m.0); }; f(); }",
    );
    assert!(error.contains("by move"), "{error}");
    // A `move` closure that uses only a `Copy` field copies that field,
    // and the value drops with its local, as rustc has it (T145).
    assert_eq!(
        dropped("fn main() { let n = Noisy(\"n\"); let f = move || println!(\"{}\", n.0); f(); }"),
        "n\ndrop n\n"
    );
    // rustc's E0040 and E0509.
    let error = drop_refused("fn main() { let mut n = Noisy(\"n\"); n.drop(); }");
    assert!(error.contains("E0040"), "{error}");
    let error = drop_refused(
        "struct W { n: Noisy }\nimpl Drop for W { fn drop(&mut self) {} }\n\
         fn main() { let w = W { n: Noisy(\"n\") }; let n = w.n; println!(\"{}\", n.0); }",
    );
    assert!(error.contains("E0509"), "{error}");
}

#[test]
fn language_drop_leaves_a_crate_without_drop_as_it_was() {
    // Without `impl Drop`, nothing calls the drop glue: values drop with
    // their last copy, as before.
    let printed = printed(
        r#"
struct Quiet(&'static str);
fn main() {
    let q = Quiet("q");
    let v = vec![q];
    println!("{}", v.len());
}
main();
"#,
    );
    assert_eq!(printed, "1\n");
    let source = "struct Quiet(i64);\nfn main() { let q = Quiet(1); let _ = q.0; }";
    let ast = Compiler::new(&Engine::new())
        .compile(source)
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(ast
        .iter_functions()
        .all(|function| function.name != rawr_runtime::naming::GLUE));
}

/// A byte-string literal pattern, `b"tag1"`, matches a `&[u8]` with exactly
/// those bytes, as rustc's does (D558 slice 2, quick-xml's README).
#[test]
fn language_byte_string_patterns() {
    let value = run_string(
        r#"
        fn kind(name: &[u8]) -> i64 {
            match name {
                b"tag1" => 1,
                b"tag2" => 2,
                b"" => 3,
                _ => 0,
            }
        }
        pub fn run() -> String {
            let v: Vec<u8> = "tag2".as_bytes().to_vec();
            let mut count = 0;
            match v.as_slice() {
                b"tag2" => count += 1,
                _ => (),
            }
            format!("{} {} {} {} {}", kind(b"tag1"), kind(&v), kind(b""), kind(b"tag"), count)
        }
        run()
    "#,
    );
    assert_eq!(value, "1 2 3 0 1");
}

/// A raw identifier (`r#for`, `r#type`) names a function, method, field or
/// binding with a keyword's name, and `r#name` is `name`, as in rustc; Rust
/// refuses `r#self`, `r#crate`, `r#super` and `r#Self`.
#[test]
fn language_raw_identifiers() {
    // What the program built by rustc prints.
    let printed = printed(
        r##"
#[derive(Debug)]
struct S {
    r#type: i32,
    r#match: i32,
}
trait For {
    fn r#for(&self) -> i32;
}
impl For for S {
    fn r#for(&self) -> i32 { self.r#type + self.r#match }
}
fn r#loop(r#in: i32) -> i32 { r#in * 2 }
fn main() {
    let r#for = S { r#type: 1, r#match: 2 };
    let r#switch = 3;
    let switch = r#switch + 1;
    let r#name = 5;
    println!("{} {} {} {}", r#for.r#for(), r#loop(switch), name, For::r#for(&r#for));
    println!("{:?}", r#for);
}
main();
"##,
    );
    assert_eq!(printed, "3 8 5 3\nS { type: 1, match: 2 }\n");
    for word in ["self", "crate", "super", "Self"] {
        let error = rejected(&format!("fn main() {{ let r#{word} = 1; }} main(); 0"));
        assert!(error.contains(&format!("r#{word}")), "{error}");
    }
}

/// An equality in an associated type's bound (`type Fore: Iterator<Item =
/// Self::For>;`) holds for every impl, as in rustc: a generic function
/// iterates `T::Fore` as `T::For`s and reads `<T::Held as Shape>::Output`
/// as the type the bound names. An impl whose type breaks it is rustc's
/// E0271.
#[test]
fn language_associated_type_bound_equalities() {
    // What the program built by rustc prints.
    let printed = printed(
        r#"
use std::ops::Range;
trait For {
    type For;
    type Fore: Iterator<Item = Self::For>;
    fn go(self) -> Self::Fore;
}
struct Four(usize);
impl For for Four {
    type For = usize;
    type Fore = Range<usize>;
    fn go(self) -> Self::Fore { 0..self.0 }
}
fn each<T: For, F: Fn(&T::For) -> usize>(t: T, f: F) -> usize {
    let mut n = 0;
    for x in t.go() { n += f(&x); }
    n
}
trait Shape {
    type Output;
    fn area(&self) -> Self::Output;
}
trait Holder {
    type Held: Shape<Output = i64>;
    fn held(&self) -> Self::Held;
}
struct Square(i64);
impl Shape for Square {
    type Output = i64;
    fn area(&self) -> i64 { self.0 * self.0 }
}
struct Frame;
impl Holder for Frame {
    type Held = Square;
    fn held(&self) -> Square { Square(3) }
}
fn double<H: Holder>(h: H) -> i64 {
    let area: i64 = h.held().area();
    area * 2
}
fn main() {
    let f: fn(&usize) -> usize = |x: &usize| *x * 4;
    println!("{} {}", each(Four(4), f), double(Frame));
}
main();
"#,
    );
    assert_eq!(printed, "24 18\n");
    let error = rejected(
        r#"
        use std::ops::Range;
        trait For {
            type For;
            type Fore: Iterator<Item = Self::For>;
        }
        struct Four;
        impl For for Four {
            type For = usize;
            type Fore = Range<i64>;
        }
        0
    "#,
    );
    assert!(
        error.contains(
            "expected `Range<i64>` to be an iterator that yields `usize`, but it yields `i64`"
        ),
        "{error}"
    );
    let error = rejected(
        r#"
        trait Shape { type Output; }
        trait Holder { type Held: Shape<Output = i64>; }
        struct Square;
        impl Shape for Square { type Output = i32; }
        struct Frame;
        impl Holder for Frame { type Held = Square; }
        0
    "#,
    );
    assert!(
        error.contains("type mismatch resolving `<Square as Shape>::Output == i64`"),
        "{error}"
    );
}

/// `<Self as Trait>::Name` in an impl's signature is the impl's own
/// associated type, or another trait's for the owner, as in rustc; `<T as
/// Trait>::f(..)` and `<T as Trait>::Name` name `T`'s impl in a body.
#[test]
fn language_qualified_self_paths_in_impls() {
    // What the program built by rustc prints.
    let printed = printed(
        r#"
trait Shape {
    type Output;
    fn area(&self) -> Self::Output;
    fn unit() -> Self;
}
trait Named {
    type Label;
    fn label(&self) -> Self::Label;
}
#[derive(Clone, Copy)]
struct Square(i64);
impl Named for Square {
    type Label = &'static str;
    fn label(&self) -> &'static str { "square" }
}
impl Shape for Square {
    type Output = i64;
    fn area(&self) -> <Self as Shape>::Output { self.0 * self.0 }
    fn unit() -> Self { Square(1) }
}
impl Square {
    fn tag(&self) -> <Self as Named>::Label { self.label() }
}
fn total<T: Shape<Output = i64>>(t: T) -> i64 {
    let one: T = <T as Shape>::unit();
    <T as Shape>::area(&t) + <T as Shape>::area(&one)
}
fn main() {
    let s = Square(3);
    let a: <Square as Shape>::Output = <Square as Shape>::area(&s);
    println!("{} {} {}", a, total(s), s.tag());
}
main();
"#,
    );
    assert_eq!(printed, "9 10 square\n");
}

/// A closure bound by `let` to a function type takes the annotation's
/// parameter types, as rustc infers them: `|x| *x` of `fn(&usize) ->
/// usize` dereferences its `&usize`.
#[test]
fn language_let_annotation_types_closure_parameters() {
    // What the program built by rustc prints.
    let printed = printed(
        r#"
fn main() {
    let f: fn(&usize) -> usize = |x| *x * 4;
    let g: fn(&mut i64, i64) = |total, n| *total += n;
    let mut total = 1;
    g(&mut total, 5);
    println!("{} {}", f(&6), total);
}
main();
"#,
    );
    assert_eq!(printed, "24 6\n");
}

/// Higher-ranked bounds and types (`for<'a> Fn(&'a T)`, `for<'a> &'a T:
/// Sized`, `for<'a> fn(&'a usize)`) hold for every lifetime, as an elided
/// one does, as in rustc. A `where` predicate on a type other than a
/// parameter takes only `Sized` and the auto traits, and `str: Sized` is
/// rustc's E0277.
#[test]
fn language_higher_ranked_bounds() {
    // What the program built by rustc prints.
    let output = printed(
        r#"
fn apply<T, F: for<'a> Fn(&'a T) -> usize>(value: T, f: F) -> usize {
    f(&value)
}
fn twice<T, F>(value: T, f: F) -> usize
where
    F: for<'a, 'b> Fn(&'a T) -> usize,
    for<'a> &'a T: Sized + Send,
{
    f(&value) + f(&value)
}
fn call(f: impl for<'a> Fn(&'a usize) -> usize) -> usize { f(&2) }
fn boxed(f: Box<dyn for<'a> Fn(&'a usize) -> usize>) -> usize { f(&3) }
fn main() {
    let f: for<'a> fn(&'a usize) -> usize = |x| *x * 4;
    println!("{} {}", apply(6, f), twice(3, f));
    let b: Box<dyn for<'a> Fn(&'a usize) -> usize> = Box::new(|x: &usize| *x + 1);
    println!("{} {} {}", call(|x: &usize| *x * 4), boxed(Box::new(|x: &usize| *x * 5)), b(&1));
}
main();
"#,
    );
    assert_eq!(output, "24 24\n8 15 2\n");
    // A bound on a reference holds for every `T`, as rustc reads it (#383).
    let referenced = printed(
        "fn f<T>(t: T) -> i64 where for<'a> &'a T: Clone { 1 } \
         fn main() { println!(\"{}\", f(5)); } main();",
    );
    assert_eq!(referenced, "1\n");
    let error = rejected("fn f<T>(t: T) -> i64 where str: Sized { 1 } fn main() {} main(); 0");
    assert!(error.contains("E0277"), "{error}");
}

/// `impl<T: Shape + Copy> Shape for &T` whose every item forwards to `T`'s
/// impl gives `&T` the trait, as in rustc: a generic function bounded by
/// it takes a `&Square`, reads `<&Square as Shape>::Unit` as `Square`'s,
/// and calls `S::name()` through the referent's witness. An impl for `&T`
/// that does anything else is refused, as Rawr runs a reference as its
/// referent's value.
#[test]
fn language_forwarding_impls_for_references() {
    // What the program built by rustc prints.
    let printed = printed(
        r#"
trait Shape {
    type Unit;
    const SIDES: i64;
    fn touch(&self);
    fn area(&self) -> i64;
    fn scaled(&self, by: i64) -> i64;
    fn name() -> &'static str;
    fn into_area(self) -> Self::Unit;
}
#[derive(Clone, Copy)]
struct Square(i64);
impl Shape for Square {
    type Unit = i64;
    const SIDES: i64 = 4;
    fn touch(&self) {}
    fn area(&self) -> i64 { self.0 * self.0 }
    fn scaled(&self, by: i64) -> i64 { self.area() * by }
    fn name() -> &'static str { "square" }
    fn into_area(self) -> i64 { self.0 * 10 }
}
impl<'a, T: Shape + Copy> Shape for &'a T {
    type Unit = <T as Shape>::Unit;
    const SIDES: i64 = <T as Shape>::SIDES;
    fn touch(&self) { T::touch(*self); }
    fn area(&self) -> i64 { (**self).area() }
    fn scaled(&self, by: i64) -> i64 { T::scaled(*self, by) }
    fn name() -> &'static str { T::name() }
    fn into_area(self) -> <Self as Shape>::Unit { <T as Shape>::into_area(*self) }
}
fn total<S: Shape<Unit = i64>>(s: S) -> i64 {
    s.touch();
    S::SIDES * 100 + s.area() + s.scaled(2) + S::name().len() as i64 + s.into_area()
}
fn main() {
    let sq = Square(2);
    let unit: <&Square as Shape>::Unit = 5;
    println!("{} {} {}", total(&sq), total(sq), unit);
}
main();
"#,
    );
    assert_eq!(printed, "438 438 5\n");
    let refused = |rest: &str| {
        rejected(&format!(
            "trait Shape {{ fn area(&self) -> i64; fn take(self) -> i64; }}\n{rest}\n0"
        ))
    };
    // Each is what the impl does other than forward.
    for (rest, reason) in [
        (
            "impl<T: Shape + Copy> Shape for &T { fn area(&self) -> i64 { 7 } \
             fn take(self) -> i64 { T::take(*self) } }",
            "whose `area` does not forward",
        ),
        (
            "impl<T: Shape> Shape for &T { fn area(&self) -> i64 { (**self).area() } \
             fn take(self) -> i64 { T::take(*self) } }",
            "whose `take` does not forward",
        ),
        (
            "impl<T: Shape + Copy> Shape for &T { fn area(&self) -> i64 { self.area() } \
             fn take(self) -> i64 { T::take(*self) } }",
            "whose `area` does not forward",
        ),
        (
            "impl<T: Copy> Shape for &T { fn area(&self) -> i64 { 1 } \
             fn take(self) -> i64 { 1 } }",
            "not bounded by `Shape`",
        ),
        // rustc's E0050: the trait's `area` takes no argument.
        (
            "impl<T: Shape + Copy> Shape for &T { fn area(&self, by: i64) -> i64 \
             { T::area(*self, by) } fn take(self) -> i64 { T::take(*self) } }",
            "its signature differs from the trait's",
        ),
        // `;` makes the body `()`, which is not the `i64` it returns.
        (
            "impl<T: Shape + Copy> Shape for &T { fn area(&self) -> i64 { T::area(*self); } \
             fn take(self) -> i64 { T::take(*self) } }",
            "whose `area` does not forward",
        ),
    ] {
        let error = refused(rest);
        assert!(error.contains(reason), "{reason}: {error}");
    }
}

/// The `?play` snippet of #320, unchanged: raw identifiers, an equality in
/// an associated type's bound, `<Self as Trait>::Name`, a forwarding impl
/// for references and higher-ranked bounds together.
#[test]
fn language_gnarly_for_snippet_prints_what_rustc_prints() {
    let printed = printed(
        r##"
use std::ops::Range;

trait For {
    type For;
    type Fore: Iterator<Item = Self::For>;
    fn r#for(self) -> Self::Fore;
}

#[derive(Clone, Copy)]
struct Four(usize);

impl For for Four {
    type For = usize;
    type Fore = Range<usize>;
    fn r#for(self) -> Self::Fore { 0..self.0 }
}

impl<'four, Fore: For + Copy> For for &'four Fore {
    type For = <Fore as For>::For;
    type Fore = <Fore as For>::Fore;
    fn r#for(self) -> <Self as For>::Fore { <Fore as For>::r#for(*self) }
}

fn forfor<Four, Fore>(four: Four, fore: Fore) -> usize
where
    Four: For,
    Fore: for<'for_> Fn(&'for_ <Four as For>::For) -> usize,
    for<'four> &'four Four: Sized,
{
    let mut r#for = 0usize;
    for for_ in <Four as For>::r#for(four) {
        r#for += fore(&for_);
    }
    r#for
}

fn main() {
    let fore: for<'for_> fn(&'for_ usize) -> usize = |x| *x * 4;
    let r#for = forfor(&Four(4), fore);
    println!("{}", r#for);
}
main();
"##,
    );
    assert_eq!(printed, "24\n");
}

/// A borrow of an element evaluates its index once, where the borrow is
/// made, as rustc does (T392): a later change to the index's local, or a
/// side effect in the index, doesn't move the borrow to another element.
#[test]
fn language_element_borrows_fix_their_index_when_made() {
    let printed = printed(
        r#"
struct S { v: Vec<String>, n: usize }
impl S {
    fn bump(&mut self) {
        let mut i = self.n;
        let e = &mut self.v[i];
        i += 1;
        e.push('!');
        self.n = i;
    }
}
fn side(n: &mut usize) -> usize { *n += 1; 0 }
fn main() {
    let mut a = vec![String::from("a"), String::from("b")];
    let mut i = 0;
    let x = &mut a[i];
    i = 1;
    x.push_str("-x");
    println!("{:?} {}", a, i);

    let mut s = vec![S { v: vec![String::from("p"), String::from("q")], n: 0 }];
    let mut j = 0;
    let y = &mut s[j].v[j];
    j = 1;
    y.push_str("-y");
    s[0].bump();
    s[0].bump();
    println!("{:?} {}", s[0].v, j);

    let mut m = vec![vec![1, 2], vec![3, 4]];
    let mut k = 0;
    let z = &mut m[k][k];
    k = 1;
    *z += 10;
    println!("{:?} {}", m, k);

    let mut calls = 0usize;
    let mut b = vec![1, 2, 3];
    let w = &mut b[side(&mut calls)];
    *w += 5;
    *w += 5;
    println!("{:?} {}", b, calls);

    let mut grid = vec![vec![0; 2]; 2];
    let mut r = 0;
    {
        let row = &mut grid[r];
        r = 1;
        let mut push = || row.push(9);
        push();
    }
    println!("{:?} {}", grid, r);
}
main();
"#,
    );
    assert_eq!(
        printed,
        "[\"a-x\", \"b\"] 1\n[\"p-y!\", \"q!\"] 1\n[[11, 2], [3, 4]] 1\n[11, 2, 3] 1\n\
         [[0, 0, 9], [0, 0]] 1\n"
    );
}

/// `T::method(&t)` names a method of a trait bounding `T`, as
/// `<T as Trait>::method(&t)` does (T376): `&self` and `&mut self`
/// methods, and the path as a function value.
#[test]
fn language_generic_parameter_paths_call_bound_methods() {
    let printed = printed(
        r#"
trait Named {
    fn name(&self) -> String;
    fn bump(&mut self);
    fn twice(&self, n: i64) -> i64 { n * 2 }
}
struct A(i64);
impl Named for A {
    fn name(&self) -> String { format!("A{}", self.0) }
    fn bump(&mut self) { self.0 += 1; }
}
fn all<T: Named>(mut items: Vec<T>) -> Vec<String> {
    for item in items.iter_mut() {
        T::bump(item);
    }
    let mut first = items.remove(0);
    T::bump(&mut first);
    let mut names: Vec<String> = items.iter().map(T::name).collect();
    names.push(T::name(&first));
    names.push(format!("{} {}", <T as Named>::name(&first), T::twice(&first, 4)));
    names
}
fn main() {
    println!("{:?}", all(vec![A(1), A(2)]));
}
main();
"#,
    );
    assert_eq!(printed, "[\"A3\", \"A3\", \"A3 8\"]\n");
    let error = rejected(
        r#"
trait Named { fn name(&self) -> String; }
fn show<T: Named>(t: T) -> String { T::nope(&t) }
0
"#,
    );
    assert!(error.contains("nope"), "{error}");
}

/// A generic parameter shadows a `use` of its name, as rustc's does:
/// iced's `class: Theme::default()` in `impl<.., Theme, ..>` beside `use
/// crate::core::Theme` is `<Theme as Catalog>::default`.
#[test]
fn language_a_generic_parameter_shadows_a_use_of_its_name() {
    let printed = printed(
        r#"
mod core {
    #[derive(Debug, Default)]
    pub struct Theme;
}
use core::Theme;
trait Catalog {
    type Class;
    fn default() -> Self::Class;
}
struct Dark;
impl Catalog for Dark {
    type Class = &'static str;
    fn default() -> &'static str { "dark" }
}
fn class<Theme: Catalog>() -> Theme::Class { Theme::default() }
fn main() {
    println!("{} {:?}", class::<Dark>(), Theme::default());
}
main();
"#,
    );
    assert_eq!(printed, "dark Theme\n");
}

/// A struct literal takes the type its expression is expected to have
/// before its fields, as rustc's expectation reaches it: `Self` of `new`
/// and the output `Button<T>` of `make` fix the field `T::Class` at the
/// body's own `T`, which `T::default()` gives.
#[test]
fn language_a_struct_literals_projection_field_is_read_at_the_expected_parameter() {
    let printed = printed(
        r#"
trait Catalog {
    type Class;
    fn default() -> Self::Class;
}
struct Dark;
impl Catalog for Dark {
    type Class = &'static str;
    fn default() -> &'static str { "dark" }
}
struct Button<T: Catalog> { class: T::Class }
impl<T> Button<T> where T: Catalog {
    fn new() -> Self { Button { class: T::default() } }
}
fn make<T: Catalog>() -> Button<T> { Button { class: T::default() } }
fn main() {
    let made: Button<Dark> = Button::new();
    let other: Button<Dark> = make();
    println!("{} {}", made.class, other.class);
}
main();
"#,
    );
    assert_eq!(printed, "dark dark\n");
}

/// A closure passed straight to a generic function has the parameter
/// types its `Fn` bound gives, with the generic parameters the arguments
/// before it fixed, as rustc infers them (T377).
#[test]
fn language_closures_take_their_types_from_a_generic_bound() {
    let printed = printed(
        r#"
fn each<T, F: Fn(&T) -> usize>(t: T, f: F) -> usize { f(&t) }
fn pair<T, U, F>(t: T, u: U, f: F) -> String
where
    F: Fn(&T, &mut U) -> String,
{
    let mut u = u;
    f(&t, &mut u)
}
fn main() {
    println!("{}", each(4usize, |x| *x * 4));
    println!("{}", each(String::from("abc"), |s| s.len()));
    println!("{}", each(vec![1u8, 2], |v| v.len()));
    println!("{}", pair(2usize, vec![1], |a, v| { v.push(*a); format!("{:?}", v) }));
}
main();
"#,
    );
    assert_eq!(printed, "16\n3\n2\n[1, 2]\n");
    rejected(
        r#"
fn each<T, F: Fn(&T) -> usize>(t: T, f: F) -> usize { f(&t) }
fn run() -> usize { each(4usize, |s: &String| s.len()) }
run()
"#,
    );
}

/// An associated type bounded by `Iterator` with no `Item =` walks in a
/// `for` and its adaptors, its items the opaque `<T::Fore as
/// Iterator>::Item`, as rustc types them (T379).
#[test]
fn language_associated_iterators_without_an_item_walk() {
    let printed = printed(
        r#"
use std::ops::Range;
trait For {
    type Fore: Iterator;
    fn fore(&self) -> Self::Fore;
}
struct Four(usize);
impl For for Four {
    type Fore = Range<usize>;
    fn fore(&self) -> Self::Fore { 0..self.0 }
}
fn count<T: For>(t: &T) -> usize {
    let mut n = 0;
    for _ in t.fore() {
        n += 1;
    }
    n + t.fore().count() * 10 + t.fore().skip(1).collect::<Vec<_>>().len() * 100
}
fn main() {
    println!("{}", count(&Four(4)));
}
main();
"#,
    );
    assert_eq!(printed, "344\n");
    rejected(
        r#"
trait For {
    type Fore: Iterator;
    fn fore(&self) -> Self::Fore;
}
fn total<T: For>(t: &T) -> usize {
    let mut n = 0usize;
    for x in t.fore() { n += x; }
    n
}
0
"#,
    );
}

/// A crate type implementing `Iterator` fills `I: Iterator<Item = X>`,
/// its items what its `next()` gives (T380). One whose item isn't `X` is
/// refused, as rustc's E0271.
#[test]
fn language_script_iterators_fill_iterator_parameters() {
    let printed = printed(
        r#"
struct Count { n: usize, end: usize }
impl Iterator for Count {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        if self.n < self.end { self.n += 1; Some(self.n) } else { None }
    }
}
fn sum<I: Iterator<Item = usize>>(items: I) -> usize {
    let mut total = 0;
    for x in items { total += x; }
    total
}
fn doubled(items: impl Iterator<Item = usize>) -> Vec<usize> {
    items.map(|x| x * 2).collect()
}
fn main() {
    println!("{} {} {:?}", sum(Count { n: 0, end: 4 }), sum(0..4usize), doubled(Count { n: 1, end: 3 }));
}
main();
"#,
    );
    assert_eq!(printed, "10 6 [4, 6]\n");
    rejected(
        r#"
struct Words;
impl Iterator for Words {
    type Item = String;
    fn next(&mut self) -> Option<String> { None }
}
fn sum<I: Iterator<Item = usize>>(items: I) -> usize { items.count() }
fn run() -> usize { sum(Words) }
run()
"#,
    );
}

/// Whether `source`'s support module carries the generic `Debug` op.
fn carries_generic_debug(engine: &Engine, source: &str) -> bool {
    let ast = Compiler::new(engine)
        .compile(source)
        .unwrap_or_else(|error| panic!("{error}"));
    ast.shared_support()
        .iter_fn()
        .any(|(_, metadata)| metadata.name.as_str() == rawr_lower::DEBUG_GENERIC)
}

const WITHOUT_DEBUG: &str = "pub fn run(n: i64) -> i64 { n + 1 } run(1)";

/// Every program carries the generic `Debug` op, so a debugger registered
/// while it runs reads its values (#2297); without the debugger, only one
/// whose `{:?}` formats through it does.
#[test]
fn generic_debug_is_carried_whether_or_not_a_debugger_is_registered() {
    let engine = Engine::new();
    assert_eq!(
        carries_generic_debug(&engine, WITHOUT_DEBUG),
        cfg!(feature = "debugging")
    );
    // A `Vec`'s `{:?}` formats through it.
    assert!(carries_generic_debug(
        &engine,
        r#"pub fn run() -> String { format!("{:?}", vec![1, 2]) } run()"#
    ));
}

/// The generic `Debug` op every program carries is the compiler's: a
/// program's own `{:?}` of a type without `Debug` is still rustc's E0277.
#[test]
fn debug_formatting_a_type_without_debug_is_rejected() {
    let error = rejected(
        r#"
struct Point { x: i64 }
pub fn run() -> i64 { let p = Point { x: 1 }; let _ = format!("{:?}", p); p.x }
run()
"#,
    );
    assert!(
        error.contains("`Point` doesn't implement `Debug`"),
        "{error}"
    );
}

/// A pattern binding of a `&mut` value is writable through `*`, whatever
/// the scrutinee: `if let`, `match`, `while let` and `let .. else`
/// of `as_mut()` on an `Option` or `Result` place (#686). rustc prints
/// `Some(1) Some(15) Some(0) 3 Some(8) Ok(6) [Some(10), None]`.
#[test]
fn language_a_pattern_bound_mut_reference_writes_through_deref() {
    assert_eq!(
        printed(
            r#"
struct Loader { pending: Option<u32> }
impl Loader {
    fn tick(&mut self) {
        if let Some(remaining) = self.pending.as_mut() {
            *remaining = remaining.saturating_sub(1);
        }
    }
}
fn main() {
    let mut l = Loader { pending: Some(3) };
    l.tick();
    l.tick();
    let mut a: Option<u32> = Some(10);
    match a.as_mut() {
        Some(x) => *x += 5,
        None => {}
    }
    let mut n: Option<u32> = Some(3);
    let mut k = 0;
    while let Some(x) = n.as_mut() {
        if *x == 0 { break; }
        *x -= 1;
        k += 1;
    }
    let mut b: Option<i64> = Some(7);
    let Some(y) = b.as_mut() else { return };
    *y = *y + 1;
    let mut r: Result<u32, String> = Ok(3);
    match r.as_mut() {
        Ok(x) => *x *= 2,
        Err(e) => e.push('!'),
    }
    let mut v = vec![Some(1), None];
    if let Some(x) = v[0].as_mut() { *x += 9; }
    println!("{:?} {:?} {:?} {} {:?} {:?} {:?}", l.pending, a, n, k, b, r, v);
}
main();
"#
        ),
        "Some(1) Some(15) Some(0) 3 Some(8) Ok(6) [Some(10), None]\n"
    );
}

/// A tuple expression with an expected type coerces each field to it:
/// `&String` to `&str` in an argument, in a typed `let` and in a nested
/// tuple (#688). rustc prints `7`, `fount 4` and `fount 1 fount`.
#[test]
fn language_a_tuple_expression_coerces_each_field_to_its_expected_type() {
    assert_eq!(
        printed(
            r#"
struct Catalog { items: Vec<String> }
fn pair(entry: (&str, &Catalog)) -> usize {
    let (name, catalog) = entry;
    name.len() + catalog.items.len()
}
fn main() {
    let name = String::from("fount");
    let catalog = Catalog { items: vec![String::from("a"), String::from("b")] };
    println!("{}", pair((&name, &catalog)));
    let t: (&str, i64) = (&name, 4);
    println!("{} {}", t.0, t.1);
    let nested: ((&str, i64), &str) = ((&name, 1), &name);
    println!("{} {} {}", (nested.0).0, (nested.0).1, nested.1);
}
main();
"#
        ),
        "7\nfount 4\nfount 1 fount\n"
    );
    // A tuple already made is no coercion site: rustc's E0308, expected
    // `(&str, i64)`, found `(&String, {integer})`.
    let error = rejected(
        r#"
fn pair(entry: (&str, i64)) -> usize { entry.0.len() }
fn main() {
    let name = String::from("fount");
    let t = (&name, 4);
    println!("{}", pair(t));
}
main();
"#,
    );
    assert!(
        error.contains("expected `(&str, i64)`, found `(&String, {integer})`"),
        "{error}"
    );
}

/// An expected type reaches every arm of `if`/`else` and `match`, a block
/// tail, a `return` and a `break` value, and each coerces to it there:
/// boxed closures and shapes unsize to `Box<dyn ..>`, borrows to `&dyn`,
/// closures to a `fn` pointer. With no expectation, two closures that
/// capture nothing meet at a `fn` pointer. `cargo run` prints these lines.
#[test]
fn language_an_expected_type_reaches_each_arm_and_each_arm_coerces_to_it() {
    let source = r#"
trait Shape { fn area(&self) -> i64; }
struct Sq(i64);
struct Rect(i64, i64);
impl Shape for Sq { fn area(&self) -> i64 { self.0 * self.0 } }
impl Shape for Rect { fn area(&self) -> i64 { self.0 * self.1 } }
fn pick(n: i64) -> Box<dyn Shape> {
    if n > 0 { Box::new(Sq(n)) } else { Box::new(Rect(n, 2)) }
}
fn early(n: i64) -> Box<dyn Shape> {
    if n < 0 {
        return Box::new(Rect(1, 1));
    }
    Box::new(Sq(n))
}
fn total(shapes: &[Box<dyn Shape>]) -> i64 { shapes.iter().map(|s| s.area()).sum() }
fn main() {
    let k = 3;
    let f: Box<dyn Fn(i64) -> i64> = if k > 2 { Box::new(move |x| x + k) } else { Box::new(|x| x * 2) };
    let g: Box<dyn Fn(i64) -> i64> = match k {
        0 => Box::new(|x| x),
        1 => Box::new(move |x| x - k),
        _ => Box::new(move |x| x * k),
    };
    let h: fn(i64) -> i64 = if k > 2 { |x| x + 1 } else { |x| x - 1 };
    let a = Sq(2);
    let b = Rect(1, 2);
    let s: &dyn Shape = if k > 2 { &a } else { &b };
    let r: Box<dyn Shape> = { let n = 4; Box::new(Sq(n)) };
    let l: Box<dyn Shape> = loop {
        if k > 5 { break Box::new(Sq(1)); }
        break Box::new(Rect(2, 5));
    };
    let lub = if k > 2 { |x: i64| x + 10 } else { |x: i64| x - 10 };
    let nested: Box<dyn Shape> = if k > 5 { Box::new(Sq(1)) } else if k > 1 { Box::new(Rect(3, 3)) } else { Box::new(Sq(0)) };
    println!("{} {} {} {} {} {} {} {}", f(1), g(2), h(3), s.area(), r.area(), l.area(), lub(1), nested.area());
    println!("{} {} {}", pick(3).area(), pick(-1).area(), early(-2).area() + early(5).area());
    println!("{}", total(&[pick(1), early(2)]));
}
main();
"#;
    assert_eq!(printed(source), "4 6 4 4 16 10 11 9\n9 -2 26\n5\n");
    // With no expectation the first arm's type is the `if`'s: rustc's
    // E0308, expected `Box<Sq>`, found `Box<Rect>`.
    let error = rejected(
        r#"
trait Shape { fn area(&self) -> i64; }
struct Sq(i64);
struct Rect(i64, i64);
impl Shape for Sq { fn area(&self) -> i64 { self.0 } }
impl Shape for Rect { fn area(&self) -> i64 { self.0 * self.1 } }
fn main() {
    let k = 3;
    let s = if k > 2 { Box::new(Sq(1)) } else { Box::new(Rect(1, 2)) };
    println!("{}", s.area());
}
main();
"#,
    );
    assert!(
        error.contains("expected `Box<Sq>`, found `Box<Rect>`"),
        "{error}"
    );
}

/// `String` and `&str` are two types, as rustc types them (#706). A
/// `&String` becomes a `&str` only by deref coercion at a coercion site,
/// `String::from` takes a `&str`, a `&String` or a `String`, and
/// `.to_string()` and `.into()` make the `String` a declaration needs.
/// rustc prints `ANN ANN ann ann`, `bo cy diannann annannann`, `3 2` and
/// `true true`.
#[test]
fn language_string_and_str_are_distinct_types() {
    assert_eq!(
        printed(
            r#"
struct Label { text: String }
fn shout(name: &str) -> String { name.to_uppercase() }
fn keep(name: String) -> usize { name.len() }
fn main() {
    let s = String::from("ann");
    let r: &String = &s;
    let copy = String::from(&s);
    let again = String::from(r);
    let owned: String = "bo".into();
    let label = Label { text: "cy".into() };
    let t = "di".to_string() + &s + r;
    let mut u = s.clone();
    u += &copy;
    u.push_str(&again);
    println!("{} {} {} {}", shout(&s), shout(r), copy, again);
    println!("{} {} {} {}", owned, label.text, t, u);
    println!("{} {}", keep(s.to_string()), keep("ed".into()));
    println!("{} {}", s == "ann", "ann" == s);
}
main();
"#
        ),
        "ANN ANN ann ann\nbo cy diannann annannann\n3 2\ntrue true\n"
    );
    // rustc's E0308 for each: expected `String`, found `&str`.
    for source in [
        r#"fn greet(name: String) -> usize { name.len() } fn main() { greet("Ann"); } main();"#,
        r#"fn main() { let s: String = "x"; } main();"#,
        r#"struct Label { text: String } fn main() { let l = Label { text: "x" }; } main();"#,
    ] {
        let error = rejected(source);
        assert!(error.contains("expected `String`, found `&str`"), "{error}");
    }
    // A `&String` is no `String`: expected `String`, found `&String`.
    let error = rejected(
        r#"fn keep(name: String) -> usize { name.len() } fn main() { let s = String::from("a"); keep(&s); } main();"#,
    );
    assert!(
        error.contains("expected `String`, found `&String`"),
        "{error}"
    );
    // `String + String`: `Add` takes a `&str`, expected `&str`, found `String`.
    let error = rejected(
        r#"fn main() { let s = String::from("a"); let t = String::from("b"); let u = s + t; } main();"#,
    );
    assert!(error.contains("expected `&str`, found `String`"), "{error}");
}

struct UiTheme;

/// `Button::style` takes `Fn(&Theme) -> i64`, as iced's style callables
/// borrow the theme the host gives them.
fn borrowed_style_facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
    builder.type_::<UiButton>("Button", &[], &[]).unwrap();
    builder.type_::<UiTheme>("Theme", &[], &[]).unwrap();
    let mut new = signature::Builder::new();
    new.output(type_ref::Type::registered("Button").unwrap());
    builder
        .item(item::Definition::function("button", new.finish()).unwrap())
        .unwrap();
    let mut theme = signature::Builder::new();
    theme.output(type_ref::Type::registered("Theme").unwrap());
    builder
        .item(item::Definition::function("theme", theme.finish()).unwrap())
        .unwrap();
    let mut style = signature::Builder::new();
    style
        .parameter(type_ref::Type::callable(
            type_ref::Type::reference(false, type_ref::Type::registered("Theme").unwrap()),
            type_ref::Type::builtin(type_ref::Builtin::I64),
        ))
        .output(type_ref::Type::registered("Button").unwrap());
    builder
        .item(
            item::Definition::method(
                "Button::style",
                rawr_runtime::receiver::Mode::Owned,
                style.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    builder.finish().unwrap()
}

fn compile_with(
    facade: rawr_runtime::host::facade::Definition,
    source: &str,
) -> Result<(), rawr_resolve::compile::Error> {
    let mut engine = Engine::new();
    engine.register_host_facade(facade).unwrap();
    Compiler::new(&engine)
        .compile_executable(source)
        .map(|_| ())
}

/// A closure or function where `Fn(&Theme)` is expected takes `&Theme`:
/// one that takes `Theme` is rustc's E0631, at the closure.
#[test]
fn language_a_callable_that_takes_a_borrow_is_not_given_its_value() {
    for accepted in [
        "use ui::{Button, Theme, button};\npub fn view() -> Button { button().style(|theme: &Theme| 1) }",
        "use ui::{Button, button};\npub fn view() -> Button { button().style(|theme| 1) }",
        "use ui::{Button, Theme, button};\nfn shade(theme: &Theme) -> i64 { 1 }\npub fn view() -> Button { button().style(shade) }",
    ] {
        compile_with(borrowed_style_facade(), accepted)
            .unwrap_or_else(|error| panic!("{error}\n{accepted}"));
    }
    let closure = "use ui::{Button, Theme, button};\npub fn view() -> Button {\n    button().style(|theme: Theme| 1)\n}";
    let error = compile_with(borrowed_style_facade(), closure)
        .expect_err("rustc refuses a closure of `Theme` for `Fn(&Theme)` (E0631)");
    let message = error.to_string();
    assert!(
        message.contains("type mismatch in closure arguments")
            && message.contains("fn(&ui::Theme) -> _")
            && message.contains("fn(ui::Theme) -> _"),
        "{message}"
    );
    assert_eq!(
        (error.position().line(), error.position().position()),
        (Some(3), Some(20)),
        "{message}"
    );
    let function = "use ui::{Button, Theme, button};\nfn shade(theme: Theme) -> i64 { 1 }\npub fn view() -> Button { button().style(shade) }";
    let message = compile_with(borrowed_style_facade(), function)
        .expect_err("rustc refuses a function of `Theme` for `Fn(&Theme)` (E0631)")
        .to_string();
    assert!(
        message.contains("type mismatch in function arguments"),
        "{message}"
    );
}

/// A `fn` pointer value where `Fn(&Theme)` is expected passes as the
/// closure that calls it, wherever the pointer comes from: an array's
/// element, a parameter, a field (#973).
#[test]
fn language_a_fn_pointer_value_passes_where_a_callable_is_taken() {
    for accepted in [
        "use ui::{Button, Theme, button};\nfn shade(theme: &Theme) -> i64 { 1 }\nfn dark(theme: &Theme) -> i64 { 2 }\npub fn view(index: usize) -> Button { let styles = [shade as fn(&Theme) -> i64, dark]; button().style(styles[index]) }",
        "use ui::{Button, Theme, button};\nfn shade(theme: &Theme) -> i64 { 1 }\nfn styled(style: fn(&Theme) -> i64) -> Button { button().style(style) }\npub fn view() -> Button { styled(shade) }",
        "use ui::{Button, Theme, button};\nfn shade(theme: &Theme) -> i64 { 1 }\nstruct Styled { style: fn(&Theme) -> i64 }\npub fn view() -> Button { let styled = Styled { style: shade }; button().style(styled.style) }",
    ] {
        compile_with(borrowed_style_facade(), accepted)
            .unwrap_or_else(|error| panic!("{error}\n{accepted}"));
    }
}

/// A generic bound `F: Fn(&State)` takes a closure of `&State`, and refuses
/// one of `State` with rustc's E0631.
#[test]
fn language_a_closure_of_a_value_for_a_borrowing_bound_is_e0631() {
    let value = run(r#"
        struct State { n: i64 }
        fn view<F: Fn(&State) -> i64>(f: F) -> i64 { f(&State { n: 3 }) }
        fn read(state: &State) -> i64 { state.n * 10 }
        pub fn run() -> i64 { view(|s: &State| s.n) + view(|s| s.n) + view(read) }
        run()
    "#);
    assert_eq!(value, 36);
    let error = rejected(
        r#"
        struct State { n: i64 }
        fn view<F: Fn(&State) -> i64>(f: F) -> i64 { f(&State { n: 3 }) }
        pub fn run() -> i64 { view(|s: State| s.n) }
        run()
    "#,
    );
    assert!(
        error.contains("type mismatch in closure arguments")
            && error.contains("fn(&State) -> _")
            && error.contains("fn(State) -> _"),
        "{error}"
    );
}

/// `.into()` whose target nothing fixes is rustc's E0282 at the local,
/// for a crate value as for the program's own; a fixed target converts.
#[test]
fn language_an_into_whose_target_nothing_fixes_needs_annotations() {
    compile_with(
        borrowed_style_facade(),
        "use ui::{Theme, theme};\npub fn chosen() -> Theme { let t: Theme = theme().into(); t }",
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let error = compile_with(
        borrowed_style_facade(),
        "use ui::{Theme, theme};\npub fn chosen() {\n    let t = theme().into();\n}",
    )
    .expect_err("rustc needs the target of `.into()` (E0282)");
    let message = error.to_string();
    assert_eq!(message, "type annotations needed (line 3, position 9)");
    assert_eq!(error.position().line(), Some(3), "{message}");
    let message = compile_with(
        borrowed_style_facade(),
        "struct Foo;\npub fn chosen() {\n    let t = Foo.into();\n}",
    )
    .expect_err("rustc needs the target of `.into()` (E0282)")
    .to_string();
    assert_eq!(message, "type annotations needed (line 3, position 9)");
    compile_with(
        borrowed_style_facade(),
        "struct Foo;\npub fn chosen() -> Foo { let t: Foo = Foo.into(); t }",
    )
    .unwrap_or_else(|error| panic!("{error}"));
}

// D711 step 1: std's paths, globs and arities come from std's table.

#[test]
fn language_std_paths_resolve_through_every_reexport() {
    let value = run(r#"
        use std::collections::hash_map::HashMap;
        use alloc::collections::BTreeMap;
        use core::cmp::Ordering;
        use std::fmt::{self, Display};
        struct Point(i64);
        impl Display for Point {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
        pub fn run() -> i64 {
            let mut map: HashMap<i64, i64> = HashMap::new();
            map.insert(1, 2);
            let mut tree: alloc::collections::BTreeMap<i64, i64> = BTreeMap::new();
            tree.insert(3, 4);
            let order = if 1.cmp(&2) == Ordering::Less { 10 } else { 0 };
            let shown = format!("{}", Point(5)).len() as i64;
            map[&1] + tree[&3] + order + shown + core::cmp::max(1, 2)
        }
        run()
    "#);
    assert_eq!(value, 2 + 4 + 10 + 1 + 2);
}

#[test]
fn language_std_globs_bind_every_name_of_the_module() {
    let value = run(r#"
        use std::collections::*;
        use std::cmp::*;
        use std::cmp::Ordering;
        pub fn run() -> i64 {
            let mut deque: VecDeque<i64> = VecDeque::new();
            deque.push_back(7);
            let mut set: BTreeSet<i64> = BTreeSet::new();
            set.insert(1);
            let order = if max(1, 2) == 2 { Ordering::Less } else { Ordering::Greater };
            deque[0] + set.len() as i64 + if order == Ordering::Less { 100 } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 108);
}

/// A glob of std's target-specific surface, which the portable table
/// leaves out (D717.1), binds nothing and fails nothing, as glam's `use
/// core::arch::aarch64::*;` (#2698).
#[test]
fn language_a_glob_of_stds_platform_module_binds_nothing() {
    let value = run(r#"
        use core::arch::aarch64::*;
        pub fn run() -> i64 { 3 }
        run()
    "#);
    assert_eq!(value, 3);
}

#[test]
fn language_std_arities_take_their_defaults() {
    // std's `HashMap<K, V, S = RandomState>` and `HashSet<T, S>`.
    let value = run(r#"
        use std::collections::{HashMap, HashSet};
        use std::hash::RandomState;
        pub fn run() -> i64 {
            let mut map: HashMap<i64, i64, RandomState> = HashMap::new();
            map.insert(1, 41);
            let mut set: HashSet<i64, std::collections::hash_map::RandomState> = HashSet::new();
            set.insert(1);
            map[&1] + set.len() as i64
        }
        run()
    "#);
    assert_eq!(value, 42);
    // An unstable parameter's argument (rustc's E0658 for `Vec<T, A>`'s
    // `A`), and too few (E0107).
    let error = rejected("pub fn run() -> i64 { let v: Vec<i64, i64> = Vec::new(); 0 } run()");
    assert!(
        error.contains("use of unstable library feature `allocator_api`"),
        "{error}"
    );
    let error = rejected("fn take(v: Vec<i64, i64>) {}\npub fn run() -> i64 { 0 } run()");
    assert!(
        error.contains("use of unstable library feature `allocator_api`"),
        "{error}"
    );
    let error = rejected("fn take(o: Option) {}\npub fn run() -> i64 { 0 } run()");
    assert!(
        error.contains("missing generics for enum `Option`"),
        "{error}"
    );
    let error = rejected(
        "use std::collections::HashMap;\n\
         pub fn run() -> i64 { let m: HashMap<i64, i64, std::hash::RandomState, std::alloc::Global> = HashMap::new(); 0 } run()",
    );
    assert!(
        error.contains("use of unstable library feature `allocator_api`"),
        "{error}"
    );
}

#[test]
fn language_bare_std_types_need_a_use() {
    // rustc 1.96: a std type outside the prelude is in scope only through
    // a `use`. In a type it is E0425, at the head of a path E0433.
    for (source, name, expected) in [
        (
            "fn take(m: HashMap<i64, i64>) {}\npub fn run() -> i64 { 0 } run()",
            "HashMap",
            "E0425",
        ),
        (
            "struct S { cell: RefCell<i64> }\npub fn run() -> i64 { 0 } run()",
            "RefCell",
            "E0425",
        ),
        (
            "pub fn run() -> i64 { let m: HashMap<i64, i64> = std::collections::HashMap::new(); 0 } run()",
            "HashMap",
            "E0425",
        ),
        (
            "pub fn run() -> i64 { let m = std::collections::HashMap::<i64, i64>::new(); let s = HashSet::<i64>::new(); 0 } run()",
            "HashSet",
            "E0433",
        ),
        (
            "pub fn run() -> i64 { Duration::from_secs(1).as_secs() as i64 } run()",
            "Duration",
            "E0433",
        ),
        (
            "pub fn run() -> i64 { match 1.cmp(&2) { Ordering::Less => 1, _ => 0 } } run()",
            "Ordering",
            "E0433",
        ),
        (
            "pub fn run() -> i64 { let c: Vec<Rc<i64>> = Vec::new(); 0 } run()",
            "Rc",
            "E0425",
        ),
    ] {
        let error = Compiler::new(&Engine::new())
            .compile(source)
            .expect_err("rustc refuses a std type's bare name with no `use`");
        let rawr_resolve::compile::Kind::Resolution(rawr_resolve::Error::UnknownType {
            name: found,
            path,
            ..
        }) = error.kind()
        else {
            panic!("{source}: {error}");
        };
        // A path's first segment is rustc's E0433, a type's name its E0425.
        let code = if *path { "E0433" } else { "E0425" };
        assert_eq!((code, found.as_str()), (expected, name), "{source}");
    }
    // Through a `use`, a glob of its module, and std's prelude.
    let value = run(r#"
        use std::collections::HashMap;
        fn count(m: &HashMap<i64, i64>) -> i64 { m.len() as i64 }
        pub fn run() -> i64 {
            let mut m = HashMap::new();
            m.insert(1, 2);
            count(&m)
        }
        run()
    "#);
    assert_eq!(value, 1);
    let value = run(r#"
        use std::collections::*;
        fn count(m: &BTreeMap<i64, i64>) -> i64 { m.len() as i64 }
        pub fn run() -> i64 {
            let mut m = BTreeMap::new();
            m.insert(1, 2);
            let mut s: HashSet<i64> = HashSet::new();
            s.insert(3);
            count(&m) + s.len() as i64 * 10
        }
        run()
    "#);
    assert_eq!(value, 11);
    let value = run(r#"
        struct Bag { items: Vec<String>, first: Option<Box<i64>> }
        fn size(bag: &Bag) -> i64 { bag.items.len() as i64 + **bag.first.as_ref().unwrap() }
        pub fn run() -> i64 {
            let items: Vec<String> = Vec::new();
            let bag = Bag { items, first: Some(Box::new(String::from("ab").len() as i64)) };
            size(&bag)
        }
        run()
    "#);
    assert_eq!(value, 2);
}

#[test]
fn language_core_paths_rustc_refuses_are_refused() {
    // rustc 1.96: core has no `collections`, `thread`, `rc` or `string`,
    // and `Instant` and `Arc` are std's alone.
    for (source, expected) in [
        (
            "use core::collections::HashMap;\npub fn run() -> i64 { 0 } run()",
            "unresolved import `core::collections`",
        ),
        (
            "use core::rc::Rc;\npub fn run() -> i64 { 0 } run()",
            "unresolved import `core::rc`",
        ),
        (
            "use core::sync::Arc;\npub fn run() -> i64 { 0 } run()",
            "unresolved import `core::sync::Arc`",
        ),
        (
            "use core::time::Instant;\npub fn run() -> i64 { 0 } run()",
            "unresolved import `core::time::Instant`",
        ),
        (
            "use core::string::FromUtf8Error;\npub fn run() -> i64 { 0 } run()",
            "unresolved import `core::string`",
        ),
        (
            "use core::thread;\npub fn run() -> i64 { 0 } run()",
            "unresolved import `core::thread`",
        ),
        (
            "pub fn run() -> i64 { core::thread::sleep(std::time::Duration::from_millis(1)); 0 } run()",
            "cannot find `thread` in `core`",
        ),
        (
            "pub fn run() -> i64 { let x: Option<core::time::Instant> = None; 0 } run()",
            "cannot find type `Instant` in module `core::time`",
        ),
        (
            "fn take(x: core::string::FromUtf8Error) {}\npub fn run() -> i64 { 0 } run()",
            "cannot find `string` in `core`",
        ),
    ] {
        let error = rejected(source);
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn language_unstable_std_items_are_rustcs_e0658() {
    let error = rejected("use std::intrinsics::transmute;\npub fn run() -> i64 { 0 } run()");
    assert!(
        error.contains(
            "use of unstable library feature `core_intrinsics`: intrinsics are unlikely to ever \
             be stabilized, instead they should be used through stabilized interfaces in the \
             rest of the standard library"
        ),
        "{error}"
    );
    let error = rejected("pub fn run() -> i64 { let t = std::f16::consts::PI; 0 } run()");
    assert!(
        error.contains("use of unstable library feature `f16`"),
        "{error}"
    );
}

/// `io::Error`'s methods live in core and alloc under unstable modules,
/// but each is marked stable itself, so a std program calls them on
/// stable (#838).
#[test]
fn language_io_error_methods_are_stable_through_std() {
    for source in [
        "use std::io; fn main() { let e = io::Error::new(io::ErrorKind::Other, \"x\"); println!(\"{e}\"); }",
        "fn main() { let e = std::io::Error::new(std::io::ErrorKind::Other, \"x\"); println!(\"{e}\"); }",
        "fn main() { let e = std::io::Error::other(\"x\"); println!(\"{e} {:?}\", e.kind()); }",
    ] {
        let shown = printed(&format!("{source}\nmain();"));
        assert!(shown.starts_with("x"), "{source}\n{shown}");
    }
}

#[test]
fn language_std_items_rawr_cannot_run_fail_at_their_use() {
    // The `use` resolves: std has the item, and nothing names it.
    run("use std::sync::mpsc::sync_channel;\nuse std::sync::RwLock;\npub fn run() -> i64 { 1 } run()");
    for (source, path) in [
        (
            "use std::sync::Condvar;\npub fn run() -> i64 { let c = Condvar::new(); 0 } run()",
            "std::sync::Condvar::new",
        ),
        (
            "use std::sync::RwLock;\nfn take(m: RwLock<i64>) {}\npub fn run() -> i64 { 0 } run()",
            "std::sync::RwLock",
        ),
        (
            "pub fn run() -> i64 { let x: Option<std::num::NonZeroU8> = None; 0 } run()",
            "std::num::NonZeroU8",
        ),
    ] {
        let error = rejected(source);
        assert!(
            error.contains(&format!("rawr doesn't run `{path}` yet")),
            "{source}\n{error}"
        );
    }
}

/// D711 step 2: a program implements std's `FromStr`, whose declaration is
/// std's, and `parse` is an ordinary `FromStr` lookup, by the turbofish or
/// the expected type, with the impl's `Err` as the error. Expected output
/// from rustc.
#[test]
fn language_std_trait_from_str_for_a_program_type() {
    assert_eq!(
        printed(
            r#"
use std::str::FromStr;
#[derive(Debug)]
struct Rgb(u8, u8, u8);
impl FromStr for Rgb {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.split(',').collect();
        if parts.len() != 3 {
            return Err(format!("bad {s}"));
        }
        let r = parts[0].trim().parse::<u8>().map_err(|e| e.to_string())?;
        let g = parts[1].trim().parse::<u8>().map_err(|e| e.to_string())?;
        let b = parts[2].trim().parse::<u8>().map_err(|e| e.to_string())?;
        Ok(Rgb(r, g, b))
    }
}
fn get(s: &str) -> Result<Rgb, String> {
    let c: Rgb = s.parse()?;
    Ok(c)
}
fn main() {
    println!("{:?}", "1,2,3".parse::<Rgb>());
    println!("{:?}", get("4, 5, 6"));
    println!("{:?}", get("x"));
    println!("{:?}", get("1,2,300"));
    println!("{:?}", Rgb::from_str("7,8,9"));
    let r: Result<i64, _> = FromStr::from_str("5");
    println!("{:?} {:?}", r, i32::from_str("12"));
}
main();
"#
        ),
        "Ok(Rgb(1, 2, 3))\nOk(Rgb(4, 5, 6))\nErr(\"bad x\")\n\
         Err(\"number too large to fit in target type\")\nOk(Rgb(7, 8, 9))\nOk(5) Ok(12)\n"
    );
}

/// `AsRef<str>` for a program's type: its `as_ref` called directly and
/// through a bound (rustc's output).
#[test]
fn language_std_trait_as_ref_for_a_program_type() {
    assert_eq!(
        printed(
            r#"
struct Name(String);
impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
fn show<S: AsRef<str>>(s: S) -> usize {
    s.as_ref().len()
}
fn main() {
    let n = Name("abc".to_string());
    println!("{}", n.as_ref());
    println!("{}", show(Name("hello".to_string())));
}
main();
"#
        ),
        "abc\n5\n"
    );
}

/// `Deref` and `DerefMut` declare as std declares them, `DerefMut`'s
/// `Target` its `Deref` impl's, and `deref()` runs; a method found only
/// through the deref is found there (D711 step 3), as rustc prints `3`.
#[test]
fn language_std_trait_deref_declares_and_auto_derefs() {
    let source = |body: &str| {
        format!(
            r#"
use std::ops::{{Deref, DerefMut}};
struct Wrapper {{
    v: Vec<i32>,
}}
impl Deref for Wrapper {{
    type Target = Vec<i32>;
    fn deref(&self) -> &Vec<i32> {{
        &self.v
    }}
}}
impl DerefMut for Wrapper {{
    fn deref_mut(&mut self) -> &mut Vec<i32> {{
        &mut self.v
    }}
}}
fn main() {{
    let w = Wrapper {{ v: vec![1, 2, 3] }};
    {body}
}}
main();
"#
        )
    };
    assert_eq!(
        printed(&source(r#"println!("{}", w.deref().len());"#)),
        "3\n"
    );
    assert_eq!(printed(&source(r#"println!("{}", w.len());"#)), "3\n");
}

/// `TryFrom` for a program's type, through its own path (rustc's output).
#[test]
fn language_std_trait_try_from_for_a_program_type() {
    assert_eq!(
        printed(
            r#"
use std::convert::TryFrom;
#[derive(Debug)]
struct Even(u32);
impl TryFrom<u32> for Even {
    type Error = String;
    fn try_from(v: u32) -> Result<Self, Self::Error> {
        if v % 2 == 0 {
            Ok(Even(v))
        } else {
            Err(format!("{v} is odd"))
        }
    }
}
fn main() {
    println!("{:?}", Even::try_from(4));
    println!("{:?}", Even::try_from(5));
}
main();
"#
        ),
        "Ok(Even(4))\nErr(\"5 is odd\")\n"
    );
}

/// `IntoIterator` for a program's type, whose `IntoIter` is its own
/// iterator: `into_iter()` and a `for` over the value (rustc's output).
#[test]
fn language_std_trait_into_iterator_for_a_program_type() {
    assert_eq!(
        printed(
            r#"
struct Bag {
    items: Vec<i32>,
}
struct BagIter {
    items: Vec<i32>,
    at: usize,
}
impl Iterator for BagIter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        let item = self.items.get(self.at).copied();
        self.at += 1;
        item
    }
}
impl IntoIterator for Bag {
    type Item = i32;
    type IntoIter = BagIter;
    fn into_iter(self) -> BagIter {
        BagIter { items: self.items, at: 0 }
    }
}
fn main() {
    let b = Bag { items: vec![1, 2, 3] };
    let mut total = 0;
    for x in b.into_iter() {
        total += x;
    }
    println!("{total}");
    let c = Bag { items: vec![4, 5] };
    let mut more = 0;
    for x in c {
        more += x;
    }
    println!("{more}");
}
main();
"#
        ),
        "6\n9\n"
    );
}

/// `std::fmt::Write` for a program's type: its `write_str`, and `write!`,
/// which std's `write_fmt` hands to it (rustc's output).
#[test]
fn language_std_trait_fmt_write_for_a_program_type() {
    assert_eq!(
        printed(
            r#"
use std::fmt::{self, Write};
struct Upper {
    out: String,
}
impl Write for Upper {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.out.push_str(&s.to_uppercase());
        Ok(())
    }
}
fn main() {
    let mut u = Upper { out: String::new() };
    u.write_str("ab").unwrap();
    write!(u, "{}-{}", "x", 1).unwrap();
    writeln!(u, "!").unwrap();
    print!("{}", u.out);
}
main();
"#
        ),
        "ABX-1!\n"
    );
}

/// Trait-path calls resolve through method lookup, from std's table, not a
/// list (#711): `Iterator::next(&mut it)`, `FromStr::from_str`,
/// `Clone::clone_from` and `std::cmp`'s `*_by*` (rustc's output).
#[test]
fn language_std_trait_path_calls() {
    assert_eq!(
        printed(
            r#"
use std::str::FromStr;
fn main() {
    let v = vec![3, 1, 2];
    let mut it = v.iter();
    println!("{:?}", Iterator::next(&mut it));
    println!("{:?}", i32::from_str("12"));
    let r: Result<i64, _> = FromStr::from_str("5");
    println!("{:?}", r);
    let mut a = String::from("a");
    let b = String::from("bb");
    Clone::clone_from(&mut a, &b);
    println!("{a}");
    println!("{}", std::cmp::max_by_key(-3i32, 2, |x: &i32| x.abs()));
    println!("{}", std::cmp::min_by(5, 4, |a: &i32, b: &i32| a.cmp(b)));
}
main();
"#
        ),
        "Some(3)\nOk(12)\nOk(5)\nbb\n-3\n4\n"
    );
}

/// rustc's errors for an impl of a std trait that misses an item (E0046)
/// and an impl of a trait nothing declares (E0405).
#[test]
fn language_std_trait_errors_are_rustcs() {
    let error = rejected_run(
        r#"
use std::str::FromStr;
struct S;
impl FromStr for S {
    type Err = ();
}
fn main() {}
main();
"#,
    );
    assert!(
        error.contains("not all trait items implemented, missing: `from_str`"),
        "{error}"
    );
    let error = rejected_run("struct S;\nimpl Frobnicate for S {}\nfn main() {}\nmain();");
    assert!(
        error.contains("cannot find trait `Frobnicate` in this scope"),
        "{error}"
    );
}

/// The error a program is refused with, run as `?play` runs it.
fn rejected_run(source: &str) -> String {
    match Compiler::new(&Engine::new()).run(source) {
        Ok(()) => panic!("Rust rejects this program, but it ran: {source}"),
        Err(error) => error.to_string(),
    }
}

// Real `Rc` and `Arc` (D712.2, #748). Each expected text is what rustc's
// build of the same program prints.

#[test]
fn language_rc_counts_and_ptr_eq_are_rusts() {
    let printed = printed(
        r#"
        use std::rc::Rc;
        use std::sync::Arc;
        fn count(values: &Rc<Vec<i32>>) -> usize { Rc::strong_count(values) }
        fn total(values: Rc<Vec<i32>>) -> i32 { values.iter().sum() }
        fn main() {
            let a = Rc::new(5);
            println!("{}", Rc::strong_count(&a));
            let b = Rc::clone(&a);
            println!("{}", Rc::strong_count(&a));
            {
                let c = a.clone();
                println!("{} {}", Rc::strong_count(&c), *c + 1);
            }
            println!("{}", Rc::strong_count(&a));
            println!("{} {}", Rc::ptr_eq(&a, &b), Rc::ptr_eq(&a, &Rc::new(5)));
            println!("{}", a == Rc::new(5));
            drop(b);
            println!("{}", Rc::strong_count(&a));
            let moved = a;
            println!("{}", Rc::strong_count(&moved));
            let numbers = Rc::new(vec![1, 2, 3]);
            let held = vec![Rc::clone(&numbers), Rc::clone(&numbers)];
            println!("{} {} {}", count(&numbers), held.len(), numbers[1]);
            println!("{} {}", total(Rc::clone(&numbers)), count(&numbers));
            drop(held);
            println!("{}", count(&numbers));
            let closure = {
                let captured = Rc::clone(&numbers);
                move || captured.len()
            };
            println!("{} {}", closure(), count(&numbers));
            drop(closure);
            println!("{}", count(&numbers));
            let shared = Arc::new(String::from("arc"));
            let other = Arc::clone(&shared);
            println!("{} {} {}", other.to_uppercase(), Arc::strong_count(&shared), Arc::ptr_eq(&shared, &other));
            println!("{:?} {:?}", Rc::try_unwrap(moved), Rc::try_unwrap(Rc::clone(&numbers)).is_err());
        }
        main();
        "#,
    );
    assert_eq!(
        printed,
        "1\n2\n3 6\n2\ntrue false\ntrue\n1\n1\n3 2 2\n6 3\n1\n3 2\n1\nARC 2 true\nOk(5) true\n"
    );
}

#[test]
fn language_rc_refcell_changes_show_through_every_clone() {
    let printed = printed(
        r#"
        use std::cell::RefCell;
        use std::rc::{Rc, Weak};
        #[derive(Debug)]
        struct Node {
            value: i32,
            parent: RefCell<Weak<Node>>,
            children: RefCell<Vec<Rc<Node>>>,
        }
        #[derive(Clone)]
        struct Holder { log: Rc<RefCell<Vec<String>>> }
        fn main() {
            let shared = Rc::new(RefCell::new(vec![1, 2]));
            let other = Rc::clone(&shared);
            other.borrow_mut().push(3);
            println!("{:?} {}", shared.borrow(), shared.borrow().len());
            let holder = Holder { log: Rc::new(RefCell::new(Vec::new())) };
            let copy = holder.clone();
            copy.log.borrow_mut().push(String::from("a"));
            holder.log.borrow_mut().push(String::from("b"));
            println!("{:?} {}", holder.log.borrow(), Rc::strong_count(&copy.log));
            let leaf = Rc::new(Node {
                value: 3,
                parent: RefCell::new(Weak::new()),
                children: RefCell::new(vec![]),
            });
            println!("{:?}", leaf.parent.borrow().upgrade().map(|p| p.value));
            let branch = Rc::new(Node {
                value: 5,
                parent: RefCell::new(Weak::new()),
                children: RefCell::new(vec![Rc::clone(&leaf)]),
            });
            *leaf.parent.borrow_mut() = Rc::downgrade(&branch);
            println!("{:?}", leaf.parent.borrow().upgrade().map(|p| p.value));
            println!("{} {}", Rc::strong_count(&branch), Rc::weak_count(&branch));
            println!("{} {}", Rc::strong_count(&leaf), Rc::weak_count(&leaf));
            println!("{}", branch.children.borrow()[0].value);
        }
        main();
        "#,
    );
    assert_eq!(
        printed,
        "[1, 2, 3] 3\n[\"a\", \"b\"] 2\nNone\nSome(5)\n1 1\n2 0\n3\n"
    );
}

#[test]
fn language_weak_upgrades_until_the_last_rc_drops() {
    let printed = printed(
        r#"
        use std::rc::{Rc, Weak};
        use std::sync::Arc;
        fn main() {
            let weak: Weak<i32> = {
                let strong = Rc::new(7);
                let weak = Rc::downgrade(&strong);
                println!("{:?} {} {}", weak.upgrade(), Rc::weak_count(&strong), weak.strong_count());
                weak
            };
            println!("{:?} {} {}", weak.upgrade(), weak.strong_count(), weak.weak_count());
            let a = Rc::new(1);
            let w = Rc::downgrade(&a);
            let w2 = w.clone();
            println!("{} {}", Rc::weak_count(&a), w.ptr_eq(&w2));
            drop(a);
            println!("{} {:?}", w.upgrade().is_none(), w2);
            let empty: Weak<String> = Weak::new();
            println!("{}", empty.upgrade().is_none());
            let arc = Arc::new(2);
            let arc_weak = Arc::downgrade(&arc);
            println!("{:?}", arc_weak.upgrade().map(|value| *value + 1));
            drop(arc);
            println!("{:?}", arc_weak.upgrade());
        }
        main();
        "#,
    );
    assert_eq!(
        printed,
        "Some(7) 1 2\nNone 0 0\n2 true\ntrue (Weak)\ntrue\nSome(3)\nNone\n"
    );
}

#[test]
fn language_rc_get_mut_and_make_mut_are_rusts() {
    let printed = printed(
        r#"
        use std::rc::Rc;
        use std::sync::Arc;
        fn main() {
            let mut x = Rc::new(10);
            *Rc::get_mut(&mut x).unwrap() += 5;
            println!("{}", x);
            let y = Rc::clone(&x);
            println!("{}", Rc::get_mut(&mut x).is_none());
            drop(y);
            if let Some(v) = Rc::get_mut(&mut x) {
                *v = 40;
            }
            println!("{}", x);
            let weak = Rc::downgrade(&x);
            println!("{}", Rc::get_mut(&mut x).is_none());
            drop(weak);
            let mut data = Rc::new(vec![1, 2]);
            let other = Rc::clone(&data);
            Rc::make_mut(&mut data).push(3);
            println!("{:?} {:?} {}", data, other, Rc::ptr_eq(&data, &other));
            *Rc::make_mut(&mut data) = vec![9];
            println!("{:?} {}", data, Rc::strong_count(&data));
            let mut text = Arc::new(String::from("a"));
            Arc::make_mut(&mut text).push('b');
            println!("{}", text);
        }
        main();
        "#,
    );
    assert_eq!(
        printed,
        "15\ntrue\n40\ntrue\n[1, 2, 3] [1, 2] false\n[9] 1\nab\n"
    );
}

#[test]
fn language_rc_is_not_send() {
    let error = rejected(
        r#"
        use std::rc::Rc;
        use std::sync::Arc;
        fn require<T: Send>(value: T) -> T { value }
        pub fn run() -> i64 {
            let shared = require(Arc::new(1));
            let local = require(Rc::new(2));
            *shared + *local
        }
        run()
        "#,
    );
    // rustc's E0277.
    assert!(
        error.contains("`Rc<i64>` cannot be sent between threads safely"),
        "{error}"
    );
    // An `Arc` of what isn't `Sync`, as a `RefCell`, isn't `Send` either,
    // and rustc names the `RefCell`.
    let error = rejected(
        r#"
        use std::cell::RefCell;
        use std::sync::Arc;
        fn require<T: Send>(value: T) -> T { value }
        pub fn run() -> i64 {
            let shared = require(Arc::new(RefCell::new(1)));
            let value = *shared.borrow();
            value
        }
        run()
        "#,
    );
    assert!(
        error.contains("`RefCell<i64>` cannot be shared between threads safely"),
        "{error}"
    );
}

/// The never type `!`: a `-> !` function whose body diverges by
/// `panic!`, `loop {}`, `unreachable!`, `todo!` or another `-> !` call; a
/// call of one in an `if` or `match` arm, a `let` initialiser and a
/// `let .. else`; a `|| -> !` closure; `return`, `break`, `continue` and
/// `panic!` in value positions; and a `fn(..) -> !` pointer. The output
/// is rustc's build of the same program.
#[test]
fn language_never_type_diverges_as_rustc_runs_it() {
    let output = printed(
        r#"
fn fail(msg: &str) -> ! {
    panic!("{msg}")
}
fn spin() -> ! {
    loop {}
}
fn never_here() -> ! {
    unreachable!()
}
fn later() -> ! {
    todo!()
}
fn relay(msg: &str) -> ! {
    return fail(msg);
}
fn pick(n: i32) -> i32 {
    if n > 0 { n } else { fail("negative") }
}
fn first(v: &[i32]) -> i32 {
    let Some(x) = v.first() else { fail("empty") };
    *x
}
fn parse(s: &str) -> u8 {
    match s.parse::<u8>() {
        Ok(v) => v,
        Err(_) => return 0,
    }
}
fn label(n: i32) -> &'static str {
    match n {
        0 => "zero",
        1 => "one",
        _ => unreachable!("only 0 or 1"),
    }
}
trait Fails {
    fn fail(&self, why: &str) -> !;
    fn checked(&self, n: i32) -> i32 {
        if n < 0 { self.fail("negative") } else { n }
    }
}
struct Loud;
impl Fails for Loud {
    fn fail(&self, why: &str) -> ! {
        panic!("loud: {why}")
    }
}
fn main() {
    println!("{}", pick(3));
    let x: u32 = match Some(1) {
        Some(v) => v,
        None => fail("none"),
    };
    println!("{x}");
    println!("{}", first(&[4, 5]));
    println!("{} {}", parse("7"), parse("x"));
    println!("{} {}", label(0), label(1));
    let s: String = if x > 0 { String::from("pos") } else { panic!("no") };
    println!("{s}");
    let mut total = 0;
    for i in 0..10 {
        let v: i32 = if i % 2 == 0 { i } else { continue };
        let w: i32 = if v < 8 { v } else { break };
        total += w;
    }
    println!("{total}");
    let bail = || -> ! { fail("closure") };
    let pick2 = |n: i32| -> i32 { if n > 0 { n } else { bail() } };
    println!("{}", pick2(9));
    let f: fn(&str) -> ! = fail;
    let y: i32 = if x == 1 { 5 } else { f("ptr") };
    println!("{y}");
    let v: Vec<i32> = (1..4).map(|n| if n > 0 { n * 2 } else { spin() }).collect();
    println!("{v:?}");
    let pointers: Vec<fn() -> !> = vec![never_here, later];
    println!("{} {}", pointers.len(), Loud.checked(6));
    let r: Result<u8, String> = Ok(4);
    let m = r.unwrap_or_else(|e| panic!("{e}"));
    println!("{m}");
}
main();
"#,
    );
    assert_eq!(
        output,
        "3\n1\n4\n7 0\nzero one\npos\n12\n9\n5\n[2, 4, 6]\n2 6\n4\n"
    );
    let error = Compiler::new(&Engine::new())
        .run(
            "fn fail(msg: &str) -> ! { panic!(\"{msg}\") }\n\
             fn relay(msg: &str) -> ! { return fail(msg); }\n\
             fn main() { relay(\"the end\") }\nmain();",
        )
        .expect_err("a `-> !` call that panics ends the run with its panic");
    assert!(error.to_string().contains("the end"), "{error}");
}

/// `std::process::exit` and `std::process::abort` are `-> !`: rustc's
/// program ends there, so nothing after the call runs. A program its
/// engine grants no process (`?play`) ends its run instead of the host's
/// process.
#[test]
fn language_process_exit_and_abort_end_the_program() {
    let output = printed(
        r#"
use std::process;
fn quit(code: i32) -> ! {
    process::exit(code)
}
fn main() {
    println!("before");
    let n: u8 = match 2 {
        2 => quit(3),
        _ => 0,
    };
    println!("after {n}");
}
main();
"#,
    );
    assert_eq!(output, "before\n");
    let output = printed(
        r#"
fn main() {
    println!("aborting");
    let n: u8 = if true { std::process::abort() } else { 1 };
    println!("{n}");
}
main();
"#,
    );
    assert_eq!(output, "aborting\n");
    // `exit` takes std's `i32`, as a typed variable or a literal.
    let error = rejected("fn main() { let code: i64 = 1; std::process::exit(code) } main(); 0");
    assert!(error.contains("expected `i32`, found `i64`"), "{error}");
}

/// A Rust string literal holds the line breaks written in it, in a `const`
/// item and in a body.
#[test]
fn language_string_literals_span_lines() {
    let value = run(
        "const RESULTS: &str = \"a,b\nc,d\";\npub fn run() -> i64 {\n    let more = \"e\nf\";\n    (RESULTS.lines().count() + more.len()) as i64\n}\nrun()",
    );
    assert_eq!(value, 5);
}

#[test]
fn a_let_without_a_value_takes_its_first_assignment() {
    // rustlings' lifetimes2, with the borrow kept in its scope.
    let value = run(r#"
        fn longest<'a>(x: &'a str, y: &'a str) -> &'a str {
            if x.len() > y.len() { x } else { y }
        }
        fn pick(c: bool) -> i64 {
            let x;
            if c {
                x = 1;
            } else {
                x = 2;
            }
            x
        }
        pub fn run() -> i64 {
            let a: i64;
            a = 5;
            let mut c;
            c = 1;
            c += 2;
            let s;
            let t = String::from("long");
            {
                s = longest(&t, "xyz");
            }
            let n;
            loop {
                n = 7;
                break;
            }
            a * 1000 + c * 100 + (s.len() as i64) * 10 + n + pick(true) + pick(false)
        }
        run()
    "#);
    assert_eq!(value, 5000 + 300 + 40 + 7 + 1 + 2);
}

#[test]
fn a_numbers_into_is_the_type_its_use_needs() {
    let value = run(r#"
        pub fn run() -> i64 {
            let n: u8 = 42;
            let wide: u16 = n.into();
            let mut numbers: Vec<i16> = Vec::new();
            numbers.push(n.into());
            let m: i8 = -1;
            numbers.push(m.into());
            (wide as i64) * 100 + numbers.iter().map(|x| *x as i64).sum::<i64>()
        }
        run()
    "#);
    assert_eq!(value, 4200 + 41);
}

#[test]
fn a_cow_of_a_slice_indexes_and_comes_from_a_vec() {
    // rustlings' smart_pointers4.
    let value = run(r#"
        use std::borrow::Cow;
        fn abs_all(input: &mut Cow<[i32]>) {
            for ind in 0..input.len() {
                let value = input[ind];
                if value < 0 {
                    input.to_mut()[ind] = -value;
                }
            }
        }
        pub fn run() -> i64 {
            let vec = vec![-1, 0, 1];
            let mut input = Cow::from(&vec);
            abs_all(&mut input);
            let owned = matches!(input, Cow::Owned(_));
            let kept = vec![0, 1, 2];
            let mut borrowed = Cow::from(&kept);
            abs_all(&mut borrowed);
            let still = matches!(borrowed, Cow::Borrowed(_));
            input.iter().map(|x| *x as i64).sum::<i64>() * 10
                + if owned { 1 } else { 0 }
                + if still { 2 } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 20 + 1 + 2);
}

#[test]
fn a_slice_into_a_cow_field_takes_the_from_of_the_field() {
    // `impl<'a, T: Clone> From<&'a [T]> for Cow<'a, [T]>`, picked by the
    // field's type (#2063).
    let value = run(r#"
        use std::borrow::Cow;
        struct Settings { fonts: Vec<Cow<'static, [u8]>>, first: Cow<'static, [u8]> }
        const FONT: &'static [u8] = &[1, 2, 3];
        pub fn run() -> i64 {
            let settings = Settings { fonts: vec![FONT.into()], first: FONT.into() };
            let borrowed = matches!(settings.first, Cow::Borrowed(_));
            (settings.fonts[0].len() + settings.first.len()) as i64 * 10
                + if borrowed { 1 } else { 0 }
        }
        run()
    "#);
    assert_eq!(value, 61);
}

#[test]
fn a_try_into_annotated_with_an_open_error_takes_its_impls() {
    // rustlings' conversions4: `Result<Color, _>` is the impl's error.
    let value = run(r#"
        #[derive(Debug, PartialEq)]
        struct Color(u8);
        #[derive(Debug, PartialEq)]
        enum Bad { Range }
        impl TryFrom<[i16; 1]> for Color {
            type Error = Bad;
            fn try_from(arr: [i16; 1]) -> Result<Self, Self::Error> {
                u8::try_from(arr[0]).map(Color).map_err(|_| Bad::Range)
            }
        }
        pub fn run() -> i64 {
            let c: Result<Color, _> = [183].try_into();
            let text = format!("{c:?}");
            let d: Result<Color, _> = [300].try_into();
            assert_eq!(d, Err(Bad::Range));
            c.unwrap().0 as i64 + text.len() as i64 * 1000
        }
        run()
    "#);
    assert_eq!(value, 183 + "Ok(Color(183))".len() as i64 * 1000);
}

#[test]
fn a_path_to_a_std_types_method_is_a_function_value() {
    // rustlings' iterators5: `HashMap::values` is a `fn(&HashMap<K, V>) ->
    // Values<K, V>`, which `flat_map` takes. Each path's first input is
    // the receiver, as std declares it; a std trait's method and an
    // associated function are values too. The value is rustc's.
    let value = run(r#"
        use std::collections::HashMap;
        #[derive(Clone, Copy, PartialEq)]
        enum Progress { None, Some, Complete }
        fn count_collection(collection: &[HashMap<String, Progress>], value: Progress) -> usize {
            collection
                .iter()
                .flat_map(HashMap::values)
                .filter(|val| **val == value)
                .count()
        }
        pub fn run() -> i64 {
            let mut first = HashMap::new();
            first.insert(String::from("variables1"), Progress::Complete);
            first.insert(String::from("functions1"), Progress::Some);
            let mut second = HashMap::new();
            second.insert(String::from("hashmaps1"), Progress::Complete);
            second.insert(String::from("move1"), Progress::None);
            let maps = [first, second];
            let complete = count_collection(&maps, Progress::Complete) as i64;
            let keys: usize = maps.iter().map(HashMap::len).sum();
            let words = vec![String::from("ab"), String::from(" cde ")];
            let lengths: Vec<usize> = words.iter().map(String::len).collect();
            let trimmed: Vec<usize> =
                words.iter().map(String::as_str).map(str::trim).map(str::len).collect();
            let upper: String = "rawr"
                .chars()
                .collect::<Vec<char>>()
                .iter()
                .map(char::to_ascii_uppercase)
                .collect();
            let some = [Some(1), None, Some(3)].iter().filter(|o| Option::is_some(o)).count() as i64;
            let widest = vec![vec![1, 2, 3], vec![4]].iter().map(Vec::len).fold(0, std::cmp::max) as i64;
            let counted: usize = vec![vec![1, 2], vec![3]].iter().map(|v| v.iter()).map(Iterator::count).sum();
            let largest = [4, 9, 2].into_iter().fold(i32::MIN, i32::max) as i64;
            let empty = None.unwrap_or_else(String::new).len() as i64;
            let letter = Some(114).and_then(char::from_u32) == Some('r');
            let pointer: fn(&str) -> usize = str::len;
            complete * 1_000_000_000
                + keys as i64 * 100_000_000
                + (lengths[0] * 10 + lengths[1]) as i64 * 1_000_000
                + (trimmed[0] * 10 + trimmed[1]) as i64 * 10_000
                + (upper == "RAWR") as i64 * 1000
                + some * 100
                + widest * 10
                + counted as i64
                + largest * 100_000_000_000
                + empty
                + letter as i64 * 1_000_000_000_000
                + pointer("abcd") as i64 * 10_000_000_000_000
        }
        run()
    "#);
    assert_eq!(value, 41902425231233);
}

#[test]
fn a_path_to_a_std_types_method_calls_it_on_its_first_argument() {
    // `Vec::len(&v)` is `v.len()`; `String::push_str(&mut s, ..)` changes
    // `s`. The value is rustc's.
    let value = run(r#"
        use std::collections::HashMap;
        pub fn run() -> i64 {
            let v = vec![1, 2, 3];
            let mut m = HashMap::new();
            m.insert(1, 40);
            let mut s = String::from("ab");
            String::push_str(&mut s, "cd");
            let mut grown = Vec::new();
            Vec::push(&mut grown, 7);
            let a = Vec::len(&v) as i64;
            let b = *HashMap::get(&m, &1).unwrap() as i64;
            let c = str::len(" xyz ".trim()) as i64;
            let d = String::len(&s) as i64;
            let e = char::to_ascii_uppercase(&'q') == 'Q';
            let f = Option::is_some(&Some(1));
            let g = i32::max(3, 8) as i64;
            let h = Vec::is_empty(&grown);
            a + b * 10 + c * 1000 + d * 10_000 + e as i64 * 100_000 + f as i64 * 1_000_000
                + g * 10_000_000 + h as i64 * 100_000_000 + grown[0] as i64 * 1_000_000_000
        }
        run()
    "#);
    assert_eq!(value, 7081143403);
}

#[test]
fn a_path_to_a_std_method_is_refused_where_rustc_refuses_it() {
    // A path doesn't autoderef: `String::trim` is `str`'s (E0599). A
    // `fn(&char) -> char` is no `FnMut(char)` (E0631).
    let message = rejected("pub fn run() -> i64 { let f = String::trim; 0 } run()");
    assert!(
        message.contains("Unknown member 'String::trim'"),
        "{message}"
    );
    let message = rejected(
        "pub fn run() -> i64 { let v: Vec<char> = \"ab\".chars().map(char::to_ascii_uppercase).collect(); 0 } run()",
    );
    assert!(
        message.contains("type mismatch in function arguments")
            && message.contains("fn(&char) -> _"),
        "{message}"
    );
}

#[test]
fn a_let_of_a_value_that_never_comes_takes_any_use() {
    // ?play's wrapping of a snippet that ends in an endless loop: the
    // block's value never comes, so its local is any type its uses need,
    // and nothing settling it is no error, as rustc falls back on `!`.
    let value = run(r#"
        fn block(n: i64) -> i64 {
            let mut n = n;
            let v = { if n > 0 { return n * 2; } loop { n += 1; } };
            let d = format!("{:?}", v);
            if d != "()" { println!("{}", d); }
            0
        }
        pub fn run() -> i64 { block(21) }
        run()
    "#);
    assert_eq!(value, 42);
}

/// A type variable only a diverging expression is coerced into falls back
/// to `!` once the body is read, as rustc's edition 2024 fallback makes
/// it: a generic function's or closure's output, an `Option`'s element and
/// a `match` whose arms all diverge each check, and `!` and `Option<!>`
/// are `Debug`. The output is rustc's build of the same program.
#[test]
fn a_variable_only_a_diverging_expression_constrains_falls_back_to_never() {
    let value = run(r#"
        fn id<T>(t: T) -> T { t }
        fn call<F: FnOnce() -> T, T>(f: F) -> T { f() }
        pub fn run() -> i64 {
            let n = 3;
            if n < 0 {
                let a = id(loop {});
                let b = call(|| panic!());
                let c = Some(unreachable!());
                let d = match n { 0 => panic!(), _ => loop {} };
                let f = || -> _ { todo!() };
                let e = f();
                println!("{:?} {:?} {:?} {:?} {:?}", a, b, c, d, e);
            }
            n
        }
        run()
    "#);
    assert_eq!(value, 3);
}

/// `return` and `break` take a value only when an expression begins after
/// them, as rustc's parser reads them: before `)`, `]`, `,` or `}` each ends
/// with no value. The output is rustc's build of the same program.
#[test]
fn a_jump_before_a_closing_token_takes_no_value() {
    let value = run(r#"
        fn unit(fail: bool, n: &mut i64) {
            if fail {
                let o: Option<()> = Some(return);
                let _ = o;
            }
            *n += 1;
        }
        fn take(_: ()) -> i64 { 0 }
        fn early() -> i64 { take(return 2) }
        pub fn run() -> i64 {
            let mut n = 0;
            loop {
                n += 1;
                let _v: Vec<()> = vec![break];
            }
            loop {
                let _t = (break, 1);
            }
            let s = match n { 0 => return 0, _ => 4 };
            let mut m = 0;
            unit(true, &mut m);
            unit(false, &mut m);
            m + early() + s + n
        }
        run()
    "#);
    assert_eq!(value, 8);
}

/// A module and a function of one name bind in Rust's two namespaces:
/// `use parts::badge::{self, badge};` brings in both, so
/// `badge::Secondary::weight()` goes through the module and `badge("..")`
/// calls the function, as two `use` lines do and a glob beside the
/// module's import does. Two functions, or a module and a struct, of one
/// name share a namespace: rustc's E0252.
#[test]
fn language_a_module_and_a_function_of_one_name_import_together() {
    let parts = r#"mod parts {
    pub mod badge {
        pub struct Secondary;

        impl Secondary {
            pub fn weight() -> i64 {
                40
            }
        }

        pub fn badge(label: &str) -> i64 {
            label.len() as i64
        }
    }

    pub fn label(text: &str) -> i64 {
        text.len() as i64 * 2
    }
}
"#;
    let call = "pub fn run() -> i64 { badge(\"ab\") + badge::Secondary::weight() }\nrun()";
    for imports in [
        "use parts::badge::{self, badge};",
        "use parts::badge::badge;\nuse parts::badge;",
        "use parts::badge;\nuse parts::badge::badge;",
        "use parts::badge;\nuse parts::badge::*;",
    ] {
        assert_eq!(run(&format!("{parts}{imports}\n{call}")), 42, "{imports}");
    }
    for imports in [
        "use parts::badge::badge;\nuse parts::label as badge;",
        "use parts::badge;\nuse parts::badge::Secondary as badge;",
    ] {
        let program = format!("{parts}{imports}\n{call}");
        let error = Compiler::new(&Engine::new())
            .compile(&program)
            .map(|_| ())
            .expect_err("rustc refuses two imports of one name in one namespace");
        let source = rawr_runtime::diagnostic::Source::new("main.rs", &program).unwrap();
        let report = error.report(source).unwrap();
        assert_eq!(
            (report.code().as_str(), report.message()),
            ("E0252", "the name `badge` is defined multiple times"),
            "{imports}"
        );
    }
}

/// A module re-exports a function of its child module's name beside the
/// child, as iced's widget module does with `pub use button::{button,
/// Press};` after `mod button;`: the function binds the value namespace and
/// the module the type namespace, so it is no E0255. A call through the
/// parent, or a `use` of the name from another module, reaches the function
/// whether the child is private or public; rustc prints 42 6 6 for both.
#[test]
fn language_a_function_re_exported_beside_its_module_binds_the_value_namespace() {
    for visibility in ["", "pub "] {
        let program = format!(
            r#"mod ui {{
    {visibility}mod button {{
        pub struct Press(pub i64);

        pub fn button(n: i64) -> Press {{
            Press(n * 2)
        }}
    }}

    pub use button::{{button, Press}};

    pub fn local() -> i64 {{
        button(1).0 + button::button(2).0
    }}
}}

mod other {{
    use crate::ui::button;

    pub fn twice() -> i64 {{
        button(3).0
    }}
}}

use ui::Press;

pub fn main() -> i64 {{
    let pressed: Press = ui::button(21);
    pressed.0 * 100 + ui::local() * 10 + other::twice()
}}
main()"#
        );
        assert_eq!(run(&program), 4266, "{visibility}mod button");
    }
}

/// The program's own unit struct, named by any path in the value
/// namespace, is its value, and an uncalled tuple struct is its
/// constructor as a function, as rustc reads `parts::badge::Secondary`,
/// `badge::Secondary` after `use parts::badge;` and `.map(badge::Wrap)`.
/// So is a unit struct's path before the block of a `match` or an `if
/// let`, where no struct literal stands (#1327).
#[test]
fn language_a_program_struct_by_path_is_its_value() {
    let parts = r#"mod parts {
    pub mod badge {
        pub struct Secondary;

        impl Secondary {
            pub fn weight(&self) -> i64 {
                40
            }
        }

        pub struct Wrap(pub i64);

        pub fn badge(label: &str) -> i64 {
            label.len() as i64
        }
    }
}
"#;
    let calls = [
        ("", "parts::badge::Secondary.weight()"),
        ("", "crate::parts::badge::Secondary.weight()"),
        ("use parts::badge;", "badge::Secondary.weight()"),
        (
            "use parts::badge::{self, badge};",
            "badge(\"\") + badge::Secondary.weight()",
        ),
        (
            "use parts::badge;",
            "(|| { let s = badge::Secondary; s.weight() })()",
        ),
        ("", "Some(40).map(parts::badge::Wrap).unwrap().0"),
        (
            "use parts::badge;",
            "[20, 20].into_iter().map(badge::Wrap).map(|w| w.0).sum()",
        ),
        (
            "",
            "match parts::badge::Secondary { parts::badge::Secondary => 40 }",
        ),
        (
            "use parts::badge;",
            "match badge::Secondary { badge::Secondary => 40 }",
        ),
        (
            "use parts::badge;",
            "if let badge::Secondary = badge::Secondary { 40 } else { 0 }",
        ),
        (
            "",
            "match parts::badge::Wrap(40) { parts::badge::Wrap(n) => n }",
        ),
    ];
    for (imports, value) in calls {
        let program = format!(
            "{parts}{imports}\npub fn run() -> i64 {{ let v: i64 = {value}; v + 2 }}\nrun()"
        );
        assert_eq!(run(&program), 42, "{value}");
    }
}

/// A single-file crate names its own items from the root: `crate::` and
/// `self::` in a type, a value, a call, a pattern and a `use`, as rustc
/// reads them (#1344). `super::` at the root is rustc's E0433.
#[test]
fn language_crate_and_self_paths_name_the_root_of_a_single_file() {
    let source = r#"
#[derive(Debug, Clone, Copy, PartialEq)]
enum Side { Left, Right }

struct Point { x: i64 }

const LIMIT: i64 = 3;

fn flip(side: crate::Side) -> self::Side {
    match side {
        crate::Side::Left => self::Side::Right,
        self::Side::Right => crate::Side::Left,
    }
}

use crate::Side::Left;
use self::Point as P;

fn main() {
    let s: self::Side = crate::Side::Right;
    let p: crate::Point = self::P { x: crate::LIMIT };
    let crate::Point { x } = p;
    println!("{:?} {:?} {} {}", crate::flip(s), self::flip(Left), x, Left == Side::Left);
}
main();
"#;
    assert_eq!(printed(source), "Left Right 3 true\n");
    let error = rejected("pub fn run() -> i64 { super::run() } run()");
    assert!(
        error.contains("too many leading `super` keywords"),
        "{error}"
    );
}

/// A module re-exports an enum's variant by `pub use`, one by name and
/// all by a glob, and the root uses them through the module, as rustc
/// does (#1345).
#[test]
fn language_pub_use_re_exports_a_variant_and_a_variant_glob() {
    let source = r#"mod kinds {
    #[derive(Debug)]
    pub enum Kind { Primary, Secondary }
    pub use self::Kind::Secondary;

    pub mod shades {
        #[derive(Debug)]
        pub enum Shade { Light, Dark(i64) }
        pub use Shade::*;
    }
}

use kinds::shades::{Dark, Light};

fn main() {
    let k = kinds::Secondary;
    let d = Dark(2);
    println!("{:?} {:?} {:?} {:?}", k, kinds::Kind::Primary, d, Light);
}
main();
"#;
    assert_eq!(printed(source), "Secondary Primary Dark(2) Light\n");
}

#[test]
fn language_turbofish_leaves_out_impl_trait_arguments() {
    // An argument-position `impl Trait` is no parameter a turbofish names,
    // as rustc fills only the written ones (#408, #578).
    let value = run_string(
        r#"
        trait Named { fn name(&self) -> String; }
        struct A;
        impl Named for A { fn name(&self) -> String { "a".to_string() } }
        fn tagged<T: Default + std::fmt::Debug>(named: impl Named) -> String {
            format!("{}{:?}", named.name(), T::default())
        }
        struct Holder;
        impl Holder {
            fn tagged<T: Default + std::fmt::Debug>(&self, named: impl Named) -> String {
                format!("{}{:?}", named.name(), T::default())
            }
        }
        pub fn run() -> String {
            format!("{} {}", tagged::<i64>(A), Holder.tagged::<bool>(A))
        }
        run()
    "#,
    );
    assert_eq!(value, "a0 afalse");
    // A turbofish naming the `impl Trait` too has one argument too many
    // (E0107).
    rejected(
        "trait Named { fn name(&self) -> i64; } struct A; \
         impl Named for A { fn name(&self) -> i64 { 1 } } \
         fn tagged<T>(named: impl Named) -> i64 { named.name() } \
         pub fn run() -> i64 { tagged::<i64, A>(A) } run()",
    );
}

/// An owned `self` gives up a part below its fields, as rustc moves it out
/// of the receiver (#1589); behind `&self` or `&mut self` it can't
/// (E0507).
#[test]
fn language_a_part_below_a_field_moves_out_of_an_owned_receiver() {
    let value = run(r#"
        struct Content { items: Vec<i64>, title: String }
        struct Page { content: Content, n: i64 }
        impl Page {
            fn items(mut self) -> Vec<i64> { self.n += 1; let items = self.content.items; items }
            fn title(self) -> String { let t = self.content.title; t }
        }
        pub fn run() -> i64 {
            let p = Page { content: Content { items: vec![1, 2], title: String::from("t") }, n: 0 };
            let q = Page { content: Content { items: vec![], title: String::from("abc") }, n: 0 };
            p.items().len() as i64 * 10 + q.title().len() as i64
        }
        run()
    "#);
    assert_eq!(value, 23);
    for receiver in ["&self", "&mut self"] {
        let error = rejected(&format!(
            "struct C {{ items: Vec<i64> }} struct P {{ content: C }} \
             impl P {{ fn items({receiver}) -> Vec<i64> {{ let items = self.content.items; items }} }} \
             pub fn run() -> i64 {{ 0 }} run()"
        ));
        assert!(
            error.contains("cannot move out of `self.content.items` which is behind a"),
            "{error}"
        );
        assert!(error.contains("E0507"), "{error}");
    }
}

/// An owned `self` is a local of its method: after a field moves out of
/// it, a use of that field or of all of `self` is rustc's E0382, and the
/// other fields stay usable (#1609).
#[test]
fn language_an_owned_receiver_is_partly_moved_after_its_field_moves_out() {
    let value = run(r#"
        struct Content { items: Vec<i64>, title: String }
        struct Page { content: Content, items: Vec<i64>, n: i64 }
        impl Page {
            fn rest(self) -> i64 { let a = self.items; self.n + a.len() as i64 }
            fn again(mut self) -> i64 {
                let a = self.items;
                self.items = vec![1, 2, 3];
                (self.items.len() + a.len()) as i64
            }
            fn whole(self) -> i64 { let p = self; p.n }
            fn nested(self) -> i64 { let t = self.content.title; t.len() as i64 + self.content.items.len() as i64 }
        }
        pub fn run() -> i64 {
            let page = || Page { content: Content { items: vec![7], title: String::from("ab") }, items: vec![1], n: 5 };
            page().rest() * 1000 + page().again() * 100 + page().whole() * 10 + page().nested()
        }
        run()
    "#);
    assert_eq!(value, 6 * 1000 + 4 * 100 + 5 * 10 + 3);
    for (body, message) in [
        (
            "let a = self.items; self.items.len() + a.len()",
            "borrow of moved value: `self.items`",
        ),
        (
            "let a = self.items; let p = self; a.len()",
            "use of partially moved value: `self`",
        ),
        (
            "let p = self; self.items.len()",
            "borrow of moved value: `self`",
        ),
        (
            "let a = self.content.items; self.content.items.len() + a.len()",
            "borrow of moved value: `self.content.items`",
        ),
    ] {
        let error = Compiler::new(&Engine::new())
            .compile(format!(
                "struct C {{ items: Vec<i64> }} struct P {{ content: C, items: Vec<i64> }} \
                 impl P {{ fn f(self) -> usize {{ {body} }} }} \
                 pub fn run() -> i64 {{ 0 }}"
            ))
            .expect_err("rustc rejects this program")
            .to_string();
        assert!(error.contains(message), "{body}: {error}");
        assert!(error.contains("E0382"), "{body}: {error}");
    }
}

#[test]
fn language_a_mut_destructuring_in_a_closure_binds_the_place() {
    // `&mut *r` of a `&mut` local the closure captured, one shadowing its
    // place's local, and a local of the closure's own each bind the place.
    let value = run_string(
        r#"
        pub fn run() -> String {
            let mut futures = (1, 2);
            let futures = &mut futures;
            let mut pair = (3, 4);
            let r = &mut pair;
            let mut f = || {
                let (a, ..) = &mut *futures;
                *a += 10;
                let (.., b) = &mut *r;
                *b += 20;
                let mut own = (5, 6);
                let (c, _) = &mut own;
                *c += 30;
                own.0
            };
            let own = f();
            format!("{:?} {:?} {}", futures, pair, own)
        }
        run()
    "#,
    );
    assert_eq!(value, "(11, 2) (3, 24) 35");
}

#[test]
fn language_const_generics_take_values_as_arguments() {
    // A const parameter's argument is a literal, a `{ .. }` block of a
    // constant expression or a `const`'s name, and the item reads the value
    // as `N`, as rustc evaluates each while it compiles.
    let value = run_string(
        r#"
        const SIZE: usize = 2;
        const DOUBLE: usize = SIZE * 2 + 1;
        #[derive(Default)]
        struct Buf<const N: usize> { used: usize }
        impl<const N: usize> Buf<N> {
            fn new() -> Self { Buf { used: 1 } }
            fn room(&self) -> usize { N - self.used }
            fn capacity() -> usize { N }
        }
        fn width<const N: usize>() -> usize { N * 10 }
        fn total<const N: usize>(buf: &Buf<N>) -> usize { buf.room() + width::<N>() }
        struct Flag<const ON: bool, const C: char>;
        impl<const ON: bool, const C: char> Flag<ON, C> {
            fn show(&self) -> String { format!("{ON}{C}") }
        }
        pub fn run() -> String {
            let a = Buf::<4>::new();
            let b: Buf<{ 1 + 2 + 3 }> = Buf::new();
            let c: Buf<DOUBLE> = Buf::default();
            let room = || a.room();
            format!(
                "{} {} {} {} {} {} {}",
                room(),
                b.room(),
                c.room(),
                total(&a),
                width::<{ SIZE * 4 }>(),
                Buf::<7>::capacity(),
                Flag::<true, 'x'>.show(),
            )
        }
        run()
    "#,
    );
    assert_eq!(value, "3 5 5 43 80 7 truex");
    // Two values are two types (E0308).
    rejected(
        "struct Buf<const N: usize>; impl<const N: usize> Buf<N> { fn new() -> Self { Buf } } \
         pub fn run() -> i64 { let b: Buf<3> = Buf::<4>::new(); 0 } run()",
    );
}

#[test]
fn language_an_array_length_may_be_a_const_parameter() {
    // `[T; N]` of a const parameter takes `N` from each use: a turbofish,
    // the array an argument or a field gives, or the type a result is
    // coerced into. `[x; N]` repeats as many times as the use gives.
    let value = run_string(
        r#"
        struct Buf<const N: usize> { data: [u8; N] }
        impl<const N: usize> Buf<N> {
            fn new() -> Self { Buf { data: [0; N] } }
            fn len(&self) -> usize { self.data.len() }
        }
        fn sum<const N: usize>(a: [i32; N]) -> i32 {
            let mut total = 0;
            for x in a { total += x; }
            total + N as i32
        }
        fn first<T: Copy, const N: usize>(a: [T; N]) -> T { a[0] }
        fn make<const N: usize>() -> [i64; N] { [7; N] }
        pub fn run() -> String {
            let b = Buf::<4>::new();
            let c: [i64; 3] = make();
            let d = Buf { data: [1, 2] };
            format!("{} {} {} {:?} {:?} {}", b.len(), sum([1, 2, 3]), first([5u8, 6]), c,
                make::<2>(), d.len())
        }
        run()
    "#,
    );
    assert_eq!(value, "4 9 5 [7, 7, 7] [7, 7] 2");
    // Two lengths are two types (E0308).
    rejected(
        "fn pair<const N: usize>(a: [u8; N], b: [u8; N]) -> usize { a.len() + b.len() } \
         pub fn run() -> usize { pair([1, 2], [3, 4, 5]) } run()",
    );
}

/// Destructuring assignment and assignment to a parenthesized place, as
/// rustc runs them (#2318): the value first, then each place left to
/// right. `cargo run` of the program prints the same.
#[test]
fn language_destructuring_assignment_prints_what_rustc_prints() {
    let source = r#"
struct S { f: i64, g: i64 }
struct T(i64, i64);
#[derive(Debug)]
struct U;
fn idx(n: usize) -> usize { println!("place {n}"); n }
fn val(n: i64) -> i64 { println!("value {n}"); n }
fn main() {
    let (mut a, mut b) = (1, 2);
    (a, b) = (b, a);
    println!("{a} {b}");
    let mut v = [0i64; 4];
    (v[idx(0)], v[idx(1)]) = (val(10), val(11));
    println!("{v:?}");
    let arr = [5, 6, 7];
    let (mut x, mut y);
    [x, y, _] = arr;
    println!("{x} {y}");
    [x, .., y] = arr;
    println!("{x} {y}");
    let s = S { f: 3, g: 4 };
    let f;
    S { f, .. } = s;
    println!("{f}");
    S { f: x, g: y } = s;
    println!("{x} {y}");
    T(x, y) = T(8, 9);
    println!("{x} {y}");
    _ = val(1);
    (x) = 1;
    let mut z = 0;
    let r = &mut z;
    (*r) = 2;
    println!("{x} {z}");
    ((a, b)) = (5, 6);
    let c;
    (a, (b, c)) = (7, (8, 9));
    println!("{a} {b} {c}");
    (a, ..) = (1, 2, 3);
    (.., b) = (1, 2, 3);
    println!("{a} {b}");
    (U, a) = (U, 4);
    println!("{a}");
    let mut t = (0, 0);
    (t.0, t.1) = (t.1 + 1, t.0 + 2);
    println!("{t:?}");
    let mut st = S { f: 0, g: 0 };
    (st.f, st.g) = (1, 2);
    println!("{} {}", st.f, st.g);
    let mut s1 = String::from("a"); let mut s2 = String::from("b");
    (s1, s2) = (s2, s1);
    println!("{s1} {s2}");
    let u = { (a, b) = (10, 20); a + b };
    println!("{u}");
    let w = ((a, b) = (1, 2));
    println!("{w:?}");
    let k = true;
    match k { true => (a, b) = (3, 4), false => {} }
    println!("{a} {b}");
    let mut cl = || (a, b) = (b, a);
    cl();
    println!("{a} {b}");
    [_, x, _] = arr;
    println!("{x}");
    (..) = (1, 2);
}
main();
"#;
    assert_eq!(
        printed(source),
        "2 1\nvalue 10\nvalue 11\nplace 0\nplace 1\n[10, 11, 0, 0]\n5 6\n5 7\n3\n3 4\n8 9\nvalue \
         1\n1 2\n7 8 9\n1 3\n4\n(1, 2)\n1 2\nb a\n30\n()\n3 4\n4 3\n6\n"
    );
}

/// Destructuring assignment to fields of `self`, through `Self`, a
/// one-variant enum, references, `IndexMut` elements, a macro and a match
/// arm, as rustc runs them (#2318).
#[test]
fn language_destructuring_assignment_reaches_every_place_rustc_does() {
    let source = r#"
use std::collections::HashMap;
struct P { a: i64, b: String }
impl P {
    fn swap(&mut self) { (self.a, self.b) = (self.a + 1, self.b.clone() + "!"); }
    fn reset(&mut self) { Self { a: self.a, .. } = P { a: 0, b: String::new() }; }
}
struct W(i64, i64);
impl W { fn flip(&mut self) { let w; Self(self.1, w) = Self(self.0, self.1); self.0 = w; } }
enum One { V(i64, i64) }
macro_rules! swap { ($a:ident, $b:ident) => { ($a, $b) = ($b, $a) }; }
fn main() {
    let s = String::from("kept");
    _ = s;
    println!("{s}");
    let mut p = P { a: 1, b: "x".into() };
    p.swap();
    println!("{} {}", p.a, p.b);
    p.reset();
    println!("{} {}", p.a, p.b);
    let mut w = W(1, 2);
    w.flip();
    println!("{} {}", w.0, w.1);
    let (mut x, mut y) = (0, 0);
    One::V(x, y) = One::V(3, 4);
    println!("{x} {y}");
    let mut z = 0;
    let r = &mut z;
    (*r, x) = (7, 8);
    println!("{z} {x}");
    let mut v = vec![1, 2, 3];
    [v[0], v[2]] = [v[2], v[0]];
    println!("{v:?}");
    (v[1], _) = (9, 0);
    println!("{v:?}");
    let (c, d);
    (c, d) = (1, 2);
    println!("{c} {d}");
    let k = true;
    if k { (x, y) = (y, x) }
    println!("{x} {y}");
    swap!(x, y);
    println!("{x} {y}");
    match k {
        true => (x, y) = HashMap::<i64, i64>::new().into_iter().fold((5, 6), |acc, _| acc),
        false => {}
    }
    println!("{x} {y}");
    let mut m = HashMap::new();
    m.insert(1, 0);
    (*m.get_mut(&1).unwrap(), x) = (11, 12);
    println!("{:?} {x}", m.get(&1));
    let mut o = Some(1);
    (o, x) = (None, 0);
    println!("{o:?} {x}");
    let mut t = ((1, 2), 3);
    ((t.0.1, t.0.0), t.1) = ((10, 20), 30);
    println!("{t:?}");
    (x,) = (99,);
    println!("{x}");
    () = ();
    let mut arr = [0; 3];
    (arr[0], arr[1]) = (arr[1] + 1, arr[0] + 2);
    println!("{arr:?}");
}
main();
"#;
    assert_eq!(
        printed(source),
        "kept\n2 x!\n0 x!\n2 1\n3 4\n7 8\n[3, 2, 1]\n[3, 9, 1]\n1 2\n4 8\n8 4\n5 6\nSome(11) \
         12\nNone 0\n((20, 10), 30)\n99\n[1, 2, 0]\n"
    );
}

/// A crate trait's methods are called where the trait is in scope, by a
/// glob, an `as _` import, a rename or a block's `use`, and refused where
/// it isn't, as rustc's E0599 (#2335).
#[test]
fn language_a_trait_method_needs_its_trait_in_scope() {
    let traits = r#"
        mod shapes {
            pub trait Area {
                fn area(&self) -> i64;
            }
            pub struct Square(pub i64);
            impl Area for Square {
                fn area(&self) -> i64 { self.0 * self.0 }
            }
            impl Area for i64 {
                fn area(&self) -> i64 { *self }
            }
        }
    "#;
    let value = run(&format!(
        r#"{traits}
        mod globbed {{
            use crate::shapes::*;
            pub fn area() -> i64 {{ Square(2).area() }}
        }}
        mod anonymous {{
            use crate::shapes::Area as _;
            pub fn area() -> i64 {{ 10.area() }}
        }}
        mod renamed {{
            use crate::shapes::Area as Measured;
            pub fn area(s: &crate::shapes::Square) -> i64 {{ s.area() }}
        }}
        pub fn run() -> i64 {{
            use shapes::Area;
            globbed::area() + anonymous::area() + renamed::area(&shapes::Square(3)) + 100.area()
        }}
        run()
    "#
    ));
    assert_eq!(value, 4 + 10 + 9 + 100);
    let error = rejected(&format!(
        "{traits} pub fn run() -> i64 {{ shapes::Square(2).area() }} run()"
    ));
    assert!(
        error.contains("no method named `area` found for struct `Square` in the current scope"),
        "{error}"
    );
}

/// `&mut c` of a local not declared `mut` is refused at the borrow, as
/// rustc's E0596, whether or not the reference is used (#2336).
#[test]
fn language_a_mut_borrow_needs_a_mut_local() {
    for body in [
        "let c = 1; let r = &mut c; 0",
        "let c = 1; let r = &mut c; *r = 2; c",
    ] {
        let error = rejected(&format!("pub fn run() -> i64 {{ {body} }} run()"));
        assert!(
            error.contains("cannot borrow `c` as mutable, as it is not declared as mutable"),
            "{body}: {error}"
        );
    }
    assert_eq!(
        run("pub fn run() -> i64 { let mut c = 1; let r = &mut c; *r = 2; c } run()"),
        2
    );
}

#[test]
fn language_an_impl_names_a_trait_by_its_path() {
    // An impl's trait, a bound's and a `dyn`'s are read through the
    // module's scope, as rustc reads them: through the trait's module from
    // here, `crate` or `self`, from a child module through `super`, and by
    // the name a `use` gives it (#2338).
    let source = "
        mod m {
            pub trait Shape {
                fn sides(&self) -> i64;
                fn twice(&self) -> i64 { self.sides() * 2 }
            }
            pub mod n {
                pub struct Square;
                impl super::Shape for Square { fn sides(&self) -> i64 { 4 } }
            }
        }
        use m::Shape;
        use m::Shape as Outline;
        struct Triangle;
        struct Line;
        struct Point;
        struct Pentagon;
        impl m::Shape for Triangle { fn sides(&self) -> i64 { 3 } }
        impl crate::m::Shape for Line { fn sides(&self) -> i64 { 1 } }
        impl self::m::Shape for Point { fn sides(&self) -> i64 { 0 } }
        impl Outline for Pentagon { fn sides(&self) -> i64 { 5 } }
        fn doubled<S: m::Shape>(shape: &S) -> i64 { shape.twice() }
        fn total(shapes: &[Box<dyn crate::m::Shape>]) -> i64 {
            shapes.iter().map(|shape| shape.sides()).sum()
        }
        pub fn run() -> i64 {
            let shapes: Vec<Box<dyn m::Shape>> = vec![Box::new(Line), Box::new(Point)];
            Triangle.sides() * 10000
                + m::n::Square.sides() * 1000
                + Pentagon.sides() * 100
                + doubled(&Triangle) * 10
                + total(&shapes)
        }
        run()
    ";
    assert_eq!(run(source), 34_561);
}

#[test]
fn language_a_modules_trait_of_a_std_traits_name_is_not_the_prelude_trait() {
    // A module's trait that a std trait shares a name with is known by its
    // path, as rustc names it: the bare name a scope without it writes is
    // the prelude's trait, and the module's own scope names its own
    // (#2364).
    let source = "
        mod m {
            pub trait Default { fn made() -> Self; }
            pub struct P(pub i64);
            impl Default for P { fn made() -> Self { P(30) } }
        }
        struct S(i64);
        impl Default for S { fn default() -> Self { S(7) } }
        fn made<D: m::Default>() -> D { D::made() }
        pub fn run() -> i64 {
            let s: S = Default::default();
            let p: m::P = made();
            s.0 + p.0
        }
        run()
    ";
    assert_eq!(run(source), 37);
}

#[test]
fn language_a_trait_is_named_through_the_scope_of_the_module_naming_it() {
    // A bare trait name is the one the module's scope binds: its own item,
    // a `use`, a glob, a `use` or a trait of a block around the item, or
    // the prelude's; a crate trait nothing there binds is rustc's E0405
    // (#2364).
    let source = "
        mod m {
            pub trait Tr { fn one(&self) -> i64 { 1 } }
        }
        mod n {
            use super::m::*;
            pub struct S;
            impl Tr for S {}
            pub fn twice<T: Tr>(t: &T) -> i64 { t.one() * 2 }
        }
        mod k {
            use crate::m::{self, Tr};
            pub struct K;
            impl Tr for K {}
            pub mod inner {
                use super::*;
                pub struct I;
                impl Tr for I {}
            }
        }
        struct T;
        #[derive(Clone)]
        struct U;
        fn cloned<C: Clone>(c: &C) -> C { c.clone() }
        pub fn run() -> i64 {
            use m::Tr;
            impl Tr for T {}
            trait Local { fn ten(&self) -> i64 { 10 } }
            impl Local for T {}
            let _u = cloned(&U);
            n::S.one() * 100 + n::twice(&n::S) * 10 + T.one() + T.ten()
                + (k::K.one() + k::inner::I.one()) * 1000
        }
        run()
    ";
    assert_eq!(run(source), 2131);
    for written in [
        "mod m { pub trait Tr {} } struct S; impl Tr for S {}",
        "mod m { pub trait Tr {} } fn f<T: Tr>(_t: T) {}",
        "trait Tr {} mod m { pub struct S; impl Tr for S {} }",
        "mod m { pub trait Tr {} } trait Big: Tr {}",
    ] {
        let error = rejected(&format!("{written} pub fn run() -> i64 {{ 0 }} run()"));
        assert!(
            error.contains("cannot find trait `Tr` in this scope"),
            "{written}: {error}"
        );
    }
}

#[test]
fn language_a_path_goes_on_through_a_module_an_import_binds() {
    // A path's first segment is the module the scope binds, a glob's
    // name too, and a segment after it that an import of the module
    // before it binds goes on from the module that import names, in a
    // type, a trait and an expression, as rustc resolves each segment
    // (#2368).
    let source = "
        mod m {
            pub trait Tr { fn one(&self) -> i64 { 1 } }
            pub struct Q(pub i64);
            pub fn two() -> i64 { 2 }
        }
        mod k {
            use crate::m::{self, Tr};
            pub mod inner {
                use super::*;
                impl m::Tr for super::K2 {}
                pub fn q(q: m::Q) -> i64 { q.0 + m::two() + m::Q(3).0 }
            }
            pub struct K2;
            pub mod j {
                use crate::m;
                pub mod deep {
                    use super::m;
                    pub fn d() -> i64 { m::two() + super::m::two() }
                }
            }
        }
        mod g {
            use crate::*;
            pub mod h {
                use super::*;
                pub fn f() -> i64 { m::two() }
            }
        }
        pub fn run() -> i64 {
            use m::Tr;
            k::K2.one() + k::inner::q(m::Q(10)) * 10 + k::j::deep::d() * 1000
                + g::h::f() * 10000
        }
        run()
    ";
    assert_eq!(run(source), 24_151);
}

/// A program type written in a signature without its defaulted arguments
/// takes its defaults, as rustc reads it: `-> Preedit` of `struct
/// Preedit<T = String>` is `Preedit<String>`.
#[test]
fn a_types_defaulted_parameter_fills_a_signature_that_omits_it() {
    let source = "#[derive(Debug, Clone, PartialEq, Default)]
pub struct Preedit<T = String> { pub content: T, pub size: Option<u32> }
impl<T: AsRef<str>> Preedit<T> {
    pub fn to_owned(&self) -> Preedit {
        Preedit { content: self.content.as_ref().to_owned(), size: self.size }
    }
}
let owned = Preedit { content: \"hi\", size: None }.to_owned();
println!(\"{owned:?} {}\", owned.content.len());
";
    assert_eq!(
        printed(source),
        "Preedit { content: \"hi\", size: None } 2\n"
    );
}

/// A method's `where` bound on its impl's parameter bounds that parameter
/// inside the method, as rustc reads it: `T::as_ref` resolves in a method of
/// `impl<T> Preedit<T>` that says `where T: AsRef<str>`.
#[test]
fn a_methods_where_bound_on_its_impls_parameter_bounds_it_in_the_body() {
    let source = "#[derive(Debug, Clone, PartialEq, Default)]
pub struct Preedit<T = String> { pub content: T, pub size: Option<u32> }
impl<T> Preedit<T> {
    pub fn new() -> Self where T: Default { Self { content: T::default(), size: None } }
    pub fn to_owned(&self) -> Preedit where T: AsRef<str> {
        Preedit { content: self.content.as_ref().to_owned(), size: self.size }
    }
}
let owned = Preedit { content: \"hi\", size: None }.to_owned();
let empty: Preedit<String> = Preedit::new();
println!(\"{owned:?} {} {:?}\", owned.content.len(), empty.content);
";
    assert_eq!(
        printed(source),
        "Preedit { content: \"hi\", size: None } 2 \"\"\n"
    );
}

/// A trait object written through a module's re-export of a trait with a
/// defaulted parameter resolves as rustc resolves it: `dyn
/// widget::Operation` of `use crate::widget;`, where `widget` says `pub
/// use operation::Operation;` and the trait is `Operation<T = ()>`.
#[test]
fn a_dyn_trait_through_a_modules_reexport_resolves() {
    let source = "mod widget {
    pub mod operation {
        pub trait Operation<T = ()> { fn go(&mut self) -> i64; }
    }
    pub use operation::Operation;
}
mod overlay {
    use crate::widget;
    pub struct Map;
    pub trait Overlay { fn operate(&mut self, operation: &mut dyn widget::Operation) -> i64; }
    impl Overlay for Map {
        fn operate(&mut self, operation: &mut dyn widget::Operation) -> i64 { operation.go() + 1 }
    }
}
struct Count;
impl widget::Operation for Count { fn go(&mut self) -> i64 { 41 } }
use overlay::Overlay;
let mut count = Count;
let mut map = overlay::Map;
println!(\"{}\", map.operate(&mut count));
";
    assert_eq!(printed(source), "42\n");
}

/// A generic struct's field of a trait object at the struct's parameter
/// takes the constructor's argument of the same object, as iced's
/// `overlay::Element::new(overlay: Box<dyn Overlay<Message, ..> + 'a>)`
/// gives `Self { overlay }`: the object's argument unifies, as rustc's do.
#[test]
fn a_trait_objects_argument_unifies_with_a_fields_at_the_structs_parameter() {
    let source = "trait Layer<M> { fn label(&self) -> i64; }
struct Note;
impl Layer<u8> for Note { fn label(&self) -> i64 { 41 } }
struct Element<M> { layer: Box<dyn Layer<M>> }
impl<M> Element<M> {
    fn new(layer: Box<dyn Layer<M>>) -> Self { Self { layer } }
    fn label(&self) -> i64 { self.layer.label() + 1 }
}
let element: Element<u8> = Element::new(Box::new(Note));
println!(\"{}\", element.label());
";
    assert_eq!(printed(source), "42\n");
}

/// iced's `#[derive(Default)] struct Preedit<T = String> { content: T, .. }`
/// with `fn new() -> Self where T: Default { Self::default() }`: a derived
/// `Default` on a struct with a bare parameter field holds where the
/// parameter is `Default`, as rustc's derive bounds it.
#[test]
fn a_derived_default_holds_for_a_structs_bare_parameter_field() {
    let source = "#[derive(Debug, Default)]
struct Preedit<T> { content: T, size: Option<u8> }
impl<T> Preedit<T> {
    fn new() -> Self where T: Default { Self::default() }
}
let fixed: Preedit<u8> = Preedit::default();
let made: Preedit<String> = Preedit::new();
println!(\"{:?} {:?}\", fixed, made);
";
    assert_eq!(
        printed(source),
        "Preedit { content: 0, size: None } Preedit { content: \"\", size: None }\n"
    );
}

/// iced's `impl Preedit { fn as_ref(&self) -> Preedit<&str> { Preedit {
/// content: &self.content, .. } } }`: a generic struct literal's expected
/// type fixes its fields' types, so a `&String` field coerces to `&str`.
#[test]
fn a_generic_struct_literals_expected_type_coerces_its_fields() {
    let source = "#[derive(Debug)]
struct Preedit<T> { content: T, size: u8 }
fn view(owned: &Preedit<String>) -> Preedit<&str> {
    Preedit { content: &owned.content, size: owned.size }
}
let owned = Preedit { content: String::from(\"ab\"), size: 3 };
let shown: Preedit<&str> = Preedit { content: &owned.content, size: 1 };
println!(\"{:?} {:?}\", view(&owned), shown);
";
    assert_eq!(
        printed(source),
        "Preedit { content: \"ab\", size: 3 } Preedit { content: \"ab\", size: 1 }\n"
    );
}

/// iced's `struct Preedit<T = String>`, written `Preedit` in a body: the
/// type at its parameter's default, as rustc fills it.
#[test]
fn a_local_type_written_without_its_defaulted_arguments_takes_them() {
    let source = "#[derive(Debug)]
struct Pair<A = u8, B = Vec<A>> { a: A, b: B }
impl<A, B> Pair<A, B> { fn new(a: A, b: B) -> Self { Pair { a, b } } }
let bare: Pair = Pair::new(3, vec![4]);
let half: Pair<char> = Pair::new('x', vec!['y']);
println!(\"{:?} {:?}\", bare, half);
";
    assert_eq!(
        printed(source),
        "Pair { a: 3, b: [4] } Pair { a: 'x', b: ['y'] }\n"
    );
}

/// iced's `preedit.as_ref().map(Preedit::to_owned)` of `fn to_owned(&self)
/// -> Preedit` in `impl<T> Preedit<T>`: a generic type's method as a value
/// takes the type at the arguments its use settles, as a call does.
#[test]
fn a_generic_types_method_as_a_value_takes_its_uses_arguments() {
    let source = "#[derive(Debug, Clone)]
struct Preedit<T = String> { content: T }
impl<T: Clone + Into<String>> Preedit<T> {
    fn to_owned(&self) -> Preedit { Preedit { content: self.content.clone().into() } }
}
let shown: Option<Preedit<&str>> = Some(Preedit { content: \"ab\" });
let direct: Preedit<String> = Preedit { content: \"cd\" }.to_owned();
let pathed: Preedit<String> = Preedit::to_owned(&Preedit { content: \"ef\" });
println!(\"{:?} {:?}\", direct, pathed);
let owned: Option<Preedit<String>> = shown.as_ref().map(Preedit::to_owned);
println!(\"{:?}\", owned);
";
    assert_eq!(
        printed(source),
        "Preedit { content: \"cd\" } Preedit { content: \"ef\" }\nSome(Preedit { content: \"ab\" })\n"
    );
}

/// iced's `impl Size { fn expand(self, other: impl Into<Size>) -> Self }` of
/// `struct Size<T = f32>`: a type an argument-position `impl Trait`'s
/// bound writes without its defaulted arguments takes the defaults, as
/// rustc fills `Into<Size>` to `Into<Size<f32>>`.
#[test]
fn an_impl_trait_bounds_type_written_without_its_defaulted_arguments_takes_them() {
    let source = "#[derive(Debug, Clone, Copy)]
struct Size<T = f32> { width: T, height: T }
impl From<f32> for Size { fn from(side: f32) -> Self { Size { width: side, height: side } } }
impl Size {
    fn expand(self, other: impl Into<Size>) -> Self {
        let other = other.into();
        Size { width: self.width + other.width, height: self.height + other.height }
    }
}
println!(\"{:?}\", Size { width: 1.0, height: 2.0 }.expand(3.0));
";
    assert_eq!(printed(source), "Size { width: 4.0, height: 5.0 }\n");
}

/// `-> impl Widget<u8>` of `trait Widget<M, T = Theme, R = Renderer>`:
/// a return-position `impl Trait` written without the trait's defaulted
/// arguments is bounded by them, as a parameter's `W: Widget<u8>` is, so
/// an impl at the defaults proves it, as iced's `-> impl Widget<Message>`
/// is `Widget<Message, Theme, Renderer>`.
#[test]
fn a_return_position_impl_trait_takes_the_traits_defaulted_arguments() {
    let source = "struct Theme;
struct Renderer;
trait Widget<M, T = Theme, R = Renderer> { fn label(&self) -> String; }
struct Button<M, T> { message: Option<M>, theme: std::marker::PhantomData<T> }
impl<M, T, R> Widget<M, T, R> for Button<M, T> {
    fn label(&self) -> String { String::from(\"button\") }
}
fn view() -> impl Widget<u8> {
    Button::<u8, Theme> { message: None, theme: std::marker::PhantomData }
}
println!(\"{}\", view().label());
";
    assert_eq!(printed(source), "button\n");
}

/// iced's `impl<T: AddAssign> AddAssign for Vector<T>`, whose
/// `add_assign(&mut self, b: Self)` writes `self.x += b.x`: a compound
/// assignment at a generic parameter's bound changes the field in place,
/// as rustc calls `AddAssign::add_assign(&mut self.x, b.x)`.
#[test]
fn a_compound_assignment_at_a_parameters_bound_changes_a_field_in_place() {
    let source = "#[derive(Debug, Clone, Copy)]
struct Vector<T> { x: T, y: T }
impl<T> std::ops::AddAssign for Vector<T> where T: std::ops::AddAssign {
    fn add_assign(&mut self, b: Self) {
        self.x += b.x;
        self.y += b.y;
    }
}
let mut v = Vector { x: 1, y: 2 };
v += Vector { x: 3, y: 4 };
let mut w = Vector { x: 0.5, y: 1.5 };
w += Vector { x: 1.0, y: 1.0 };
println!(\"{:?} {:?}\", v, w);
";
    assert_eq!(
        printed(source),
        "Vector { x: 4, y: 6 } Vector { x: 1.5, y: 2.5 }\n"
    );
}

/// iced's `fn run(self) where Self: 'static`.
#[test]
fn a_where_clause_bounds_self() {
    let source = "struct A<P>(P);
impl<P: Copy> A<P> { fn f(self) -> u8 where Self: 'static, P: Clone { 1 } }
trait T { fn g(&self) -> u8 where Self: 'static { 2 } }
impl<P> T for A<P> {}
println!(\"{} {}\", A(1).f(), A(1).g());
";
    assert_eq!(printed(source), "1 2\n");
}

/// futures' `where K::Owned: 'static` and a `where` bound on a type that
/// is no parameter.
#[test]
fn a_where_clause_bounds_a_projection() {
    let source = "fn f<K: ToOwned + ?Sized>(k: &K) -> usize where K::Owned: 'static { let _ = k.to_owned(); 1 }
fn g<I: Iterator>(i: I) -> usize where I::Item: Copy + 'static { i.count() }
println!(\"{} {}\", f(\"a\"), g([1u8, 2].into_iter()));
";
    assert_eq!(printed(source), "1 2\n");
}

/// A `where` bound on an associated type that names no trait
/// (`T::Output: Debug`) bounds the associated type of the one bound that
/// declares it, as std's declarations in the std table say (D711):
/// `SliceIndex`'s `Output` beside `Clone`, `IntoFuture`'s `IntoFuture`
/// and `ToOwned`'s `Owned`. Neither `Clone` nor `Copy` declares `Item`.
#[test]
fn a_where_clause_finds_its_associated_types_trait_in_the_std_table() {
    let source = "use std::future::IntoFuture;
fn f<T: Clone + std::slice::SliceIndex<[u8]>>(_: T) -> usize where T::Output: std::fmt::Debug { 1 }
fn g<F: IntoFuture + Clone>(_: F) -> usize where F::IntoFuture: Clone { 2 }
fn h<K: ToOwned + ?Sized>(_: &K) -> usize where K::Owned: Clone + 'static { 3 }
println!(\"{} {}\", f(0usize), h(\"a\"));
";
    assert_eq!(printed(source), "1 3\n");
    let error = rejected("fn f<T: Clone + Copy>(_: T) -> usize where T::Item: Copy { 1 } f(1)");
    assert!(error.contains("Unknown member 'T::Item'"), "{error}");
}

/// futures-util's `delegate_async_write!();` in an impl body.
#[test]
fn a_macro_call_expands_in_an_impl_body() {
    let source = "macro_rules! getter { ($name:ident) => { fn $name(&self) -> u8 { self.0 } } }
struct S(u8);
impl S { getter!(get); getter! { other } }
println!(\"{} {}\", S(5).get(), S(5).other());
";
    assert_eq!(printed(source), "5 5\n");
}

/// lru's `#![allow(..)]` at the head of an impl body.
#[test]
fn an_inner_attribute_opens_an_impl_body() {
    let source = "struct S;
impl S {
    #![allow(unused)]
    fn f(&self) -> u8 { 1 }
}
trait T {
    #![allow(unused)]
    fn g(&self) -> u8 { 2 }
}
impl T for S { #![allow(unused)] }
println!(\"{} {}\", S.f(), S.g());
";
    assert_eq!(printed(source), "1 2\n");
}

/// wgpu's `async fn` in a trait: it parses as an inherent one does.
#[test]
fn an_async_function_in_a_trait_parses() {
    assert_eq!(
        run("trait T { async fn go(&self) -> i64; } pub fn run() -> i64 { 0 } run()"),
        0
    );
    assert_eq!(
        run("trait T { async fn go(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()"),
        0
    );
    // An impl's body is a future, which a program without the core's
    // future has none of, as an inherent `async fn`'s is.
    let error = rejected(
        "trait T { async fn go(&self) -> i64; } struct S; \
         impl T for S { async fn go(&self) -> i64 { 1 } } pub fn run() -> i64 { 0 } run()",
    );
    assert!(error.contains("`async` is not supported"), "{error}");
}

/// softbuffer's `type Item<'a> where Self: 'a;`, a generic associated
/// type's `where` clause, in a trait and in an impl.
#[test]
fn an_associated_type_takes_a_where_clause() {
    let source = "trait Lend { type Item<'a> where Self: 'a; fn first(&self) -> Option<Self::Item<'_>>; }
struct V(Vec<u8>);
impl Lend for V { type Item<'a> = &'a u8 where Self: 'a; fn first(&self) -> Option<&u8> { self.0.first() } }
println!(\"{:?}\", V(vec![1]).first());
";
    assert_eq!(printed(source), "Some(1)\n");
}

/// slotmap's `union SlotUnion<T> { .. }`: a `union` item parses, and
/// Rawr refuses it by name, not as a syntax error.
#[test]
fn a_union_item_parses_and_is_refused_by_name() {
    for source in [
        "union U { a: u32, b: f32 } pub fn run() -> i64 { 0 } run()",
        "union U<T: Copy> where T: Clone { a: T, b: u32 } pub fn run() -> i64 { 0 } run()",
        "#[repr(C)] pub union U { a: u32 } pub fn run() -> i64 { 0 } run()",
    ] {
        let error = rejected(source);
        assert!(error.contains("a `union` is not supported"), "{error}");
    }
    // `union` names a variable or a function, as in Rust.
    assert_eq!(
        run("fn union(n: i64) -> i64 { n } pub fn run() -> i64 { union(2) } run()"),
        2
    );
    assert_eq!(run("pub fn run() -> i64 { let union = 3; union } run()"), 3);
}

/// `self: Self`, `self: &'a Self` and `self: &mut Self` are the receivers
/// `self`, `&'a self` and `&mut self`, as rustc reads them.
#[test]
fn a_typed_self_receiver_of_self_or_a_reference_is_its_plain_receiver() {
    let source = "struct S(u8);
impl S {
    fn owned(self: Self) -> u8 { self.0 }
    fn moved(mut self: Self) -> u8 { self.0 += 1; self.0 }
    fn shared<'a>(self: &'a Self) -> &'a u8 { &self.0 }
    fn bump(self: &mut Self) { self.0 += 2; }
}
let mut s = S(3);
s.bump();
println!(\"{} {} {} {}\", s.shared(), S(1).owned(), S(1).moved(), s.0);
";
    assert_eq!(printed(source), "5 1 2 5\n");
}

/// futures' `self: Pin<&mut Self>`, `self: Rc<Self>` or `self: Arc<Self>`:
/// a receiver of a counted or pinned pointer parses and is refused by its
/// pointer's name, not as a syntax error.
#[test]
fn a_pointer_self_receiver_is_refused_by_name() {
    for (pointer, ty) in [
        ("Rc", "std::rc::Rc<Self>"),
        ("Arc", "std::sync::Arc<Self>"),
        ("Pin", "std::pin::Pin<&mut Self>"),
    ] {
        let error = rejected(&format!(
            "struct S; impl S {{ fn get(self: {ty}) -> i64 {{ 1 }} }} pub fn run() -> i64 {{ 0 }} run()"
        ));
        assert!(
            error.contains(&format!(
                "a `self: {pointer}<..>` receiver is not supported"
            )),
            "{error}"
        );
    }
}

/// iced_futures' `fn stream(self: Box<Self>, ..)` of its `Recipe`: the
/// method takes the box itself, on a `Box` of the type or of a trait
/// object of it, as rustc dispatches it, and the body's `self` is the box.
#[test]
fn a_boxed_self_receiver_takes_the_box() {
    let source = "trait Recipe { fn stream(self: Box<Self>, input: i64) -> i64; }
struct Map { inner: Box<dyn Recipe>, by: i64 }
struct Count(i64);
impl Recipe for Count {
    fn stream(self: Box<Self>, input: i64) -> i64 { self.0 + input }
}
impl Recipe for Map {
    fn stream(self: Box<Self>, input: i64) -> i64 {
        let by = self.by;
        self.inner.stream(input) * by
    }
}
impl Count {
    fn unboxed(mut self: Box<Self>) -> Count { self.0 += 1; *self }
}
let recipes: Vec<Box<dyn Recipe>> = vec![
    Box::new(Count(1)),
    Box::new(Map { inner: Box::new(Count(2)), by: 10 }),
];
let streamed: Vec<i64> = recipes.into_iter().map(|recipe| recipe.stream(3)).collect();
let count = Box::new(Count(4)).unboxed();
println!(\"{:?} {} {}\", streamed, count.0, Box::new(Count(5)).stream(1));
";
    assert_eq!(printed(source), "[4, 50] 5 6\n");
    let error = rejected(
        "struct S(i64); impl S { fn get(self: Box<Self>) -> i64 { self.0 } }
         pub fn run() -> i64 { S(1).get() } run()",
    );
    assert!(error.contains("takes `self: Box<Self>`"), "{error}");
}

/// A block's `use` shadows a module the enclosing module declares by the
/// same name, in a match arm's path as in a call's, as iced_winit's
/// `run_action` writes `use crate::runtime::window;` beside its crate's
/// `mod window;` and matches `window::Action::Open(..)`. `cargo run`
/// prints `7 0 shadowed`.
#[test]
fn a_blocks_use_shadows_a_declared_module_of_its_name() {
    let source = "mod window {
    pub fn shown() -> &'static str { \"shadowed\" }
}
mod runtime {
    pub mod window {
        pub enum Action { Open(i64), Close }
        pub fn shown() -> &'static str { \"runtime\" }
    }
}
fn run(action: runtime::window::Action) -> i64 {
    use crate::runtime::window;
    match action {
        window::Action::Open(id) => id,
        window::Action::Close => 0,
    }
}
println!(\"{} {} {}\", run(runtime::window::Action::Open(7)),
    run(runtime::window::Action::Close), window::shown());
";
    assert_eq!(printed(source), "7 0 shadowed\n");
}

/// An impl's associated type is a signature's type: a path through the
/// parent's `use std::time;` is std's `time::Duration`, as rustc resolves
/// it, and iced's `type Executor = iced_futures::backend::default::Executor;`
/// starts at its crate's extern prelude.
#[test]
fn an_impls_associated_type_resolves_as_a_signatures_type() {
    let source = "use std::time;
mod inner {
    pub struct Count(pub u32);
    impl Iterator for Count {
        type Item = super::time::Duration;
        fn next(&mut self) -> Option<Self::Item> {
            if self.0 == 0 {
                return None;
            }
            self.0 -= 1;
            Some(super::time::Duration::from_millis(5))
        }
    }
}
println!(\"{}\", inner::Count(2).count());
";
    assert_eq!(printed(source), "2\n");
}

/// iced_futures's `struct Runner<I, F, S, T> where F: FnOnce(&I,
/// EventStream) -> S, S: Stream<Item = T>`: a struct's `Fn` bound is the
/// function type its field takes, so the literal's closure takes its
/// parameters' types from the bound, and an impl with the same bound calls
/// the field.
#[test]
fn a_structs_fn_bound_types_its_fields_closure() {
    let source = "struct Runner<I, F, S>
where
    F: FnOnce(&I) -> S,
    S: Iterator<Item = i64>,
{
    data: I,
    spawn: F,
}
impl<I, F, S> Runner<I, F, S>
where
    F: FnOnce(&I) -> S,
    S: Iterator<Item = i64>,
{
    fn total(self) -> i64 {
        (self.spawn)(&self.data).sum()
    }
}
struct Map<F: Fn(i64) -> i64> {
    f: F,
}
let runner = Runner { data: 3_i64, spawn: |n| vec![*n, *n + 1].into_iter() };
let map = Map { f: |n| n * 10 };
println!(\"{} {}\", runner.total(), (map.f)(4));
";
    assert_eq!(printed(source), "7 40\n");
}

/// harfrust's `<() as Pick<8>>::T`: a qualified path's self type is `()`
/// or a tuple. It parses, and its projection is refused as one on a type
/// that is no parameter or script type, not as a syntax error.
#[test]
fn a_qualified_path_takes_the_unit_type() {
    for source in [
        "trait Pick<const N: usize> { type T; } impl Pick<8> for () { type T = u8; }
         fn small() -> <() as Pick<8>>::T { 3 } pub fn run() -> i64 { 0 } run()",
        "trait Pick { type T; } impl Pick for (u8, i64) { type T = i64; }
         fn wide(x: <(u8, i64) as Pick>::T) -> i64 { x } pub fn run() -> i64 { wide(4) } run()",
    ] {
        let error = rejected(source);
        assert!(
            error.contains("an associated type of a type other than a generic parameter"),
            "{error}"
        );
    }
}

/// futures-util's `Result<<T as Tr>::A, ..>`: `<<` opens a qualified path
/// in an item's generic arguments (#2066).
#[test]
fn a_double_angle_opens_a_qualified_path_in_generic_arguments() {
    let source = "trait Tr { type A; }
struct S;
impl Tr for S { type A = u16; }
fn f<T: Tr>(r: Option<<T as Tr>::A>) -> bool { r.is_some() }
fn g(r: Result<<S as Tr>::A, ()>) -> Result<<S as Tr>::A, ()> { r }
println!(\"{:?} {} {}\", g(Ok(3)), f::<S>(Some(2)), 1 << 2);
";
    assert_eq!(printed(source), "Ok(3) true 4\n");
    // `<<T as Tr>::A as Tr>::A` is the projection of a projection, read
    // through `type A: Tr;` (D1138.1).
    let nested = "trait Tr { type A: Tr; }
struct S;
impl Tr for S { type A = S; }
fn h<T: Tr>(_x: <<T as Tr>::A as Tr>::A) -> u8 { 5 }
println!(\"{}\", h::<S>(S));
";
    assert_eq!(printed(nested), "5\n");
}

/// naga's `impl Iterator<Item = u8> + Clone`: a second non-auto trait in
/// an `impl` type.
#[test]
fn an_impl_type_takes_a_second_trait() {
    let source =
        "fn pairs(x: impl Iterator<Item = u8> + Clone) -> usize { x.clone().count() + x.count() }
fn evens() -> impl Iterator<Item = u8> + Clone { [2u8, 4].into_iter() }
println!(\"{} {}\", pairs([1u8, 2].into_iter()), evens().count());
";
    assert_eq!(printed(source), "4 2\n");
    // A trait object adds only auto traits, as in Rust (E0225).
    let error = rejected(
        "fn f(_: Box<dyn Iterator<Item = i64> + Clone>) {} pub fn run() -> i64 { 0 } run()",
    );
    assert!(error.contains("E0225"), "{error}");
}

/// iced's `f: impl AsyncFnOnce(Sender<T>)`: an async function trait is
/// the function type whose output is `impl Future<Output = T>`, as rustc
/// reads it, and `Future` is in the 2024 prelude, so the signature checks.
#[test]
fn an_async_function_trait_parses() {
    for ty in [
        "impl AsyncFnOnce(i64) -> i64",
        "impl AsyncFn()",
        "&dyn AsyncFnMut(i64)",
    ] {
        let value = run(&format!(
            "fn go(f: {ty}) -> i64 {{ 0 }} pub fn run() -> i64 {{ 0 }} run()"
        ));
        assert_eq!(value, 0, "{ty}");
    }
}

/// An associated type's declared bounds are facts of its projection, as
/// rustc implies them (D1138.2): `P::State: Default` of `type State:
/// Default;` holds in `fresh`, by the type each instance gives `P::State`
/// and by the witness an erased caller fills, and `s.len()` of a `P::State`
/// is the bound's `Named::len`, never `Vec`'s own (D1138.3).
#[test]
fn an_associated_types_declared_bounds_are_facts_of_its_projection() {
    let source = "trait Named { fn len(&self) -> usize { 99 } }
impl Named for Vec<i64> {}
trait Make { fn make() -> Self; }
impl Make for Vec<i64> { fn make() -> Self { vec![7] } }
trait Program { type State: Default + std::fmt::Debug + Named + Make; fn state(&self) -> Self::State; }
struct Ticker;
impl Program for Ticker { type State = Vec<i64>; fn state(&self) -> Vec<i64> { vec![1, 2] } }
fn fresh<P: Program>(_p: &P) -> P::State { <P::State as Default>::default() }
fn annotated<P: Program>(_p: &P) -> P::State { let s: P::State = Default::default(); s }
fn made<P: Program>(_p: &P) -> P::State { <P::State as Make>::make() }
fn length<P: Program>(p: &P) -> usize { let s = p.state(); s.len() }
fn outer<Q: Program>(q: Q) -> Q::State { fresh(&q) }
println!(\"{:?} {:?} {:?} {} {:?}\", fresh(&Ticker), annotated(&Ticker), made(&Ticker), length(&Ticker), outer(Ticker));
";
    assert_eq!(printed(source), "[] [] [7] 99 []\n");
}

/// A value path whose head is a type has its head read as a type and its
/// last segment as the member (D1138.1): `P::State::default()`,
/// `<P::State>::default()`, `<Ticker as Program>::State::default()`,
/// `<<Dial as Program>::State as Default>::default()`, the concrete type's
/// own `turned` through `<Dial as Program>::State`, and an alias to a
/// projection.
#[test]
fn a_value_path_whose_head_is_a_type_calls_the_types_member() {
    let source = "trait Program { type State: Default + std::fmt::Debug; }
struct Ticker;
impl Program for Ticker { type State = Vec<i64>; }
#[derive(Default, Debug)]
struct Knob { at: i32 }
impl Knob { fn turned() -> Self { Knob { at: 3 } } }
struct Dial;
impl Program for Dial { type State = Knob; }
type Held = <Dial as Program>::State;
fn fresh<P: Program>(_p: P) -> P::State { P::State::default() }
fn angled<P: Program>(_p: P) -> P::State { <P::State>::default() }
let a = <Ticker as Program>::State::default();
let b = <<Dial as Program>::State as Default>::default();
let c = <Dial as Program>::State::turned();
println!(\"{:?} {:?} {:?} {:?}\", a, b, c, Held::default());
println!(\"{:?} {:?} {:?}\", fresh(Ticker), fresh(Dial), angled(Dial));
";
    assert_eq!(
        printed(source),
        "[] Knob { at: 0 } Knob { at: 3 } Knob { at: 0 }\n[] Knob { at: 0 } Knob { at: 0 }\n"
    );
}

/// A header's projection of a projection is read through the inner
/// associated type's bounds: `<T::A as Program>::State` of `type A:
/// Program;`, and `<P::State as Shape>::Unit` of `type State: Shape;`.
#[test]
fn a_projection_of_an_associated_type_is_read_through_its_bounds() {
    let source = "trait Shape { type Unit: Default + std::fmt::Debug; fn dims(&self) -> Self::Unit; }
trait Program { type State: Shape + Default; fn state(&self) -> Self::State; }
trait Deep { type A: Program; }
#[derive(Default)]
struct Sq;
impl Shape for Sq { type Unit = u8; fn dims(&self) -> u8 { 4 } }
struct App;
impl Program for App { type State = Sq; fn state(&self) -> Sq { Sq } }
struct D;
impl Deep for D { type A = App; }
fn go<P: Program>(p: &P) -> <P::State as Shape>::Unit { let s = p.state(); s.dims() }
fn fresh<T: Deep>(_t: T) -> <<T::A as Program>::State as Shape>::Unit { let x: <T::A as Program>::State = Default::default(); x.dims() }
println!(\"{:?} {:?}\", go(&App), fresh(D));
";
    assert_eq!(printed(source), "4 4\n");
}

/// `&mut` of a temporary, as `draw(&root, &mut Frame { count: 0 })`, is
/// a borrow of a value that lives to the end of the statement, as rustc
/// has it: the call changes it, through a first `&mut` parameter, a later
/// one, a method's and a trait's, and what the call gives back of it is
/// the changed value.
#[test]
fn language_a_mut_borrow_of_a_temporary_lives_to_the_statements_end() {
    let value = run(r#"
        struct Frame { count: i64 }
        struct Root { size: i64 }
        trait Draw { fn draw_into(&self, frame: &mut Frame) -> i64; }
        impl Draw for Root {
            fn draw_into(&self, frame: &mut Frame) -> i64 { frame.count += self.size; frame.count }
        }
        impl Root {
            fn paint(&self, frame: &mut Frame) -> i64 { frame.count += 2; frame.count }
        }
        fn draw(root: &Root, frame: &mut Frame) -> i64 { frame.count += root.size; frame.count }
        fn first(frame: &mut Frame, by: i64) -> i64 { frame.count += by; frame.count }
        fn finish(frame: &mut Frame) -> Frame { Frame { count: frame.count * 10 } }
        fn traced<D: Draw>(item: &D) -> i64 { item.draw_into(&mut Frame { count: 1 }) }
        pub fn run() -> i64 {
            let root = Root { size: 3 };
            let a = draw(&root, &mut Frame { count: 0 });
            let b = first(&mut Frame { count: 4 }, 5);
            let c = root.paint(&mut Frame { count: 7 });
            let d = traced(&root);
            let e = finish(&mut Frame { count: 6 }).count;
            a * 10000 + b * 1000 + c * 100 + d * 10 + e
        }
        run()
    "#);
    assert_eq!(value, 3 * 10000 + 9 * 1000 + 9 * 100 + 4 * 10 + 60);
}

/// A value from an immutable local, copied into a vector, moved into
/// another local, given back by a function or built from one, can be
/// changed throughout once it is in a mutable place: an immutable local
/// marks only its own slot read-only, never the parts of its value.
#[test]
fn language_a_value_out_of_an_immutable_local_changes_throughout_in_a_mutable_place() {
    let value = run(r#"
        struct P { x: i64, v: Vec<i64> }
        pub fn run() -> i64 {
            let a = 1;
            let mut v = Vec::new();
            v.push(a);
            v[0] += 1;
            let w = vec![5];
            let p0 = P { x: a, v: w.clone() };
            let mut ps = Vec::new();
            ps.push(p0);
            ps[0].x += 1;
            ps[0].v.push(3);
            let q = P { x: 1, v: vec![1] };
            let mut qs = vec![q];
            qs[0].v.push(1);
            let mut s = S { items: made() };
            s.items.push(4);
            let t = S { items: made() };
            let mut u = t;
            u.items.push(4);
            v[0] * 1000 + ps[0].x * 100 + ps[0].v.len() as i64 * 10 + qs[0].v.len() as i64
                + s.items.len() as i64 * 10000 + u.items.len() as i64 * 100000
        }
        struct S { items: Vec<i64> }
        fn made() -> Vec<i64> { let v = vec![1, 2]; v }
        run()
    "#);
    assert_eq!(value, 332222);
}

/// A closure's capture named as a function is the local, as a local
/// shadows a function in Rust: `width` in the closure reads the captured
/// `let width`, not the `fn width` beside it, and a function named alone
/// is still the function.
#[test]
fn language_a_closures_capture_named_as_a_function_is_the_local() {
    let value = run(r#"
        fn width() -> i64 { 1 }
        fn twice(f: fn() -> i64) -> i64 { f() * 2 }
        pub fn run() -> i64 {
            let height = width();
            let width = 5;
            let scaled = |by: i64| width * by + height;
            scaled(10) * 10 + twice(self::width)
        }
        run()
    "#);
    assert_eq!(value, 512);
}

/// A copy of a struct or an enum shares its parts with the value it was
/// copied from while neither changes, and either one changed after is
/// changed alone: a field, a nested field, an enum's payload, a copy made
/// by a call, by a `let` and by a field read.
#[test]
fn language_a_copy_changed_after_it_was_made_is_changed_alone() {
    let value = run(r#"
        #[derive(Clone, Copy)]
        struct Size { width: i64, height: i64 }
        #[derive(Clone, Copy)]
        struct Bounds { size: Size, x: i64 }
        #[derive(Clone, Copy)]
        enum Shape { Box(Size), Dot }
        fn grown(mut size: Size) -> Size { size.width += 100; size }
        fn widen(shape: &mut Shape) { if let Shape::Box(size) = shape { size.width += 1000; } }
        pub fn run() -> i64 {
            let mut a = Bounds { size: Size { width: 1, height: 2 }, x: 3 };
            let b = a;
            a.size.width = 10;
            let c = grown(a.size);
            let mut d = a.size;
            d.height = 20;
            let mut s = Shape::Box(a.size);
            let t = s;
            widen(&mut s);
            let width = |shape: Shape| match shape { Shape::Box(size) => size.width, Shape::Dot => 0 };
            let _ = Shape::Dot;
            b.size.width + a.size.width * 10 + c.width * 100 + a.size.height * 100000
                + d.height * 1000000 + width(s) * 100000000 + width(t) * 10000000000
        }
        run()
    "#);
    assert_eq!(
        value,
        1 + 10 * 10 + 110 * 100 + 2 * 100000 + 20 * 1000000 + 1010 * 100000000 + 10 * 10000000000
    );
}

/// A `&mut` binding not declared `mut` reaches a place below it mutably,
/// as rustc reborrows through it: `rows[0].bump(2)` of `let rows =
/// held.rows_mut();`, as iced's `let state = tree.state.downcast_mut::<State>();`
/// then `state.interact(..)` (E0596 before).
#[test]
fn a_mut_reference_binding_lends_a_place_below_it_mutably() {
    let source = r#"
struct Counter { n: i64 }
impl Counter {
    fn bump(&mut self, by: i64) -> i64 { self.n += by; self.n }
}
struct Held { rows: Vec<Counter> }
impl Held {
    fn rows_mut(&mut self) -> &mut Vec<Counter> { &mut self.rows }
}
fn main() {
    let mut held = Held { rows: vec![Counter { n: 1 }] };
    let rows = held.rows_mut();
    let bumped = rows[0].bump(2);
    println!("{bumped} {}", held.rows[0].n);
}
main();
"#;
    assert_eq!(printed(source), "3 3\n");
}

#[test]
fn language_a_value_path_through_an_alias_of_a_std_type_is_the_types() {
    let value = run_string(
        r#"
        use std::borrow::Cow;
        type Hint<'a> = Cow<'a, str>;
        type Maybe = Option<u8>;
        fn hint(text: &str) -> Hint<'_> {
            Hint::Borrowed(text)
        }
        pub fn run() -> String {
            let owned: Hint<'static> = Hint::Owned(String::from("b"));
            let maybe = Maybe::Some(2);
            format!("{} {} {:?}", hint("a"), owned, maybe)
        }
        run()
    "#,
    );
    assert_eq!(value, "a b Some(2)");
}

/// A pattern's path takes generic arguments, on its type or its variant,
/// as an expression's does: they are the matched value's, whose type a
/// pattern of another type is not.
#[test]
fn language_a_patterns_path_takes_generic_arguments() {
    let value = run_string(
        r#"
        use std::borrow::Cow;
        mod shapes {
            pub enum Ime<T = String> { Off, Open, Pre(T), At { row: T } }
            pub struct Pair<T>(pub T, pub T);
            pub struct Spot<T> { pub x: T }
        }
        use shapes::{Ime, Pair, Spot};
        impl<T: AsRef<str>> Ime<T> {
            fn owned(&self) -> Ime {
                match self {
                    Ime::<T>::Off => Ime::Off,
                    Self::Open => Ime::Open,
                    Ime::<T>::Pre(text) => Ime::Pre(text.as_ref().to_owned()),
                    shapes::Ime::<T>::At { row } => Ime::At { row: row.as_ref().to_owned() },
                }
            }
        }
        fn shown(ime: &Ime) -> String {
            match ime {
                Ime::Off::<String> => "off".to_owned(),
                Ime::<String>::Open => "open".to_owned(),
                Ime::<_>::Pre(text) | Ime::<String>::At { row: text } => text.clone(),
            }
        }
        pub fn run() -> String {
            let Pair::<u8>(a, b) = Pair(1, 2);
            let Spot::<Vec<u8>> { x } = Spot { x: vec![3] };
            let c = match Some(4u8) { Some::<u8>(c) => c, None::<u8> => 0 };
            let d = match "7".parse() { Ok::<u8, _>(d) => d, Err(_) => 0 };
            let e = match Cow::Borrowed("e") { Cow::<str>::Borrowed(e) => e.len(), Cow::<str>::Owned(_) => 0 };
            let f = if let std::option::Option::<Vec<Vec<u8>>>::None = None { 6 } else { 0 };
            let shown = [Ime::Off, Ime::Open, Ime::Pre("p"), Ime::At { row: "r" }]
                .iter()
                .map(|ime| shown(&ime.owned()))
                .collect::<Vec<_>>()
                .join(" ");
            format!("{a} {b} {x:?} {c} {d} {e} {f} {shown}")
        }
        run()
    "#,
    );
    assert_eq!(value, "1 2 [3] 4 7 1 6 off open p r");
    let error = rejected(
        "enum Ime<T> { Off, Pre(T) } pub fn run() -> i64 { let ime = Ime::Pre(1u8); match ime { Ime::<i64>::Pre(_) => 1, _ => 0 } } run()",
    );
    assert!(error.contains("mismatched types"), "{error}");
}

/// `content.as_ref()` in a body compiled per instance lends what the
/// parameter's own bound names, as rustc reads the generic body, where
/// nothing else fixes it: before a member, and in a generic field. Another
/// value's `as_ref` keeps the target its use gives.
#[test]
fn language_an_instances_bound_fixes_what_as_ref_lends() {
    let value = run_string(
        r#"
        use std::fmt::Display;
        trait Named { fn name(&self) -> &'static str; }
        impl Named for &str { fn name(&self) -> &'static str { "slice" } }
        impl Named for String { fn name(&self) -> &'static str { "string" } }
        struct Shown<T> { content: T }
        fn owned<T: AsRef<str> + Named>(content: T) -> Shown<String> {
            Shown { content: format!("{} {}", content.name(), content.as_ref().to_owned()) }
        }
        fn hold<T>(_: &Shown<T>) -> usize {
            1
        }
        fn length(content: impl AsRef<str> + Named) -> usize {
            content.name().len() + hold(&Shown { content: content.as_ref() })
        }
        fn bytes<T: AsRef<str> + Named>(content: T, other: String) -> usize {
            let bytes: &[u8] = other.as_ref();
            content.name().len() + content.as_ref().len() + bytes.len()
        }
        fn shown(value: impl Display) -> String { value.to_string() }
        pub fn run() -> String {
            shown(format!(
                "{} {} {} {} {} {}",
                owned("a").content, owned(String::from("bc")).content,
                length("abc"), length(String::from("d")),
                bytes("ab", String::from("xyz")), bytes(String::from("ab"), String::from("xyz")),
            ))
        }
        run()
    "#,
    );
    assert_eq!(value, "slice a string bc 6 7 10 11");
}
