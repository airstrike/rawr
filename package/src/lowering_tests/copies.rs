//! A native type that counts its own copies (D568): any copy of a `Tally`
//! a run makes is one standing in for a borrow, since Rust code has no
//! `Clone` of it to call.

use std::cell::Cell;

thread_local! {
    static COPIES: Cell<usize> = const { Cell::new(0) };
}

#[derive(Debug)]
struct Tally(i64);

impl Clone for Tally {
    fn clone(&self) -> Self {
        COPIES.with(|copies| copies.set(copies.get() + 1));
        Self(self.0)
    }
}

fn facade() -> rawr_runtime::host::facade::Definition {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut builder = facade::Builder::new("tally", facade::Abi::new(1).unwrap()).unwrap();
    builder
        .type_::<Tally>("Tally", &[], &[rawr_runtime::capability::Kind::Debug])
        .unwrap();
    let tally = || type_ref::Type::registered("Tally").unwrap();
    let int = || type_ref::Type::builtin(type_ref::Builtin::I64);
    let mut new = signature::Builder::new();
    new.output(tally());
    builder
        .item(item::Definition::associated_function("Tally::new", new.finish()).unwrap())
        .unwrap();
    let mut add = signature::Builder::new();
    add.parameter(int()).output(type_ref::Type::unit());
    builder
        .item(
            item::Definition::method(
                "Tally::add",
                rawr_runtime::receiver::Mode::Mutable,
                add.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    let mut total = signature::Builder::new();
    total.output(int());
    builder
        .item(
            item::Definition::method(
                "Tally::total",
                rawr_runtime::receiver::Mode::Shared,
                total.finish(),
            )
            .unwrap(),
        )
        .unwrap();
    builder.finish().unwrap()
}

fn run(source: &str) -> i64 {
    rawr_runtime::host::debug::register::<Tally>();
    let mut engine = rawr_runtime::Engine::new();
    engine.register_host_facade(facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let authority = crate::program::compile::authority(&engine, source)
        .unwrap_or_else(|error| panic!("{error}"));
    let mut runtime = rawr_runtime::host::runtime::Builder::new(facade());
    runtime
        .bind("tally::Tally::new", |_| {
            Ok(rawr_runtime::Dynamic::from(Tally(0)))
        })
        .unwrap();
    runtime
        .bind("tally::Tally::add", |args| {
            let n = args[1].as_int().expect("an i64");
            args[0].write_lock::<Tally>().expect("a tally").0 += n;
            Ok(rawr_runtime::Dynamic::UNIT)
        })
        .unwrap();
    runtime
        .bind("tally::Tally::total", |args| {
            Ok(rawr_runtime::Dynamic::from_int(
                args[0].read_lock::<Tally>().expect("a tally").0,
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
    authority
        .invoke_bound(&run, &mut [], rawr_runtime::Shared::new(registry))
        .unwrap_or_else(|error| panic!("{error}"))
        .as_int()
        .unwrap()
}

/// What `run` with `body` returns, and how many times the run copied a
/// `Tally`.
pub(super) fn copies(body: &str) -> (i64, usize) {
    copies_with("", body)
}

/// `copies`, with `items` (functions `body` calls) beside `run`.
pub(super) fn copies_with(items: &str, body: &str) -> (i64, usize) {
    COPIES.with(|copies| copies.set(0));
    let value = run(&format!(
        "use tally::Tally;\n{items}\npub fn run() -> i64 {{\n{body}\n}}"
    ));
    (value, COPIES.with(Cell::get))
}

/// A closure using a `&mut` local, a function's `&mut` parameter, a `&mut`
/// pattern binding or a mutable loop's element reaches the place itself:
/// a thousand calls through each copy no `Tally`, as the same calls made
/// on the places by name copy none (T144, T164). Before, these closures
/// were refused, and before D585 a pattern binding's closure copied.
#[test]
fn closures_reach_places_without_a_copy() {
    let items = "fn push_one(all: &mut Vec<Tally>) {
        let mut push = || all.push(Tally::new());
        push();
    }
    fn add_one(t: &mut Tally, n: i64) {
        let mut add = |k| t.add(k);
        add(n);
    }";
    let through = copies_with(
        items,
        "let mut all = vec![Tally::new()];
        let mut first = Tally::new();
        let mut slot = Some(Tally::new());
        let mut pair = vec![Tally::new(), Tally::new()];
        for n in 0..1000 {
            push_one(&mut all);
            add_one(&mut first, n);
            {
                let r = &mut all;
                let mut push = || r.push(Tally::new());
                push();
            }
            if let Some(t) = &mut slot {
                let mut add = |k| t.add(k);
                add(n);
            }
            if let Some(t) = pair.get_mut(1) {
                let mut add = || t.add(1);
                add();
            }
            for t in &mut pair {
                let mut add = || t.add(1);
                add();
            }
        }
        let second = match &mut slot {
            Some(t) => t.total(),
            None => 0,
        };
        let last = match pair.get_mut(1) {
            Some(t) => t.total(),
            None => 0,
        };
        all.len() as i64 * 1000000000000 + first.total() * 1000 + second + last",
    );
    let named = copies(
        "let mut all = vec![Tally::new()];
        let mut first = Tally::new();
        let mut slot = Tally::new();
        let mut last = Tally::new();
        for n in 0..1000 {
            all.push(Tally::new());
            first.add(n);
            all.push(Tally::new());
            slot.add(n);
            last.add(1);
            last.add(1);
        }
        all.len() as i64 * 1000000000000 + first.total() * 1000 + slot.total() + last.total()",
    );
    let expected = (2001 * 1000000000000 + 499500 * 1000 + 499500 + 2000, 0);
    assert_eq!(through, expected, "a copy stood in for a closure's borrow");
    assert_eq!(named, expected);
}

/// A native call's output, a `&mut self` and a `&self` call on a local
/// and a `format!` argument reach the value where it is: a hundred of each
/// copy nothing (T126). Before, the output was copied to check it, each
/// call copied its receiver twice, and each argument was copied twice.
#[test]
fn native_calls_reach_their_values_without_a_copy() {
    for (body, expected) in [
        ("let a = Tally::new(); 0", 0),
        (
            "let mut a = Tally::new(); for n in 0..100 { a.add(n); } a.total()",
            4950,
        ),
        (
            "let mut a = Tally::new(); a.add(2); let b = Tally::new(); let mut sum = 0;
            for _ in 0..100 { sum += a.total() + b.total(); } sum",
            200,
        ),
        (
            "let mut a = Tally::new(); a.add(12); let mut len = 0;
            for _ in 0..100 { len += format!(\"{a:?} {:?}\", a).len(); } len as i64",
            1900,
        ),
    ] {
        assert_eq!(copies(body), (expected, 0), "{body}");
    }
}

/// A closure passed as a function's `&mut impl FnMut` argument, named or
/// written in place, is called where the caller has it: a thousand calls
/// through each copy no `Tally` beyond what the same calls by name copy
/// (T175). Before, the call didn't find the parameter, and a closure
/// written in place was refused.
#[test]
fn closures_passed_by_mut_reference_copy_nothing() {
    let items = "fn twice(f: &mut impl FnMut(i64)) {
        f(1);
        f(2);
    }";
    let through = copies_with(
        items,
        "let mut t = Tally::new();
        let mut u = Tally::new();
        let mut add = |k| t.add(k);
        for _ in 0..1000 {
            twice(&mut add);
            twice(&mut |k| u.add(k * 10));
        }
        t.total() + u.total()",
    );
    let named = copies(
        "let mut t = Tally::new();
        let mut u = Tally::new();
        let mut add = |k| t.add(k);
        let mut add_ten = |k| u.add(k * 10);
        for _ in 0..1000 {
            add(1);
            add(2);
            add_ten(1);
            add_ten(2);
        }
        t.total() + u.total()",
    );
    assert_eq!(
        through,
        (33000, 0),
        "a copy stood in for a closure's borrow"
    );
    assert_eq!(named, (33000, 0));
}

/// A local a closure captured is shared, and a `&self` call on it, inside
/// a closure or after one, is lent the value under its lock: a thousand
/// reads copy no `Tally` (T178). Before, each read copied it.
#[test]
fn captured_locals_are_read_without_a_copy() {
    for (body, expected) in [
        (
            "let mut t = Tally::new(); let mut sum = 0;
            for n in 0..1000 { let mut add = |k| t.add(k); add(n); sum += t.total(); } sum",
            166666500,
        ),
        (
            "let mut t = Tally::new(); t.add(2); let show = || t.total();
            let mut sum = 0; for _ in 0..1000 { sum += show(); } sum",
            2000,
        ),
        (
            "let mut t = Tally::new(); { let mut add = |k| t.add(k); add(5); }
            let mut sum = 0; for _ in 0..1000 { sum += t.total(); } sum",
            5000,
        ),
    ] {
        assert_eq!(copies(body), (expected, 0), "{body}");
    }
}

/// A script state that native generic code holds as a proxy (D594) is lent
/// to the script's `update(&mut State, ..)` and `view(&State)` as itself: a
/// thousand of each copy no `Tally` it holds, as Rust's calls copy none.
/// From script code, `view(&state)` copies `state` (a shared borrow is a
/// copy) and so does every field read in either body, crossing or not:
/// those are open items of their own, so these bodies read no field.
#[cfg(feature = "rust-import")]
#[test]
fn a_proxy_lends_its_state_to_script_functions_without_a_copy() {
    use rawr_runtime::Dynamic;

    struct Serve(rawr_runtime::future::Program);

    impl rawr_runtime::future::Host for Serve {
        fn invoke(
            &self,
            function: &rawr_runtime::item::Value,
            arguments: &mut [Dynamic],
        ) -> rawr_runtime::RawrResultOf<Dynamic> {
            self.0.invoke(function, arguments)
        }

        fn share(&self) -> Option<rawr_runtime::future::Program> {
            Some(self.0.clone())
        }
    }

    rawr_runtime::host::debug::register::<Tally>();
    let mut engine = rawr_runtime::Engine::new();
    engine.register_host_facade(facade()).unwrap();
    let engine = rawr_runtime::Shared::new(engine);
    let authority = crate::program::compile::authority(
        &engine,
        "use tally::Tally;
            pub struct State { tally: Tally, count: i64, label: String }
            pub fn make() -> State {
                State { tally: Tally::new(), count: 0, label: String::from(\"count\") }
            }
            pub fn update(state: &mut State, by: i64) {
                let _ = by;
            }
            pub fn view(state: &State) -> i64 {
                1005
            }",
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let mut runtime = rawr_runtime::host::runtime::Builder::new(facade());
    runtime
        .bind("tally::Tally::new", |_| Ok(Dynamic::from(Tally(0))))
        .unwrap();
    runtime
        .bind("tally::Tally::add", |args| {
            let n = args[1].as_int().expect("an i64");
            args[0].write_lock::<Tally>().expect("a tally").0 += n;
            Ok(Dynamic::UNIT)
        })
        .unwrap();
    runtime
        .bind("tally::Tally::total", |args| {
            Ok(Dynamic::from_int(
                args[0].read_lock::<Tally>().expect("a tally").0,
            ))
        })
        .unwrap();
    let mut registry = rawr_runtime::host::runtime::Registry::new();
    registry.install(runtime.finish()).unwrap();
    let registry = rawr_runtime::Shared::new(registry);
    let item = |name: &str| {
        authority
            .items()
            .find(|item| item.key().name() == name)
            .unwrap()
            .clone()
    };
    let program = rawr_runtime::island::shared(rawr_runtime::Shared::new(
        crate::reload::BoundCatalog::new(authority.clone(), registry.clone()),
    ));
    rawr_runtime::future::serve(std::rc::Rc::new(Serve(program)));
    let made = authority
        .invoke_bound(&item("make"), &mut [], registry)
        .unwrap_or_else(|error| panic!("{error}"));
    COPIES.with(|copies| copies.set(0));
    let mut state = rawr_runtime::crossing::Proxy::new(made);
    let update = rawr_runtime::crossing::Slot::new();
    update
        .set(Dynamic::from(item("update")), vec![None, None])
        .unwrap();
    let view = rawr_runtime::crossing::Slot::new();
    view.set(Dynamic::from(item("view")), vec![None]).unwrap();
    let mut shown = 0;
    for _ in 0..1000 {
        let mut values = [state.lend_mut(), Dynamic::from_int(1)];
        let _ = update.filled().invoke(&mut values, &[0]);
        state.restore(std::mem::take(&mut values[0]));
    }
    let after_update = COPIES.with(Cell::get);
    for _ in 0..1000 {
        shown = view
            .filled()
            .invoke(&mut [state.lend()], &[])
            .as_int()
            .unwrap();
    }
    assert_eq!((shown, after_update, COPIES.with(Cell::get)), (1005, 0, 0));
    // A call reads one pass's function and witnesses together: what it
    // read stays that pair while a later pass fills the slot again.
    let read = update.filled();
    update.set(Dynamic::from(item("view")), vec![None]).unwrap();
    assert_eq!(
        (read.witnesses().len(), update.filled().witnesses().len()),
        (2, 1)
    );
}

/// Script structs holding 100 native values in each `Vec`, for
/// `struct_places`.
const STATE: &str = "struct Inner { items: Vec<Tally>, count: i64 }
    impl Inner {
        fn bump(&mut self, n: i64) { self.count += n; }
        fn total(&self) -> i64 { self.count }
        fn with(&self, state: &State) -> i64 { self.count + view(state) }
        fn absorb(&mut self, other: &mut Inner) { self.count += other.count; other.count = 0; }
    }
    struct State { inner: Inner, items: Vec<Tally>, count: i64 }
    impl State {
        fn show(&self) -> i64 { view(self) }
        fn sizes(&self) -> i64 { lens(&self.items) + lens(&self.inner.items) }
    }
    fn set(state: &mut State, n: i64) { state.count = n; }
    fn view(state: &State) -> i64 { state.count + state.items.len() as i64 + peek(state) }
    fn peek(state: &State) -> i64 { state.inner.count }
    fn two(a: &State, b: &Inner) -> i64 { a.count + b.count }
    fn both(a: &mut State, b: &mut Inner) { a.count += 1; b.count += 1; }
    fn pair(a: &mut Inner, b: &mut Inner) { a.count += b.count; b.count = 1; }
    fn lens(items: &Vec<Tally>) -> i64 { items.len() as i64 }
    fn filled() -> Vec<Tally> {
        let mut items = Vec::new();
        for _ in 0..100 { items.push(Tally::new()); }
        items
    }";

/// What `work`, run a thousand times on a `State` made of `STATE`'s
/// structs, adds to `sum`, and how many `Tally` values the run copied.
fn struct_places(work: &str) -> (i64, usize) {
    copies_with(
        STATE,
        &format!(
            "let mut s = State {{ inner: Inner {{ items: filled(), count: 0 }}, items: filled(), count: 0 }};
            let mut sum = 0;
            for n in 0..1000 {{ {work} }}
            sum"
        ),
    )
}

/// A field read, a field written directly or through `&mut`, a nested
/// field, a method called on a field and a field's element reach the
/// place itself: a thousand of each copy no `Tally` (T248, T143, T167).
/// Before, each field read copied the struct, so its 100 values, once,
/// and each write through `&mut` twice.
#[test]
fn struct_fields_are_reached_without_a_copy() {
    for (work, expected) in [
        ("sum += s.count; s.count = n;", 498501),
        ("set(&mut s, n); sum += s.count;", 499500),
        ("let r = &mut s; r.count = n; sum += r.count;", 499500),
        (
            "s.inner.count = n; sum += s.inner.count + s.inner.items.len() as i64;",
            599500,
        ),
        ("s.inner.bump(1); sum += s.inner.total();", 500500),
        ("s.items[0].add(n); sum += s.items[0].total();", 166666500),
        (
            "s.items.push(Tally::new()); sum += s.items.len() as i64;",
            600500,
        ),
    ] {
        assert_eq!(struct_places(work), (expected, 0), "{work}");
    }
    // The same reads, writes and borrows of locals copy nothing either.
    let named = copies_with(
        STATE,
        "let items = filled();
        let mut count = 0;
        let mut sum = 0;
        for n in 0..1000 {
            sum += count;
            count = n;
            sum += count + items.len() as i64 + lens(&items);
        }
        sum",
    );
    assert_eq!(named, (498501 + 499500 + 200000, 0));
}

/// A struct or a field of one passed by `&` to a function, passed on from
/// there, passed as `self`, to a method, or beside another, is lent: a
/// thousand calls copy no `Tally` (T248). Before, each call copied the
/// struct, and each field read inside it copied it again, three copies a
/// call, and `&s.items` copied the field.
#[test]
fn structs_passed_by_reference_are_lent() {
    for (work, expected) in [
        ("s.count = n; sum += view(&s);", 599500),
        ("s.count = n; sum += s.show();", 599500),
        (
            "let o = Inner { items: filled(), count: n }; sum += two(&s, &o);",
            499500,
        ),
        (
            "s.count = n; let o = Inner { items: filled(), count: 1 }; sum += o.with(&s);",
            600500,
        ),
        ("s.inner.count = n; sum += two(&s, &s.inner);", 499500),
        (
            "sum += lens(&s.items) + lens(&s.inner.items) + s.sizes();",
            400000,
        ),
        (
            "let r = &s; sum += r.count + r.items.len() as i64 + view(r);",
            200000,
        ),
        (
            "let r = &s.inner; sum += r.count + lens(&r.items) + r.total();",
            100000,
        ),
    ] {
        assert_eq!(struct_places(work), (expected, 0), "{work}");
    }
}

/// Traits over `STATE`'s structs, for
/// `structs_passed_by_reference_through_traits_are_lent`: a widget-shaped
/// `Measure` whose impls pass the state on through a generic bound, a
/// trait object and a boxed one, and a `Count` the state itself
/// implements.
const MEASURES: &str = "trait Measure { fn measure(&mut self, state: &State) -> i64; }
    struct Leaf;
    impl Measure for Leaf {
        fn measure(&mut self, state: &State) -> i64 { view(state) + state.count() }
    }
    struct Group<W> { children: Vec<W> }
    impl<W: Measure> Measure for Group<W> {
        fn measure(&mut self, state: &State) -> i64 {
            let mut sum = 0;
            for child in self.children.iter_mut() { sum += child.measure(state); }
            sum
        }
    }
    struct Boxed { inner: Box<dyn Measure> }
    impl Measure for Boxed {
        fn measure(&mut self, state: &State) -> i64 { self.inner.measure(state) }
    }
    fn through<M: Measure>(m: &mut M, state: &State) -> i64 { m.measure(state) }
    fn object(m: &mut dyn Measure, state: &State) -> i64 { m.measure(state) }
    trait Count { fn count(&self) -> i64; }
    impl Count for State { fn count(&self) -> i64 { self.count } }
    fn counted<C: Count>(c: &C) -> i64 { c.count() }";

/// A struct passed by `&` to a trait's method through a generic bound, a
/// `&mut dyn` and a `Box<dyn>`, and passed on from there, is lent, and so
/// is the receiver of a trait's method reached through a bound: a
/// thousand calls copy no `Tally`. Before, each trait call copied the
/// struct, once per level, and each dispatch copied its receiver.
#[test]
fn structs_passed_by_reference_through_traits_are_lent() {
    let tree = "Group { children: vec![
        Boxed { inner: Box::new(Leaf) },
        Boxed { inner: Box::new(Group { children: vec![Leaf, Leaf] }) },
    ] }";
    for (work, expected) in [
        (
            format!("s.count = n; let mut g = {tree}; sum += through(&mut g, &s);"),
            3297000,
        ),
        (
            format!("s.count = n; let mut g = {tree}; sum += object(&mut g, &s);"),
            3297000,
        ),
        ("s.count = n; sum += counted(&s);".to_string(), 499500),
    ] {
        let items = format!("{STATE}\n{MEASURES}");
        let run = copies_with(
            &items,
            &format!(
                "let mut s = State {{ inner: Inner {{ items: filled(), count: 0 }}, items: filled(), count: 0 }};
                let mut sum = 0;
                for n in 0..1000 {{ {work} }}
                sum"
            ),
        );
        assert_eq!(run, (expected, 0), "{work}");
    }
}

/// A local, or a field of one, passed to a `&mut` parameter after the
/// first moves in and back out of the call: a thousand calls copy no
/// `Tally` (T248). Before, each copied the value in, out of the callee
/// and back into the place, three copies a call.
#[test]
fn locals_passed_by_mut_reference_move_in_and_out() {
    for (work, expected) in [
        (
            "let mut o = Inner { items: filled(), count: n }; both(&mut s, &mut o);
            pair(&mut o, &mut s.inner); sum += o.count + s.inner.count;",
            502499,
        ),
        (
            "let mut o = Inner { items: filled(), count: 0 }; s.inner.count = n;
            o.absorb(&mut s.inner); sum += o.count + s.inner.count;",
            499500,
        ),
    ] {
        assert_eq!(struct_places(work), (expected, 0), "{work}");
    }
}

/// A `&mut` borrow of a native element fixes its index where it is made,
/// as Rust does (T392): changing the index's local after the borrow still
/// reaches the first element, and each call through the borrow reaches
/// the value itself, copying no `Tally`.
#[test]
fn element_borrows_fix_their_index_without_a_copy() {
    let (value, copies) = copies(
        "let mut all = vec![Tally::new(), Tally::new()];
        let mut i = 0;
        let r = &mut all[i];
        i = 1;
        for n in 0..100 {
            r.add(n);
        }
        all[0].total() * 10 + all[1].total() + i as i64 * 1000000",
    );
    assert_eq!(value, 4950 * 10 + 1000000);
    assert_eq!(copies, 0);
}

/// A widget tree drawing into a `&mut` renderer, for
/// `a_mut_renderer_passed_down_a_tree_is_lent`: each impl passes the
/// renderer on, through a generic bound, a `Box<dyn>`, a free function's
/// second `&mut` parameter and a method's.
const DRAWS: &str = "struct Renderer { items: Vec<Tally>, count: i64 }
    trait Widget { fn draw(&self, renderer: &mut Renderer, depth: &mut i64); }
    struct Leaf;
    impl Widget for Leaf {
        fn draw(&self, renderer: &mut Renderer, depth: &mut i64) {
            mark(depth, renderer);
            renderer.count += 1;
        }
    }
    struct Group<W> { children: Vec<W> }
    impl<W: Widget> Widget for Group<W> {
        fn draw(&self, renderer: &mut Renderer, depth: &mut i64) {
            for child in self.children.iter() { child.draw(renderer, depth); }
        }
    }
    struct Boxed { inner: Box<dyn Widget> }
    impl Widget for Boxed {
        fn draw(&self, renderer: &mut Renderer, depth: &mut i64) {
            let mut layer = Layer { depth: 0 };
            layer.enter(renderer);
            self.inner.draw(renderer, depth);
        }
    }
    struct Layer { depth: i64 }
    impl Layer {
        fn enter(&mut self, renderer: &mut Renderer) { self.depth += 1; renderer.count += self.depth; }
    }
    fn mark(depth: &mut i64, renderer: &mut Renderer) { *depth += 1; renderer.count += renderer.items.len() as i64; }
    fn render<W: Widget>(widget: &W, renderer: &mut Renderer, depth: &mut i64) { widget.draw(renderer, depth); }
    fn render_dyn(widget: &dyn Widget, renderer: &mut Renderer, depth: &mut i64) { widget.draw(renderer, depth); }
    fn filled() -> Vec<Tally> {
        let mut items = Vec::new();
        for _ in 0..100 { items.push(Tally::new()); }
        items
    }";

/// A `&mut` renderer passed down a widget tree, through generic bounds,
/// `dyn` calls, a free function's second `&mut` parameter and an inherent
/// method's, is lent at every level (D1150.1): a thousand frames copy no
/// `Tally`. Before, each level that passed its `&mut` parameter on copied
/// the renderer into the call.
#[test]
fn a_mut_renderer_passed_down_a_tree_is_lent() {
    let tree = "Group { children: vec![
        Boxed { inner: Box::new(Leaf) },
        Boxed { inner: Box::new(Group { children: vec![Leaf, Leaf] }) },
    ] }";
    for render in ["render", "render_dyn"] {
        let run = copies_with(
            DRAWS,
            &format!(
                "let mut renderer = Renderer {{ items: filled(), count: 0 }};
                let tree = {tree};
                let mut depth = 0;
                for _ in 0..1000 {{ {render}(&tree, &mut renderer, &mut depth); }}
                renderer.count + depth"
            ),
        );
        assert_eq!(run, (305000 + 3000, 0), "{render}");
    }
}

/// A shared loop over a `Vec`'s elements, and `get` matched by a pattern,
/// lend each element where it is (D1151.2): a thousand passes over native
/// values and over script structs holding them copy no `Tally`. Before,
/// `for x in &v` copied each element once, `.iter()` twice,
/// `.iter().enumerate()` four times, `.iter().zip(..)` ten times and
/// `if let Some(x) = v.get(0)` five times.
#[test]
fn shared_iteration_lends_each_element() {
    let items = "struct Node { items: Vec<Tally>, count: i64 }
    struct Tree { children: Vec<Node> }
    impl Tree {
        fn total(&self) -> i64 {
            let mut sum = 0;
            for child in &self.children { sum += child.count + child.items.len() as i64; }
            for (child, other) in self.children.iter().zip(self.children.iter()) {
                sum += child.count * other.count;
            }
            sum
        }
    }
    fn filled() -> Vec<Tally> {
        let mut items = Vec::new();
        for _ in 0..10 { items.push(Tally::new()); }
        items
    }";
    for (work, expected) in [
        ("for t in &v { sum += t.total(); }", 3000),
        ("for t in v.iter() { sum += t.total(); }", 3000),
        (
            "for (i, t) in v.iter().enumerate() { sum += t.total() + i as i64; }",
            4000,
        ),
        (
            "for (a, b) in v.iter().zip(v.iter()) { sum += a.total() * b.total(); }",
            5000,
        ),
        ("if let Some(t) = v.get(1) { sum += t.total(); }", 2000),
        ("for n in &tree.children { sum += n.count; }", 3000),
        (
            "for (i, n) in tree.children.iter().enumerate() { sum += n.count * i as i64; }",
            2000,
        ),
        (
            "for (a, b) in tree.children.iter().zip(&tree.children) { sum += a.count + b.count; }",
            6000,
        ),
        ("sum += tree.total();", 28000),
    ] {
        let run = copies_with(
            items,
            &format!(
                "let mut v = vec![Tally::new(), Tally::new()];
                v[0].add(1);
                v[1].add(2);
                let tree = Tree {{ children: vec![
                    Node {{ items: filled(), count: 1 }},
                    Node {{ items: filled(), count: 2 }},
                ] }};
                let mut sum = 0;
                for _ in 0..1000 {{ {work} }}
                sum"
            ),
        );
        assert_eq!(run, (expected, 0), "{work}");
    }
}
