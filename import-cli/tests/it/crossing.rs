//! A script's own types and functions cross into a native generic entry
//! point in the shape of a GUI library's `run` (D594): `run::<S, M, U, V>`
//! makes the state with the script type's `Default`, names it by
//! `type_name`, and calls the script's `update(&mut S, M)` and its
//! higher-ranked `view(&S) -> Widget<'_, M>`, whose label borrows the
//! state's string. The output is `cargo run`'s, and a body edit takes
//! effect at the next event with the state kept. Build the driver first,
//! as for `plain`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::support::fixture::Lease;
use crate::support::{cargo_s_report, start, Fixture};

/// The fixture, whose lanes hold the program's own native modules, which
/// only some variants declare, beside them, so that rustfmt finds them
/// from each.
static CROSSING: Fixture = Fixture::with(
    "crossing",
    &[
        ("src/download.rs", "variants/download.rs"),
        ("src/flagged.rs", "variants/flagged.rs"),
    ],
);

/// A lane of the fixture, with `variant` from `variants/` as its `main.rs`
/// when given.
fn lane(variant: Option<&str>) -> Lease {
    match variant {
        Some(variant) => {
            let main = CROSSING.read(&format!("variants/{variant}"));
            CROSSING.lease(&[("src/main.rs", &main)])
        }
        None => CROSSING.lease(&[]),
    }
}

/// `rawr-import run` on a lane of the fixture with `variant` from
/// `variants/` as its `main.rs` when given: its stdout without the process
/// id, which `cargo run` of the same crate prints too.
fn printed(variant: Option<&str>) -> String {
    printed_in(&lane(variant))
}

/// `rawr-import run` on the project at `root`, as `printed` gives it.
fn printed_in(root: &std::path::Path) -> String {
    let run = crate::support::rawr_import()
        .arg("run")
        .arg(root)
        .env("RAWR_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .env_remove("EVENTS_COUNT")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
    stdout
        .lines()
        .filter(|line| !line.starts_with("pid "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The Rust sources of the adapter crate's `src` directory at `adapters`,
/// joined: each `.rs` file, never the digest blobs beside them.
fn adapter_sources(adapters: &std::path::Path) -> String {
    let mut bound = String::new();
    for entry in fs::read_dir(adapters).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "rs") {
            bound.push_str(&fs::read_to_string(path).unwrap());
        }
    }
    bound
}

/// What both programs print after their first lines, as `cargo run` does.
const EVENTS: &str = "1 view \n1 message Increment\n2 view count 1\n2 message Increment\n\
                      3 view count 2\n3 message Increment\nlast view count 3";

#[test]
fn a_script_state_message_update_and_view_run_under_a_native_generic_run() {
    assert_eq!(printed(None), format!("title crossing::Counter\n{EVENTS}"));
}

/// iced's shape: `application(Counter::update, Counter::view)` takes the
/// methods through traits implemented for every `Fn` of their shape, and
/// the theme and renderer are the ones the view's widget names.
#[test]
fn methods_cross_through_traits_over_fn_as_iced_takes_them() {
    assert_eq!(
        printed(Some("application.rs")),
        format!("title crossing::Counter\ntheme events::Theme\n{EVENTS}")
    );
}

/// iced's counter: `column![button("Increment"), text(value).size(50),
/// ..]` from `fn view(&self) -> impl Widget<Message>`. Only `Widget`'s
/// defaulted `Renderer`, a parameterless alias that is the only name of
/// its type, and the crate's impls decide the hidden type's renderer
/// (D604), and a string literal fills `button`'s content as `&'static
/// str`. The output is `cargo run`'s.
#[test]
fn a_counter_whose_view_only_a_traits_defaults_and_impls_fix_runs() {
    assert_eq!(
        printed(Some("counter.rs")),
        "title crossing::Counter\n\
         renderer events::widgets::fallback::Renderer<events::widgets::backend::Gpu, events::widgets::backend::Soft>\n\
         1 view pad 20 [Increment] 0@50 [Decrement]\n1 message Increment\n\
         2 view pad 20 [Increment] 1@50 [Decrement]\n2 message Increment\n\
         3 view pad 20 [Increment] 2@50 [Decrement]\n3 message Increment\n\
         4 view pad 20 [Increment] 3@50 [Decrement]\n4 message Decrement\n\
         last view pad 20 [Increment] 2@50 [Decrement]"
    );
}

/// iced's counter with `Button<'a, Message, W, Theme>`, whose `Widget`
/// impl holds when its content's does: the content is a string literal,
/// whose impl for `&str` no facade header writes. The impl is chosen by
/// its self type, as rustc chooses it, so the tile's theme is the one the
/// view's `impl Widget<Message>` gives, and the tile lives in the view's
/// region at that type. The output is `cargo run`'s.
#[test]
fn a_widget_whose_impl_bounds_its_contents_takes_the_views_theme() {
    let (rawr, cargo) = both_printed("tiled.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 20 <'Increment'> 0@50 <'Decrement'>\n1 message Increment"),
        "{rawr}"
    );
}

/// A view of text alone in iced's earlier widgets, `fn view(&self) ->
/// Element<'_, Message>`, whose element is made by `Element::from` and by
/// `.into()`: only the return type names the message, theme and renderer,
/// as rustc infers them from it, and each value lives in the view's region
/// at its full type. The output is `cargo run`'s.
#[test]
fn a_text_only_view_takes_its_types_from_its_return_type() {
    for variant in ["classic.rs", "classic_into.rs"] {
        let (rawr, cargo) = both_printed(variant, "");
        assert_eq!(rawr, cargo, "{variant}");
        assert!(rawr.contains("1 view center hi"), "{variant}: {rawr}");
    }
}

/// iced's `.boxed()`: a method of an extension trait no widget implements
/// itself, which a blanket impl over the crate's own `Widget` gives every
/// widget, on a button and on text of generic types. The output is `cargo
/// run`'s.
#[test]
fn a_method_of_a_blanket_extension_trait_runs_on_generic_widgets() {
    let (rawr, cargo) = both_printed("framed.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 20 [Increment] [Decrement]\n1 message Increment")
            && rawr.contains("3 view pad 20 [Increment] 2@50\n3 message Increment")
            && rawr.ends_with("last view pad 20 [Increment] 3@50"),
        "{rawr}"
    );
}

/// iced's modal and toast helpers: an `impl Widget<Message>` parameter
/// called with a button and with text, and a function generic over its
/// message that builds a crate widget, each compiled once per
/// instantiation its callers use (D629). The output is `cargo run`'s.
#[test]
fn generic_functions_over_crate_types_run_once_per_instantiation() {
    let (rawr, cargo) = both_printed("instances.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 pad 5 [Increment] pad 7 0@50 [Decrement]")
            && rawr.ends_with("last view pad 0 pad 5 [Increment] pad 7 2@50 [Decrement]"),
        "{rawr}"
    );
}

/// A function's `Wrapper<impl SomeTrait>`, which a generic `pipe_for(&w)`
/// gives a pipe of signals of, and a generic driver takes the pipe and the
/// wrapper: each call that takes a value of a type holding the opaque type
/// beside the wrapper's own, as `Driver::new(pipe, &stepper)` takes a pipe
/// of `Signal<Wrapper<impl SomeTrait>>`, is compiled where rustc knows the
/// wrapper's type, and reaches each operand at its own type (#2060). The
/// output is `cargo run`'s.
#[test]
fn a_generic_driver_of_an_opaque_types_wrapper_takes_its_pipe() {
    let (rawr, cargo) = both_printed("piped.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("told ready, took 3, failed stay, moved 3\ncount 3"),
        "{rawr}"
    );
}

/// The same driver drained in a loop, of a pipe a generic `pipe()` makes
/// from nothing, whose signals' type only the driver's call that takes it
/// shows, as `Driver::with_start(pipe, &stepper, None)` does: the pipe,
/// each variant's constructor and each match of a signal are compiled
/// where rustc knows the wrapper's type, and the optional start, of the
/// wrapper's associated type, is reached at it (#2078, #2060). Each
/// signal's step moves from a binding fresh in each iteration (#2077). The
/// output is `cargo run`'s.
#[test]
fn a_generic_pipe_of_an_opaque_types_wrapper_is_drained_in_a_loop() {
    let (rawr, cargo) = both_printed("drained.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("told failed stay\ncount 6"), "{rawr}");
}

/// iced_test's `Emulator::with_preset(.., None)` of iced's `Application<
/// impl Program>`: `tester::started(&stepper, None)` takes an `Option<&
/// Start<S::Out>>` at `S = Stepped<impl Stepper<Out = u32>>` of `events`,
/// whose impl forwards `Out` to the opaque type's. The impl is a case of
/// `S: Stepper` that `tester` can't name, read through the crate that
/// declares `Stepped`, and the opaque type's bound gives `u32` (#2060).
/// The output is `cargo run`'s.
#[test]
fn a_forwarded_associated_type_of_another_crates_wrapper_is_its_opaque_types() {
    let manifest = CROSSING.read("Cargo.toml").replace(
        "[dependencies]",
        "[dependencies]\ntester = { path = \"tester\" }",
    );
    let main = CROSSING.read("variants/started.rs");
    let root = CROSSING.lease(&[("Cargo.toml", &manifest), ("src/main.rs", &main)]);
    let (rawr, cargo) = both_printed_in(&root, "", &[]);
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("started 5"), "{rawr}");
}

/// iced's text, system_information and multi_window: `new` gives the
/// state and its first task, `(Self, Task<Message>)`, which
/// `application(..)` takes through `BootFn` and the tuple's `IntoBoot`.
/// The task's message arrives first, and `update` calls `Self::new()`
/// again. The output is `cargo run`'s.
#[test]
fn a_boot_function_giving_the_state_and_a_task_runs() {
    let (rawr, cargo) = both_printed("boot.rs", "Refresh");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("boot message Loaded(7)\n1 view pad 0 <x Refresh:0> \"7\"")
            && rawr.contains("1 message Refresh(false)\ntask message Loaded(7)"),
        "{rawr}"
    );
}

/// M1's shape at its view: `main` passes `Tinted::view`, whose output is
/// `impl Widget<Message>`, to `controls::run`, which runs from source as
/// `iced::run` does and hands it to the native `application(..)`, a
/// closure of the from-source frame's that the runner holds at the
/// stand-in of `Widget` too (D1200.1). The output is `cargo run`'s.
#[test]
fn a_view_a_from_source_run_hands_to_a_native_application_runs() {
    let (rawr, cargo) = both_printed("ran_view.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 tinted@16 [Press]\n1 message Press"),
        "{rawr}"
    );
}

/// iced's delineate: `selector::find(id)` is generic over `Selector`, a
/// trait with an associated output that the crate also implements for
/// `FnMut` closures, and takes the widget `Id` with no closure. Its task's
/// `Option<Target>` maps into a message. iced's scrollable: a palette
/// field's `Color`, which the program names by no path, converts into a
/// `Background` by `.into()` through `From`. The output is `cargo run`'s.
#[test]
fn a_selector_finds_by_id_and_a_fields_color_converts_into_a_background() {
    let (rawr, cargo) = both_printed("found.rs", "Refresh");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("Some(50.0) Color(Color { r: 3, g: 4, b: 5 })"),
        "{rawr}"
    );
}

/// iced's system_information: `Task::map(Message::InformationReceived)`
/// calls the variant on another thread, as iced's executor does, with a
/// crate value native code made. The message is made where it is
/// delivered, and the view reads the crate value's fields from a variant.
/// The output is `cargo run`'s.
#[test]
fn a_crate_value_mapped_on_another_thread_reaches_its_message() {
    let (rawr, cargo) = both_printed("system.rs", "Refresh");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "boot message InformationReceived(Info { name: \"fixture\", cores: Some(4) })"
        ) && rawr.ends_with("last view pad 0 <Refresh:0> \"fixture with 4 cores\""),
        "{rawr}"
    );
}

/// iced's text: a `Task<Result<Vec<Family>, Error>>` of a crate enum is
/// mapped on another thread by `Result::ok`, which gives back a crate
/// value through an arena of the call's own, and then by a variant, whose
/// message is made where it is delivered. `and_then` takes the bounded
/// generic `Task::done`, `listen_with` takes a closure where it takes a
/// function pointer and calls it on another thread with crate values, and
/// `pick(..)` takes a slice of the crate enum with
/// `Family::to_string`, which borrows each option. The output is `cargo
/// run`'s.
#[test]
fn text_example_task_chains_pointer_callables_and_crate_slices_run() {
    let (rawr, cargo) = both_printed("fonts.rs", "Mono");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("boot message FamiliesListed([Monospace, Serif])\nheard Rescaled(2.0)")
            && rawr.ends_with("last view pad 0 <Mono: *Mono|Serif> \"Mono at 2 in 7\""),
        "{rawr}"
    );
}

/// Generic methods over a crate's trait, a generic associated function
/// giving `impl Widget<M>`, and a generic function whose parameter reaches
/// a crate function only in its body, called with a crate color and with a
/// script type that converts into one: each is compiled once per
/// instantiation its callers use (D629). The output is `cargo run`'s.
#[test]
fn generic_methods_and_body_only_generics_run_once_per_instantiation() {
    let (rawr, cargo) = both_printed("methods.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "1 view pad 0 pad 5 [Increment] pad 7 0@50 pad 1 [Decrement] \
             painted rgb(1, 2, 0)@16 painted rgb(10, 20, 30)@16"
        ) && rawr.contains("4 message Decrement"),
        "{rawr}"
    );
}

/// iced's custom_quad and custom_widget: the program's own widget
/// implements the crate's widget trait over any message, theme and
/// renderer its bound on the crate's renderer trait admits, and `draw`
/// calls the renderer's `fill_quad`. The impl is compiled for the use the
/// crate's bound makes of it, at the crate's renderer (D629), and its
/// `press` gives an `Option` of the impl's own parameter. The output is
/// `cargo run`'s.
#[test]
fn a_script_impl_generic_over_a_crate_bound_is_compiled_per_use() {
    let (rawr, cargo) = both_printed("quad.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 custom 10 [quad 10r2 rgb(1, 2, 3)] [Increment] 0@16")
            && rawr
                .ends_with("last view pad 0 custom 13 [quad 13r2 rgb(1, 2, 3)] [Increment] 3@16"),
        "{rawr}"
    );
}

/// iced's the_matrix: a script impl of a crate trait whose associated
/// `State` is a std type Rust code holds as a script value, `RefCell<Vec<
/// i64>>`, which the trait asks `Default` of. The runner names it by a
/// proxy whose `Default` is the type's, and `draw` changes the state the
/// crate keeps between its calls. The output is `cargo run`'s.
#[test]
fn an_associated_state_held_as_a_script_value_crosses() {
    let (rawr, cargo) = both_printed("state.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view canvas[primary 3 cells [1, 10, 20] at 40x30 tick 0#1]")
            && rawr.contains(
                "pressed Increment: canvas[primary 3 cells [2, 10, 20] at 40x30 tick 0#1]"
            ),
        "{rawr}"
    );
}

/// iced's bezier_tool (#990): a script `update` that sets the `&mut
/// Option<Pending>` state the crate lends it, where `Pending` is the
/// program's own type. The crate keeps what the update left, as rustc's
/// does, and `draw` shows it. The output is `cargo run`'s.
#[test]
fn a_state_a_script_update_sets_is_kept_by_the_crate() {
    let (rawr, cargo) = both_printed("pending.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("pressed Increment: canvas[primary pending Some(One { from: 9 })#1]"),
        "{rawr}"
    );
}

/// iced's component: a generic script type implements a crate trait over
/// the message its boxed callback makes, `view` gives `impl Widget<
/// Message>` and `fallback` an `Option<Message>`, both of the impl's own
/// parameter. The impl is compiled for the use the crate's bound makes of
/// it (D629), the view's widgets are made in a region anchored on `self`,
/// and the callback crosses inside the script value. The output is `cargo
/// run`'s.
#[test]
fn a_generic_script_impl_with_an_opaque_view_runs() {
    let (rawr, cargo) = both_printed("panel.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view panel pad 0 [Increment] 0@16\n1 message Changed(1)")
            && rawr.contains("4 message Changed(0)")
            && rawr.ends_with("last view panel pad 0 [Increment] 0@16"),
        "{rawr}"
    );
}

/// iced's multi_window: a view passes a window's view, a method whose
/// `impl Widget` output is declared after its caller, to a generic crate
/// function. The caller waits for that output, and a fresh build asks the
/// crate for what the window's view names before reporting the caller's
/// failure. The output is `cargo run`'s.
#[test]
fn a_view_passing_a_later_methods_opaque_output_to_the_crate_runs() {
    let (rawr, cargo) = both_printed("windows.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 3 pad 0 One 1 0@16 [Increment]\n1 message Increment")
            && rawr.ends_with("last view pad 3 pad 0 One 1 3@16 [Increment]"),
        "{rawr}"
    );
}

/// `rawr-import run` and `cargo run` of a lane of the fixture with
/// `variant` as its `main.rs`, pressing the labels of `presses` in turn:
/// both programs' stdout without the process id.
fn both_printed(variant: &str, presses: &str) -> (String, String) {
    both_printed_in(&lane(Some(variant)), presses, &[])
}

/// `rawr-import run` and `cargo run` of the project at `root` with
/// `flags`, as `both_printed` gives them.
fn both_printed_in(root: &std::path::Path, presses: &str, flags: &[&str]) -> (String, String) {
    let output = |mut command: Command| {
        let run = command
            .current_dir(root)
            .env("EVENTS_PRESS", presses)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .env_remove("EVENTS_COUNT")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        // Without the process id, which differs between the two.
        stdout
            .lines()
            .filter(|line| !line.starts_with("pid "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(root)
        .args(flags)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]).args(flags);
    (output(rawr), output(cargo))
}

/// A package whose `default` feature enables `x` (#1268): marked code's
/// `cfg!(feature = "x")` and `#[cfg(feature = "x")]` statement, and a
/// native module's `cfg!`, hold as Cargo enables the features, with the
/// default ones and with `--no-default-features`. The output is `cargo
/// run`'s.
#[test]
fn a_crate_s_features_follow_cargo_s_feature_flags() {
    let manifest = CROSSING.read("Cargo.toml").replace(
        "[dependencies]",
        "[features]\ndefault = [\"x\"]\nx = []\n\n[dependencies]",
    );
    let main = CROSSING.read("variants/featured.rs");
    let root = CROSSING.lease(&[("Cargo.toml", &manifest), ("src/main.rs", &main)]);
    for (flags, x) in [(&[][..], true), (&["--no-default-features"][..], false)] {
        let (rawr, cargo) = both_printed_in(&root, "", flags);
        assert_eq!(rawr, cargo, "{flags:?}");
        let only = if x { "only with x" } else { "only without x" };
        assert_eq!(
            rawr,
            format!("x {x}\n{only}\nnative x {x}\nsame 3"),
            "{flags:?}"
        );
    }
}

/// iced's `window::Settings { #[cfg(target_os = "macos")]
/// platform_specific: .., ..Default::default() }` (#1331): a crate struct
/// built with a field under `#[cfg(..)]`, and an arm and an array element
/// under one, follow the options rustc sets for the target Cargo builds
/// for. The output is `cargo run`'s.
#[test]
fn a_crate_struct_built_with_a_cfg_field_follows_the_target() {
    let (rawr, cargo) = both_printed("configured.rs", "");
    assert_eq!(rawr, cargo);
    let (radius, family) = if cfg!(unix) {
        (4, "unix")
    } else {
        (5, "windows")
    };
    let wide = cfg!(target_pointer_width = "64");
    assert_eq!(rawr, format!("quad 3 {radius}\nsizes 2\n{family} {wide}"));
}

/// iced's tour (#1074): `padded_button("Back")`, a generic function of the
/// program's own compiled per instantiation, takes the message that a
/// later `.on_press(..)` fixes, as rustc infers it. The output is `cargo
/// run`'s.
#[test]
fn a_generic_functions_parameter_a_later_use_fixes_runs() {
    let (rawr, cargo) = both_printed("padded.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("message NextPressed") && rawr.contains("message BackPressed"),
        "{rawr}"
    );
}

/// iced's gallery and ferris (#1099, #1071): `picture(&handle)` and
/// `picture("ferris")` take the handle the renderer's associated type
/// fixes through the widget's impl, not the argument's own type. The
/// output is `cargo run`'s.
#[test]
fn a_parameter_an_impls_associated_type_fixes_runs() {
    let (rawr, cargo) = both_printed("pictured.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("picture Handle { name: \"sun\" }@1")
            && rawr.contains("explain #ffffff picture Handle { name: \"ferris\" }@2"),
        "{rawr}"
    );
}

/// iced's screenshot (#1632): `picture(handle)` of a `&Handle` a pattern
/// binds, boxed by a method call in one arm of an `if`, takes the handle
/// that the renderer the element's later use fixes gives through the
/// widget impl's `Renderer: imaging::Renderer<Handle = Handle>`, not the
/// argument's own `&Handle` (E0271 before). The output is `cargo run`'s.
#[test]
fn a_handle_a_later_renderer_fixes_through_a_boxed_method_runs() {
    let (rawr, cargo) = both_printed("screened.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 Press the button@16 [Increment]")
            && rawr.contains("2 view pad 0 picture Handle { name: \"shot\" }@1 [Increment]"),
        "{rawr}"
    );
}

/// iced's screenshot at iced's own renderer (#1939): the fallback renderer
/// over backends a public path reaches is no alias's only name, so its
/// handle is the generic impl's `A::Handle` at that instance, which fixes
/// `picture(handle)`'s `Handle` before `impl Into<Handle>` would take the
/// argument's `&Handle` (E0271 before). The output is `cargo run`'s.
#[test]
fn a_handle_a_generic_renderer_impl_gives_at_its_instance_runs() {
    let (rawr, cargo) = both_printed("opened.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("view pad 0 picture Handle { name: \"open\" }@1 [Increment]"),
        "{rawr}"
    );
}

/// iced's editor (#1633): `action(new_icon(), ..)` calls the program's
/// `fn new_icon<Message>() -> impl Widget<Message>`, whose `Message` only
/// the bound of `action`'s parameter fixes, from the message a later
/// argument gives, as rustc infers it. The output is `cargo run`'s.
#[test]
fn a_generic_functions_parameter_the_expected_bound_fixes_runs() {
    let (rawr, cargo) = both_printed("iconed.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 message Increment")
            && rawr.contains("3 view pad 0 pad 0 <'Increment'> New@16 pad 0 <S@12> Save@16 2@16"),
        "{rawr}"
    );
}

/// elevato's view (#1769): the crate's `plaque<'a, Message: 'a>(..) ->
/// impl Widget<Message> + 'a` names `Message` only in its output. The
/// enclosing function's `impl Widget<Message>`, a method's or a free
/// function's, fixes it at a tail, and so does the `impl Widget<Message>`
/// input of the crate's `pressing` it is passed to, as rustc infers it from
/// the expected type. The output is `cargo run`'s.
#[test]
fn a_crate_generic_only_an_opaque_output_names_takes_the_expected_type() {
    let (rawr, cargo) = both_printed("expected.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 'Board' 'Footer' <'Increment'> 0@16")
            && rawr.contains("last view pad 0 'Board' 'Footer' <'Increment'> 3@16"),
        "{rawr}"
    );
}

/// The crate's `plaque` where nothing is expected of its output is rustc's
/// E0284 at the call (#1769): its next solver blames `Message: 'a`.
#[test]
fn a_crate_generic_only_an_opaque_output_names_needs_an_expected_type() {
    let stderr = rejected_as_cargo("expected_none.rs", "E0284");
    assert!(stderr.contains("type annotations needed"), "{stderr}");
}

/// elevato's view with a lifetime (#1804): the crate's `floors<'a,
/// Message: 'a>(floors: u8) -> impl Widget<Message> + 'a`, given by a free
/// function whose `impl Widget<Message>` fixes `Message`. The output is
/// `cargo run`'s.
#[test]
fn an_outliving_opaque_output_takes_the_expected_type() {
    let (rawr, cargo) = both_printed("elevated_lifetimes.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("last view pad 0 floors 0 <'Increment'> 3@16"),
        "{rawr}"
    );
}

/// elevato's view over an extension trait (#1804): the crate's
/// `shaft<Message>(..) -> impl Framed<Message>`, `Framed` defaulting its
/// theme and renderer and extending `Widget` through a blanket impl, is
/// fixed by an enclosing `impl Framed<Message>` and by an `impl
/// Widget<Message>` only the supertrait names. The output is `cargo run`'s.
#[test]
fn an_extension_traits_opaque_output_takes_the_expected_type() {
    let (rawr, cargo) = both_printed("elevated_extension.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("last view pad 0 floors 0 floors 0 <'Increment'> 3@16"),
        "{rawr}"
    );
}

/// elevato's view from a method (#1804): `fn lobby(&self, building:
/// &Building) -> impl Widget<Message>` gives the crate's
/// `lobby(building.floors)`, with the crate's own `Message` imported by a
/// `use`. The output is `cargo run`'s.
#[test]
fn a_methods_opaque_output_of_an_imported_message_takes_the_expected_type() {
    let (rawr, cargo) = both_printed("elevated_method.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("3 message Call") && rawr.contains("last view pad 0 floors 0"),
        "{rawr}"
    );
}

/// elevato's program (#1804): the `game` crate's `view<'a, Message:
/// 'a>(..) -> impl Framed<Message> + 'a` over `events`'s extension trait,
/// whose defaulted renderer `game` can't name, given by a method
/// `view(&self, building: &Building) -> impl Framed<Message>` with
/// `game`'s re-exported `Message`. The opaque type's impl leaves the
/// renderer to the trait's default, as rustc reads the bound. The output
/// is `cargo run`'s.
#[test]
fn another_crates_extension_trait_output_takes_the_expected_type() {
    let manifest = CROSSING.read("Cargo.toml").replace(
        "[dependencies]",
        "[dependencies]\ngame = { path = \"game\" }",
    );
    let main = CROSSING.read("variants/elevated_game.rs");
    let root = CROSSING.lease(&[("Cargo.toml", &manifest), ("src/main.rs", &main)]);
    let (rawr, cargo) = both_printed_in(&root, "", &[]);
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view game floors 0") && rawr.ends_with("last view game floors 0"),
        "{rawr}"
    );
}

/// iced's `ViewFn` shape, as elevato's game (#1770): the crate's `run`
/// takes `Program::view` as a higher-ranked `View<'a, P, M>`, whose blanket
/// impl for every `Fn(&'a P, &'a Building) -> W` gives what the method
/// gives, the crate's `floors(building, ..)`, an opaque `impl Widget<M> +
/// 'a` that borrows the building. The game maps and boxes it. The output
/// is `cargo run`'s.
#[test]
fn a_crates_opaque_value_through_a_higher_ranked_view_trait_runs() {
    let (rawr, cargo) = both_printed("viewed.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view map floors 0/2") && rawr.contains("3 view map floors 2/2"),
        "{rawr}"
    );
}

/// The `ViewFn` shape of `viewed.rs`, where the crate's `tower(..)` gives
/// an opaque `impl Widget<M>` that borrows nothing of the building. The
/// output is `cargo run`'s.
#[test]
fn a_crates_owned_opaque_value_through_a_higher_ranked_view_trait_runs() {
    let (rawr, cargo) = both_printed("viewed_owned.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view map tower 0/2") && rawr.contains("3 view map tower 2/2"),
        "{rawr}"
    );
}

/// iced's gallery (#1213): `tile(picture(handle))` given by a function
/// written `-> impl Widget<Message> + 'a`, and by one written `->
/// Option<impl Widget<Message>>`, where only the output's defaulted
/// renderer fixes the picture's handle. The output is `cargo run`'s.
#[test]
fn a_handle_only_an_opaque_outputs_renderer_fixes_runs() {
    let (rawr, cargo) = both_printed("floated.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 <picture Handle { name: \"sun\" }@0> none [Increment]")
            && rawr.contains(
                "2 view pad 0 <picture Handle { name: \"sun\" }@1> <picture Handle { name: \"sun\" }@0>"
            ),
        "{rawr}"
    );
}

/// iced's checkbox: `application(State::default, ..)` gives an opaque
/// `impl Program` that `fonts([..])` and `run()` take, `on_toggle_maybe`
/// takes an `Option` of a variant's constructor, and `style` takes a crate
/// function of two inputs. A press toggles; the second toggle only takes
/// presses once the first is checked. The output is `cargo run`'s.
#[test]
fn a_checkbox_with_an_optional_callable_and_a_crate_style_runs() {
    let (rawr, cargo) = both_printed("checkbox.rs", "Styled,Default,Styled");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("2 message DefaultToggled(true)")
            && rawr.contains("3 message StyledToggled(true)")
            && rawr.contains("last view pad 0 <x Default:0> <x Styled:1>"),
        "{rawr}"
    );
}

/// iced's slider: `logo(..)` gives an opaque `impl Widget` that `column!`
/// boxes through `Widget::_boxed`, and `default(50)` takes the literal as
/// the slider's `u8`. `caption(self.value)` calls the function where a
/// macro has the same name, as iced's `text(self.value)` does, and its
/// type's only name is an alias that passes its parameters on. The output
/// is `cargo run`'s.
#[test]
fn a_slider_beside_an_opaque_widget_runs() {
    let (rawr, cargo) = both_printed("slider.rs", "slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 1..=100@50/Some(50) \"50\" logo50@16")
            && rawr.contains("1 message SliderChanged(100)")
            && rawr.contains("last view pad 0 1..=100@100/Some(50) \"100\" logo100@16"),
        "{rawr}"
    );
}

/// #886: `badge(..)` gives an opaque `impl Framed<Message, Theme,
/// Renderer>` that nothing at the call fixes, and `opaque(slider(..))` one
/// whose theme and renderer it doesn't fix. `.map(..)` fixes the message,
/// and `column!`'s boxing of the `Map` fixes the theme and renderer through
/// `Map`'s impl, whose where-clause asks the opaque type for `Widget`, a
/// supertrait of `Framed`. The call that made the value takes the types
/// that later use fixes, held in a local or not, as rustc infers them. Each
/// opaque widget's boxed element stays in the view's region, so a column of
/// them alone is the view's widget. The output is `cargo run`'s.
#[test]
fn an_opaque_widget_takes_the_types_a_later_use_fixes() {
    let (rawr, cargo) = both_printed("deferred.rs", "slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "1 view pad 0 opaque 1..=100@50/None map badge50@16 map badge50@16 badge50@16"
        ) && rawr.contains(
            "last view pad 0 opaque 1..=100@100/None map badge100@16 map badge100@16 badge100@16"
        ),
        "{rawr}"
    );
}

/// iced's ferris (#887): `f32::from(self.angle)` and `angle.into()` call
/// the crate's `impl From<Turn> for f32`, its impl of a std trait for a std
/// type. The output is `cargo run`'s.
#[test]
fn a_crates_impl_of_a_std_trait_for_a_std_type_is_callable() {
    let (rawr, cargo) = both_printed("degrees.rs", "slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 Turn(0.0)..=Turn(1.0)@Turn(0.25)/None \"90\" \"45\" \"0\"")
            && rawr.contains(
                "last view pad 0 Turn(0.0)..=Turn(1.0)@Turn(1.0)/None \"360\" \"180\" \"360\""
            ),
        "{rawr}"
    );
}

/// iced's ferris: `f32::from(self.rotation.degrees())` converts a method's
/// output through the crate's `impl From<Turn> for f32`, as the field form
/// does, and so does `.into()` of a method's output. The output is `cargo
/// run`'s.
#[test]
fn a_crates_from_impl_converts_a_methods_output() {
    let (rawr, cargo) = both_printed("spun.rs", "slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 Turn(0.0)..=Turn(1.0)@Turn(0.25)/None \"Rotation: 90\" \"45\"")
            && rawr.contains(
                "last view pad 0 Turn(0.0)..=Turn(1.0)@Turn(1.0)/None \"Rotation: 360\" \"180\""
            ),
        "{rawr}"
    );
}

/// An array of Elements widens to iced's slice of them only at a crate
/// call's `impl IntoIterator<Item = Element>`: a `let` that annotates a
/// `Vec` of them is rustc's E0308 (#737).
#[test]
fn an_array_of_elements_is_no_vec_outside_a_crate_call() {
    let stderr = rejected_as_cargo("children_vec.rs", "E0308");
    assert!(
        stderr.contains("mismatched types") && stderr.contains("main.rs:14:47"),
        "{stderr}"
    );
}

/// A crate trait's own `into` out of scope leaves `gauge.into()` the
/// `Into::into` of the crate's `From<Gauge>` impls, which the target picks
/// (D741). The output is `cargo run`'s.
#[test]
#[ignore = "blocked: the Application path can't yet prove that only `Into::into` is in scope and leave its instance to the target (`gauge.into()` beside an unimported crate trait's `into`)"]
fn a_crate_traits_own_into_out_of_scope_leaves_into_to_the_target() {
    let (rawr, cargo) = both_printed("gauged.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("150 15"), "{rawr}");
}

/// A crate trait's own `into` in scope beside `Into::into` is rustc's
/// E0034: the target never chooses between two traits' methods (D741).
#[test]
fn a_crate_traits_own_into_in_scope_is_ambiguous_with_into() {
    let stderr = rejected_as_cargo("gauged_halved.rs", "E0034");
    assert!(
        stderr.contains("multiple applicable items in scope"),
        "{stderr}"
    );
}

/// `let y = turn.into(); y * 2.0` fixes only that `y` is a float, and the
/// crate converts a `Turn` to `f32` and to `f64`: rustc's E0284 at `y`,
/// whose `*` its next solver blames, never the first impl that fits
/// (D741).
#[test]
fn a_target_known_only_as_a_float_is_ambiguous_between_from_impls() {
    let stderr = rejected_as_cargo("turned_open.rs", "E0284");
    assert!(
        stderr.contains("type annotations needed") && stderr.contains("main.rs:10:9"),
        "{stderr}"
    );
}

/// `let _unused = turn.into();` with nothing fixing the target is rustc's
/// E0282 (D741): its next solver never blames the `From` bound core's
/// blanket `Into` reaches.
#[test]
fn a_target_no_use_fixes_is_ambiguous_between_from_impls() {
    let stderr = rejected_as_cargo("turned_unfixed.rs", "E0282");
    assert!(
        stderr.contains("type annotations needed") && stderr.contains("main.rs:9:9"),
        "{stderr}"
    );
}

/// iced's styling: `primary as fn(&Theme, _) -> _` casts a crate function
/// to a `fn` pointer whose parts inference fills, and the array's next
/// crate function coerces to that pointer, so the types agree with
/// rustc's and `rawr-import check` passes.
#[test]
fn crate_functions_cast_to_an_inferred_fn_pointer_share_an_array() {
    passes_check("styles.rs");
}

/// iced's styling, run: each toggle takes its style from the array. The
/// output is `cargo run`'s.
#[test]
fn crate_functions_in_a_fn_pointer_array_style_their_toggles() {
    let (rawr, cargo) = both_printed("styles.rs", "Primary");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 pad 0 <Primary:1> <Secondary:3>")
            && rawr.contains("last view pad 0 pad 0 <x Primary:1> <x Secondary:3>"),
        "{rawr}"
    );
}

/// iced's table and toast (#2003): an `if`, an `else if` and a `match` that
/// pick one of a crate's functions each style their toggle with the
/// function their branch picked, and two toggles given one function each
/// keep their own. The output is `cargo run`'s.
#[test]
fn a_branch_picking_crate_functions_styles_with_the_one_it_picked() {
    let (rawr, cargo) = both_printed("branched.rs", "If,If");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("<If:3> <Match:1> <Else:1> <Primary:2> <Secondary:4>")
            && rawr.contains("<x If:1> <x Match:3> <x Else:3> <x Primary:2> <x Secondary:4>")
            && rawr.ends_with("<If:3> <Match:1> <Else:1> <Primary:2> <Secondary:4>"),
        "{rawr}"
    );
}

/// iced's vectorial_text: a closure's parameter that only a slider's
/// `RangeInclusive<T>` types takes `T` from the closure's `fn(f32) -> _`,
/// so the call's `2.0..=80.0` is a range of `f32`, as rustc infers it, and
/// `rawr-import check` passes.
#[test]
fn a_closures_range_parameter_takes_its_element_from_the_other_arguments() {
    passes_check("labeled.rs");
}

/// iced's vectorial_text, run: the closure passes its `fn(f32) -> _`
/// parameter on to the slider. The output is `cargo run`'s.
#[test]
fn a_closure_passes_its_range_and_fn_pointer_to_a_slider() {
    let (rawr, cargo) = both_printed("labeled.rs", "slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 pad 0 \"Size\" 2.0..=80.0@40.0/None")
            && rawr.contains("1 message SizeChanged(80.0)"),
        "{rawr}"
    );
}

/// iced's gradient: `slider(Radians::RANGE, ..)` reads an associated
/// constant whose type is std's `RangeInclusive` of the crate's own type,
/// and the slider takes it at that type. The output is `cargo run`'s.
#[test]
fn a_range_of_a_crate_type_from_an_associated_constant_crosses() {
    let (rawr, cargo) = both_printed("turned.rs", "slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 Turn(0.0)..=Turn(1.0)@Turn(0.25)/None")
            && rawr.contains("1 message Turned(Turn(1.0))")
            && rawr.contains("last view pad 0 Turn(0.0)..=Turn(1.0)@Turn(1.0)/None"),
        "{rawr}"
    );
}

/// iced's qr_code, solar_system and screenshot: `column!` boxes an
/// `Option` of a slider or of a caption through the crate's impl of its
/// widget trait for `Option<T>`, a std type, as it boxes the crate's own
/// widgets. The output is `cargo run`'s.
#[test]
fn an_option_of_a_widget_boxes_through_the_crates_impl_for_option() {
    let (rawr, cargo) = both_printed("optional.rs", "slide,slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 1..=100@50/None none none")
            && rawr.contains("last view pad 0 1..=100@100/None \"100\" 1..=100@100/None"),
        "{rawr}"
    );
}

/// iced's websocket and screenshot: `caption`, a generic crate function
/// whose name a macro and a module share, is passed as a value to
/// `Iterator::map` over `&String` and to `Option::map` over `u8`. The
/// closure's input fixes its `impl ToString`, and the view's widget fixes
/// its theme, as rustc infers them. The output is `cargo run`'s.
#[test]
fn a_generic_crate_function_named_as_a_value_maps_as_rustc_infers_it() {
    let (rawr, cargo) = both_printed("valued.rs", "slide,slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 1..=100@50/None pad 0 \"first\" \"second\" none")
            && rawr.ends_with("\"at 100\" \"at 100\" \"100\""),
        "{rawr}"
    );
}

/// iced's styling and delineate: crate constants that aren't scalars, a
/// struct (`Font::MONOSPACE`) and a `&'static [Self]` (`Theme::ALL`), are
/// read by their paths, and a macro's `$crate::Alias::new(..)` reaches the
/// associated function of a type whose only name is that alias. The output
/// is `cargo run`'s.
#[test]
fn constants_of_no_scalar_and_a_sole_alias_run() {
    let (rawr, cargo) = both_printed("styling.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("last view pad 0 \"2 looks\"/mono0 \"mono0\" \"0\"/plain0"),
        "{rawr}"
    );
}

#[test]
fn methods_of_a_generic_target_are_callable_through_its_opaque_alias() {
    let (rawr, cargo) = both_printed("alias.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "quad 10r2 rgb(1, 2, 3), quad 4r1 rgb(4, 5, 6) at 3");
}

/// `use ::parts as soft;` and `use ::parts::Point;` name the dependency
/// crate beside the program's own `parts`, as rustc resolves a leading
/// `::` to an extern crate, as iced's screenshot writes `use ::image as
/// img;` beside `iced::widget::image` (#1706). The output is `cargo run`'s.
#[test]
fn a_dependency_crate_renamed_through_a_leading_path_separator_runs() {
    let manifest = CROSSING.read("Cargo.toml").replace(
        "[dependencies]",
        "[dependencies]\nparts = { path = \"parts\" }",
    );
    let main = CROSSING.read("variants/renamed_crate.rs");
    let root = CROSSING.lease(&[("Cargo.toml", &manifest), ("src/main.rs", &main)]);
    let (rawr, cargo) = both_printed_in(&root, "", &[]);
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Handle { name: \"shot\" } Point { x: 1.0, y: 2.0 } true 5"
    );
}

/// A provided method reaches the script's `labels`, and what it pushes
/// onto the `&mut Vec<String>` native code lends it is in native code's
/// vector after the callback returns (#365). The output is `cargo run`'s.
#[test]
fn a_provided_method_reaches_a_script_impl_through_a_blanket_trait() {
    let (rawr, cargo) = both_printed("provided.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr.matches("script widget").count(), 5, "{rawr}");
    assert!(rawr.contains("last view pad 0 script widget"), "{rawr}");
}

/// A widget whose only name is an alias, the fixture's `Caption`, sits in
/// one `column!` beside another widget of the same shape (#339). The
/// output is `cargo run`'s.
#[test]
fn a_sole_alias_widget_sits_beside_a_widget_of_its_shape() {
    let (rawr, cargo) = both_printed("caption_beside.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("last view pad 0 \"0\"/mono0 'beside'@12 \"last\""),
        "{rawr}"
    );
}

/// A crate struct's `String` field is read in place, as Rust reads it:
/// `format!`, a method, `&` and `==` leave the struct whole, and a
/// by-value use moves only that field. The output is `cargo run`'s.
#[test]
fn a_crate_structs_string_field_is_read_in_place() {
    let (rawr, cargo) = both_printed("caption.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[quartz] Pixels(16.0) 6 quartz true\nquartz Pixels(16.0) quartz"
    );
}

/// A `&self` method's `&[T]`, as iced's `combo_box::State::options`, is
/// lent in place for as long as the receiver's borrow lasts (#687), for `T`
/// a `String` and a crate struct: `.len()`, indexing, a `for` loop and
/// `.iter().position(..)` read the native elements, and the struct's clone
/// counter shows none was copied. The output is `cargo run`'s.
#[test]
fn a_slice_a_method_lends_from_its_receiver_is_read_in_place() {
    let (rawr, cargo) = both_printed("options.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.ends_with("heavy at Some(1), 0 clones"), "{rawr}");
    // The vectors move their families into `Choices::new`, as Rust moves
    // them (#698).
    assert!(rawr.contains("0 clones making the choices"), "{rawr}");
    assert!(
        rawr.contains("1 options, 0 clones moving a local"),
        "{rawr}"
    );
}

/// A crate call's `&mut String` and `&mut Vec<u8>` are the program's own,
/// lent in place (#716): the room `reserve` makes is still there at the
/// next call, as rustc's borrow keeps the one allocation, and the program
/// reads and changes what the calls wrote between them. A trait the crate
/// implements for `&str` of any lifetime takes the program's strings at the
/// call's lifetime (#717). The output is `cargo run`'s.
#[test]
fn mutable_buffers_are_lent_in_place() {
    let (rawr, cargo) = both_printed("buffers.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("room still kept true"), "{rawr}");
    assert!(rawr.contains("[1] 1, room kept true"), "{rawr}");
    assert!(rawr.contains("[Basalt] is 6 wide"), "{rawr}");
}

/// The `&mut Pixel` a crate method returns, inherent or of a trait as
/// image's `GenericImage::get_pixel_mut`, is a place (#1318): `.0 = [..]`,
/// `*p = Pixel(..)`, `.0[3] += 1`, the same through a local that keeps it,
/// and the reference lent on to another crate call write the crate's own
/// pixel, and the crate reads them back. The method is called once per
/// statement or binding, as rustc holds the reference it gives (#1325):
/// the crate counts 13 calls, as under `cargo run`. So is an `Option<&mut
/// Pixel>` a getter gives, as pane_grid's `state.get_mut(pane)`, tested and
/// written through one call (#1334), and the `&mut` and `Option<&mut>` of
/// a strip a scope frame's region holds, as quick-xml's
/// `reader.config_mut()` (#1333): the strip counts 4 calls. The output is
/// `cargo run`'s. The reference pins the buffer while it lives: reading
/// the buffer before its last use is rustc's E0502.
#[test]
fn a_mutable_reference_a_crate_method_returns_is_a_place() {
    let (rawr, cargo) = both_printed("painted.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.starts_with("Pixel([5, 6, 7, 9])"), "{rawr}");
    assert!(
        rawr.contains(
            "strip [Pixel([2, 0, 0, 0]), Pixel([0, 5, 6, 0]), Pixel([0, 0, 0, 21])] lent 4"
        ),
        "{rawr}"
    );
    assert!(rawr.ends_with("lent 13 times"), "{rawr}");
    let stderr = rejected_as_cargo("painted_pinned.rs", "E0502");
    assert!(stderr.contains("main.rs:7:"), "{stderr}");
}

/// A `&mut` a crate method returns, held by a local not declared `mut`,
/// passed on as a function's first `&mut` argument beside another `&mut`,
/// as iced's scrollable `on_scroll(scroll).perform(state, .., shell)` of
/// `let state = tree.state.downcast_mut::<State>();` is: the place is
/// reached through the reference, as rustc reborrows it, never refused as
/// E0596. The output is `cargo run`'s.
#[test]
fn a_returned_mut_reference_is_lent_beside_another_mut_argument() {
    let (rawr, cargo) = both_printed("painted_lent.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[\"painted\", \"touched\"] Pixel([3, 4, 1, 0]) lent 1"
    );
}

/// A pattern over a `&mut` a crate method returns binds its parts `ref
/// mut`, and a write through one reaches the crate's value, as iced's
/// scrollable `*cursor -= ..` of `let InputMethod::Enabled { cursor, .. } =
/// shell.input_method_mut()` in a let chain does: never E0384. The output
/// is `cargo run`'s (`events::pixels::Pen`).
#[test]
fn a_pattern_over_a_returned_mut_reference_binds_its_parts_mutably() {
    let (rawr, cargo) = both_printed("painted_matched.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "101\nDown { at: 7, width: 3 }");
}

/// ferris's `*self.rotation.radians_mut() = self.rotation.radians() + ..`
/// (#1945): an assignment's value reads the crate value before the method
/// lends the place it writes, as rustc evaluates it. The output is `cargo
/// run`'s.
#[test]
fn an_assignment_reads_its_value_before_a_crate_method_lends_its_place() {
    let (rawr, cargo) = both_printed("wheeled.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "[Pixel([5, 0, 0, 0]), Pixel([10, 0, 0, 0])]");
}

#[test]
fn generic_struct_fields_and_a_borrowed_field_store_match_rust() {
    let (rawr, cargo) = both_printed("fields.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Shrink/Shrink\n13\n7\n7\n7\n13x14");
}

/// iced_core's `layout::positioned`: `let child = &mut node.children[0]`
/// of a node native code lent `&mut` lives past `node.size = ..`, and
/// `child.translation = ..` comes after, as rustc allows, since each
/// borrows its own field (D1161). The output is `cargo run`'s.
#[test]
fn a_child_borrowed_from_a_lent_node_lives_past_a_store_into_another_field() {
    let (rawr, cargo) = both_printed("positioned.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "3x4 child 2x3 at 5");
}

/// iced's tooltip: a derived `Default` builds a field of a crate enum by the
/// crate's own `Default`, a `match` reads it, and a box of a string hint
/// takes a crate function `fn(&Theme) -> Style` as its style. The output
/// is `cargo run`'s.
#[test]
fn a_tooltip_with_a_crate_default_field_and_a_crate_style_runs() {
    let (rawr, cargo) = both_printed("tooltip.rs", "Delay,Delay");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 [Top:9] <Delay:0>")
            && rawr.contains("2 view pad 0 [Bottom:9] <x Delay:0>")
            && rawr.contains("last view pad 0 [Top:9] <Delay:0>"),
        "{rawr}"
    );
}

/// iced's `text!`: a macro's `$crate::Alias::new(format!(..))`, where the
/// alias passes its parameters on to a type, reaches the type's associated
/// function, as a `text` function of the same name sits beside it, and a
/// lazy iterator fills a column's `impl IntoIterator`, over a range as
/// iced's text example's `column(sizes.map(..))` and over the state as its
/// events example's `column(self.last.iter().map(..))`. The text is
/// invariant in its lifetime, as iced's is, so each is made in the view's
/// region and none at `'static`. The output is `cargo run`'s.
#[test]
fn a_macro_reaches_an_associated_function_through_an_alias() {
    let (rawr, cargo) = both_printed("text.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "1 view pad 20 [Increment] count 0 of 3@50 pad 0 0+1@16 0+2@16 pad 0 [Decrement]"
        ) && rawr.contains(
            "last view pad 20 [Increment] count 2 of 3@50 pad 0 2+1@16 2+2@16 \
             pad 0 Increment@40 Increment@40 Increment@40 Decrement@40 [Decrement]"
        ),
        "{rawr}"
    );
}

/// iced's events and url_handler: the opaque `impl Program` that
/// `application(..)` gives takes a script function as its subscription,
/// which borrows the program's state as `&P::State` and gives a
/// `Subscription<P::Message>`, both read through the opaque program's
/// bounds. The call gives another opaque program, whose `fonts` and `run`
/// are compiled where it was made, and the crate calls the subscription
/// back with the booted state. As url_handler's `text(url)` does, the view
/// gives a widget that borrows a string of the state through an `impl
/// IntoLabel<'a>` its output keeps. The output is `cargo run`'s.
#[test]
fn an_opaque_program_takes_a_subscription_of_its_state() {
    let (rawr, cargo) = both_printed("subscription.rs", "Listen");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("heard Ticked(3)")
            && rawr.contains("1 view pad 0 <Listen:0> 'tick 3 of 6'@48")
            && rawr.contains("1 message Toggled(true)")
            && rawr.contains("last view pad 0 <x Listen:0> 'tick 3 of 6'@48"),
        "{rawr}"
    );
}

/// iced's builder chain read through a program's own generic function:
/// `P::Message` of the opaque program `application(..)` gives, and of the
/// one `.subscription(..)` and `.theme(..)` give after it, is each opaque
/// type's `Message = Message` binding, as rustc normalises the projection.
/// The output is `cargo run`'s.
#[test]
fn a_projection_of_an_opaque_program_is_its_binding() {
    let (rawr, cargo) = both_printed("echoed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "booted Toggled(true)\nchained Ticked(2)");
}

/// iced's pane_grid (#1234): a closure the crate calls on another thread
/// gives `Some` of a program message holding crate values, which move with
/// it to the program's thread, as `Some` or `None` is read at once. The
/// output is `cargo run`'s.
#[test]
fn a_message_a_closure_gives_on_another_thread_keeps_its_crate_values() {
    let (rawr, cargo) = both_printed("hotkeys.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("heard SplitFocused(Vertical)\nsplit Vertical true")
            && rawr.contains(
                "heard Both([Horizontal, Vertical])\nsplits [Vertical, Horizontal, Vertical]"
            ),
        "{rawr}"
    );
}

/// iced's todos (#1050): `Application::presets` takes `impl
/// IntoIterator<Item = Preset<P::State, P::Message>>`, whose item names the
/// opaque program's own state and message, read through the opaque
/// program's bounds as rustc reads them. A program function gives the
/// presets, and the crate boots each one and shows its view. The output is
/// `cargo run`'s.
#[test]
fn an_opaque_program_takes_presets_of_its_own_state() {
    let (rawr, cargo) = both_printed("presets.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("preset Empty view pad 0 'Nothing to do'@16")
            && rawr.contains("preset Carl Sagan view pad 0 'Create the universe'@16"),
        "{rawr}"
    );
}

/// iced's game_of_life, arc and delineate: `Application::theme` takes `impl
/// ThemeFn<State, Theme>`, which the crate implements for its `Theme` and
/// for every `Fn(&State)` whose output turns into an `Option<Theme>`. The
/// theme itself fills it by the first impl, and a script function of the
/// state by the second. Both outputs are `cargo run`'s.
#[test]
fn a_parameter_of_a_trait_over_fn_takes_any_type_that_implements_it() {
    let (rawr, cargo) = both_printed("theme.rs", "Dark,Dark");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 theme Dark") && rawr.contains("2 theme Dark"),
        "{rawr}"
    );
    let (rawr, cargo) = both_printed("themed.rs", "Dark,Dark");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 theme Light") && rawr.contains("2 theme Dark"),
        "{rawr}"
    );
}

/// iced's `.theme(|state| ..)`, `.subscription(|state| ..)` and
/// `.scale_factor(|_: &State| 2.0)`, and an update closure: closures whose
/// inputs borrow the program's own state, `&State` and `&mut State`, cross
/// as the state's methods do. The update
/// changes the state in place, and the theme and subscription read it.
/// The output is `cargo run`'s.
#[test]
fn closures_that_borrow_the_programs_state_cross_as_its_methods_do() {
    let (rawr, cargo) = both_printed("closures.rs", "Dark,Dark");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("update Ticked(2) after 1")
            && rawr.contains("1 theme Light")
            && rawr.contains("update Toggled(true) after 3")
            && rawr.contains("2 theme Dark")
            && rawr.contains("2 scale 2"),
        "{rawr}"
    );
}

/// iced's `.subscription(|state| ..)` and `.scale_factor(|_| 2.0)` with no
/// annotations. Each closure's input is `&P::State` of the opaque program
/// that `application(..)` returns, and the opaque type's `State = Inferred`
/// binding fills it in, as rustc reads it. The output is `cargo run`'s.
#[test]
fn an_unannotated_closure_takes_its_input_from_the_opaque_programs_state() {
    let (rawr, cargo) = both_printed("inferred.rs", "Dark,Dark");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("update Ticked(2) after 1")
            && rawr.contains("1 theme Light")
            && rawr.contains("2 theme Dark")
            && rawr.contains("2 scale 2"),
        "{rawr}"
    );
}

/// iced's stopwatch: the crate's `time` re-exports std's `Duration` and
/// `Instant`, and the script imports them through it and writes
/// `time::Duration` through the module. `time::every(milliseconds(10))`
/// takes and gives std's types, and a variant's constructor maps each
/// tick's `Instant`, which shows as Rust's `{:?}` shows it. The output is
/// `cargo run`'s, apart from the instants' values, which differ between
/// runs.
#[test]
fn std_types_a_crate_re_exports_cross_by_value() {
    let (rawr, cargo) = both_printed("time.rs", "Stop");
    assert_eq!(instants(&rawr), instants(&cargo));
    let tick = "heard Tick(Instant { .. })";
    assert_eq!(
        instants(&rawr),
        format!(
            "title crossing::Stopwatch\nfonts 0\n{tick}\n{tick}\n{tick}\n\
             1 view pad 0 <x Stop:0> '20 ms in 3 ticks'@16\n1 message Toggle(false)\n\
             last view pad 0 <Stop:0> '20 ms in 3 ticks'@16"
        )
    );
}

/// `text` with each `Instant { tv_sec: 7, tv_nsec: 8 }` shown without its
/// values, which differ between runs.
fn instants(text: &str) -> String {
    text.lines()
        .map(|line| match (line.find("Instant { "), line.rfind(" })")) {
            (Some(start), Some(end)) if start < end => {
                format!("{}Instant {{ .. }}{}", &line[..start], &line[end + 2..])
            }
            _ => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// iced's solar_system (#979): `timed(..)` gives an opaque program whose
/// message is the tuple `(Message, Instant)`, and `.theme(..)` gives
/// another that reads it from the first as `P::Message`. The output is
/// `cargo run`'s, apart from the instants' values.
#[test]
fn an_opaque_program_whose_message_is_a_tuple_takes_a_theme() {
    let (rawr, cargo) = both_printed("timed.rs", "Dark,Dark");
    assert_eq!(instants(&rawr), instants(&cargo));
    assert!(
        instants(&rawr).contains(
            "1 theme Light\n1 message (Toggled(true), Instant { .. })\n2 view pad 0 <x Dark:0>\n2 theme Dark"
        ),
        "{rawr}"
    );
}

/// iced's markdown stream (#2023): the view lends a crate method's slice
/// of the state's field to a crate call whose opaque widget keeps it
/// (`ViewedSlice::Held`), with a gallery that lines it, and each later
/// update grows the field through `&mut` inside `match &mut self.mode`.
/// The widget is gone before the update runs, so nothing borrows the field
/// any longer: the shared receiver is held in the view's pins, which the
/// update lets go, not for the runner's life. The output is `cargo run`'s,
/// apart from the instants' values.
#[test]
fn a_field_a_view_s_widget_kept_a_lent_slice_of_is_borrowed_mutably_by_the_next_update() {
    let (rawr, cargo) = both_printed("streamed.rs", "Stream,Next,Next,Next,Next,Next,Next");
    assert_eq!(instants(&rawr), instants(&cargo));
    assert!(
        instants(&rawr).ends_with(
            "6 view pad 0 <x Stream:0> [Next] p o s t lined #p #o #s #t framed\n6 message (Next, Instant { .. })\n7 view pad 0 <Stream:0> [Next] p o s t lined #p #o #s #t framed\n7 message (Next, Instant { .. })\nlast view pad 0 <Stream:0> [Next] p o s t lined #p #o #s #t framed"
        ),
        "{rawr}"
    );
}

/// iced's clock (#981): native code calls the subscription's closure,
/// `|_| Message::Tick(Stamp::now())`, and the boot task's function on
/// another thread, and each reads the crate's clock into the message. The
/// message is made where it is delivered, where the owner's arena holds
/// the crate value. The output is `cargo run`'s.
#[test]
fn a_closure_native_code_calls_on_another_thread_makes_a_crate_value() {
    let (rawr, cargo) = both_printed("clock.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("boot message Tick(Stamp(2))\nheard Tick(Stamp(3))")
            && rawr.ends_with("last view pad 0 '4 ticks at 5'@16"),
        "{rawr}"
    );
}

/// iced's exit and events: `latest().and_then(..)` takes a script closure,
/// or the generic crate function `close` as `and_then(window::close)` does,
/// on a `Task<Option<u32>>`. The crate overloads `and_then` by the task's
/// type argument across `impl<T> Task<Option<T>>` and `impl<T, E>
/// Task<Result<T, E>>`, and the receiver's type picks the first, so
/// `close` is `close::<Message>`. The crate delivers the message a task
/// gives. The output is `cargo run`'s.
#[test]
fn a_method_of_an_impl_over_an_option_of_its_parameter_runs() {
    let (rawr, cargo) = both_printed("exit.rs", "Exit,Exit");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 message Confirm(true)")
            && rawr.contains("task message Closed(7)")
            && rawr.contains("2 message Confirm(false)\nclose 7")
            && rawr.contains("last view pad 0 <Exit:0> \"7\""),
        "{rawr}"
    );
}

/// iced's exit, toast, game_of_life and modal: an array literal passed to
/// `padding(impl Into<Padding>)` is the `[u16; 2]` or `[f32; 2]` of the
/// `From` impl its elements fit, a range of floats fills a slider's
/// `RangeInclusive<T>` at the `f64` or `f32` its value gives `T`, and
/// `Some(color.into())` where a field takes `Option<Background>` converts
/// through `Background`'s `From<Color>`, which the program never names.
/// iced's todos: `Id::from` has a `From<&'static str>` and a `From<String>`
/// impl, both Rawr's string, and the argument's type picks one (T580).
/// The output is `cargo run`'s.
#[test]
fn arrays_float_ranges_and_into_cross_as_rustc_converts_them() {
    let (rawr, cargo) = both_printed("conversions.rs", "pair,slide");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("[pair 10x20 None/0] [one 4x4 None/0] [floats 1.5x2.5 None/0]")
            && rawr.contains("[static-literal 0x0 None/0] [owned-task-1 0x0 None/0]")
            && rawr.contains("2 message Timeout(30.0)")
            && rawr.contains("1.0..=30.0@30.0/None 0.0..=1.0@0.5/None")
            && rawr.contains("[dim 0x0 Some(Color(Color { r: 9, g: 0, b: 0 }))/0]"),
        "{rawr}"
    );
}

/// iced's clock, game_of_life and the_matrix: a number's `.into()` where a
/// crate struct's field takes a `Pixels` goes through the `From` impl that
/// takes it, and a literal's type is the one that impl fixes: `14.0` an
/// `f32`, `20` a `u32` (#426). The output is `cargo run`'s.
#[test]
fn a_numbers_into_reaches_a_crate_fields_from_as_rustc_infers_it() {
    let (rawr, cargo) = both_printed("pixels.rs", "grow");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("content: \"computed\", size: Pixels(11.0)")
            && rawr.contains("content: \"literal\", size: Pixels(14.0)")
            && rawr.contains("content: \"integer\", size: Pixels(20.5)")
            && rawr.contains("content: \"constant\", size: Pixels(10.0)"),
        "{rawr}"
    );
}

/// iced's layout: `fn square(size: impl Into<Length> + Copy) -> impl
/// Widget<Message>` passes its parameter of two bounds to a crate's
/// methods that take `impl Into<Length>`, and is compiled per instantiation
/// (D629) though its output is opaque. An `f32`, a `u32` and the crate's
/// own type fill it through the crate's `From` impls, and the literal `50`
/// is the `u32` of the one impl of its kind, as rustc selects it. A crate
/// function taking `impl Into<Pixels> + Copy` takes the same (#912). The
/// output is `cargo run`'s.
#[test]
fn a_parameter_of_two_bounds_takes_what_a_crates_from_impls_convert() {
    let (rawr, cargo) = both_printed("squared.rs", "grow");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "last view pad 0 [grow 0x0 None/0] [program 15x15] [pixels 3x3] \
             [integer 7.5x7.5] [literal 50.5x50.5] [crate 30x30] \
             [crate-integer 4.5x4.5] [crate-literal 4.5x4.5]"
        ),
        "{rawr}"
    );
}

/// iced's table: `table(columns, &self.events)` takes a borrowed `Vec` as
/// rows of `impl IntoIterator<Item = T>`, whose items are the `&Event` the
/// columns' `|event: &Event|` closures take, so `T: Clone` holds of a
/// script type that isn't `Clone`. The script's `Event` is also a name the
/// runner's own code used. The output is `cargo run`'s.
#[test]
fn a_borrowed_vec_fills_rows_a_crate_takes_by_into_iterator() {
    let (rawr, cargo) = both_printed("table.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("last view pad 0 \"Events\" |Name|Time|Talk|45 min|Workshop|120 min|"),
        "{rawr}"
    );
}

/// iced's table again, with the table alone in the view's `column!`: a
/// widget with no lifetime, made from what the view borrows, is the view's
/// value without anything else that borrows (#352). The output is `cargo
/// run`'s.
#[test]
fn a_view_of_only_a_lifetime_free_widget_runs() {
    let (rawr, cargo) = both_printed("table_alone.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("last view pad 0 |Name|Time|Talk|45 min|Workshop|120 min|"),
        "{rawr}"
    );
}

/// iced's table and arc: rows of script values whose fields hold std's
/// `Duration` and `Instant` cross to the crate, which checks each as Rust's
/// own type. The output is `cargo run`'s.
#[test]
fn script_rows_holding_std_time_values_cross() {
    let (rawr, cargo) = both_printed("table_timed.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("|Name|Time|Talk|45 min true|Workshop|120 min true|"),
        "{rawr}"
    );
}

/// iced's bezier_tool: the view is a container, invariant in its lifetime,
/// of a hover whose base has no lifetime and whose top is `None` at first,
/// so nothing the view passes the hover borrows. It is made at the view's
/// lifetime all the same (#352). The output is `cargo run`'s.
#[test]
fn a_view_whose_widgets_borrow_nothing_is_made_at_the_views_lifetime() {
    let (rawr, cargo) = both_printed("hovered.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view container 20 hover rule 0 none")
            && rawr.contains("4 message Decrement"),
        "{rawr}"
    );
}

/// iced's sierpinski_triangle: the crate's `Point` shares its name with a
/// type of another crate the root reaches only through a signature, as
/// iced's does tiny_skia's. Its fields, its pattern and its literal are the
/// crate's own type's (#954). The output is `cargo run`'s.
#[test]
fn a_crate_type_whose_name_another_crates_type_shares_crosses() {
    let (rawr, cargo) = both_printed("pointed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "1.5 2 1.5 2 1.5 2", "{rawr}");
}

/// iced's gradient and custom_quad: a crate macro makes a crate struct
/// through the crate's own path (`$crate::Color`), and the program reads
/// its fields, destructures it and builds one from it at its public path:
/// one type at two paths (#953). The output is `cargo run`'s.
#[test]
fn a_crate_value_a_macro_made_crosses_at_its_public_path() {
    let (rawr, cargo) = both_printed("colored.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "red 1 of 1 2 3\nlighter rgb(9, 2, 3)", "{rawr}");
}

/// iced's solar_system: a borrow of a crate value the program keeps fills
/// a crate function's `impl Into<Handle>` and `impl Into<Image>`, through
/// the crate's `From<&Handle>` impls, as `canvas::Image::new(&self.earth)`
/// does (#954). The output is `cargo run`'s.
#[test]
fn a_borrowed_crate_value_fills_an_impl_into_parameter() {
    let (rawr, cargo) = both_printed("imaged.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr, "sun turned 0\nearth turned 2.5\nsun turned 0\ntrue",
        "{rawr}"
    );
}

/// iced's canvas aliases: `canvas::Cache` passes its parameter on to a
/// type of another crate that no path of the root reaches, and defaults it
/// to the root's `Renderer` alias. A derived `Default` builds a field of it,
/// and its associated functions and methods run. `canvas::Geometry` names
/// an associated type of that renderer, at its default a type of its own,
/// which `Cache::sketch` gives as `R::Geometry` (T318), and `Note<'a>`
/// passes a lifetime and a defaulted theme on, as iced's `widget::Text`
/// does. `Option::map` takes a crate function and a crate method named as
/// values (T327). `Cache::new()` with no annotation is the `Cache` a later
/// use fixes, as the_matrix's `resize_with` fills a `Vec<canvas::Cache>`
/// (T413). `Path::new(|p| ..)`, re-exported from that crate, takes a
/// one-shot closure the crate lends a `&mut Builder`, as bezier_tool's does
/// (#477). `Frame::with_save(&mut self, f: impl FnOnce(&mut Frame) -> R)`
/// lends its own receiver to the closure and gives back its output, as
/// iced's clock calls it (#586). `Geometry<Renderer>`, written with the
/// alias's defaulted argument as sandpiles writes it, is the same type
/// (#317). The output is `cargo run`'s.
#[test]
fn aliases_that_default_to_an_alias_or_name_an_associated_type_cross() {
    let (rawr, cargo) = both_printed("canvas.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "sketch circle,line\ncleared []\nboard frame\nprimary arc\nprimary hand\n\
         primary dial\nprimary face\nboard frame,dial\n\
         primary sand\nprimary pile\nprimary grain\ngrouped group\nfresh fresh 3\n\
         Some(7) captured true\nnote 3\npath 1,2\n\
         frame face@0,hour@1,second@2,rim@0 hands 2"
    );
}

/// iced's solar_system (#595): `canvas::LineDash { segments: &[3.0, 6.0],
/// offset: 0 }`, a struct of public fields re-exported from another crate,
/// one of them a slice that borrows for the struct's lifetime, built inside
/// a `Stroke { .., ..Stroke::default() }` and read back. The output is
/// `cargo run`'s.
#[test]
fn a_struct_literal_fills_a_field_that_borrows_a_slice() {
    let (rawr, cargo) = both_printed("dashed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "stroke 2 dash [3.0, 6.0]+1\n[0.5] 0\nstroke 1 dash []+0"
    );
}

/// iced's color_palette (#594): `Hsl::from_color(rgb)` and
/// `Rgb::from_color(hsl)` are palette's blanket `impl<T, U> FromColor<T>
/// for U where U: FromColorUnclamped<T> + Clamp`, applied to each type
/// through each of its `FromColorUnclamped` impls, and the argument picks
/// one, as rustc does. The output is `cargo run`'s.
#[test]
fn an_associated_function_of_a_blanket_impl_runs_on_each_type_it_applies_to() {
    let (rawr, cargo) = both_printed("palette.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "hsl 220 1 0.625\nrgb 0.5000001 0.25 1\nhsl 0 1 0.5");
}

/// `Rgb { red: 1.0, ..Rgb::default() }` with nothing that fixes the
/// color's standard is rustc's E0282 at the `let` (#611): palette's derived
/// `Default` bounds the standard, which rustc's next solver never blames.
#[test]
fn a_struct_update_from_an_unfixed_default_is_ambiguous() {
    let stderr = rejected_as_cargo("palette_untyped.rs", "E0282");
    assert!(
        stderr.contains("type annotations needed") && stderr.contains("main.rs:9:9"),
        "{stderr}"
    );
}

/// iced's color_palette (#628): `Rgb::from_color(lab)` goes through
/// palette's `impl<S> FromColorUnclamped<Lab<<S::Space as
/// RgbSpace>::WhitePoint, f32>> for Rgb<S, f32>`. The projection of a
/// projection is a synthetic parameter the call infers from `S`, as `Srgb`'s
/// `Space` is `Srgb`, whose `WhitePoint` is `D65`, as rustc normalizes it.
/// The output is `cargo run`'s.
#[test]
fn an_impl_whose_input_projects_through_a_projection_converts() {
    let (rawr, cargo) = both_printed("lab.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "rgb 0.6 0.35 0.7\nrgb 0.84999996 0.99999994 0.75");
}

/// iced's color_palette (#617): `Rgb { red, ..Rgb::default() }` reads
/// green and blue from a default whose component type `red` and the return
/// type fix, and `Hsl { lightness, ..hsl }` in a loop copies the other
/// fields out of `hsl` each time. Each field is read as a copy because its
/// type is `Copy` once the body fixes it, as rustc decides it. The output
/// is `cargo run`'s.
#[test]
fn a_struct_update_of_a_generic_crate_struct_copies_its_fields() {
    let (rawr, cargo) = both_printed("updated.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "rgb 0.5 0 0\nstep 1 0.5 0 0\nstep 2 1 0 0\nstep 3 1 0.5 0.5\nhsl 0 1 0.5"
    );
}

/// iced's color_palette (#607): `impl<C: Space + Copy> Picker<C>`'s `fn
/// view(&self, color: C) -> impl Widget<C>` names the impl's parameter in
/// a crate's trait, so it is compiled once per space it is used at, a
/// script type or a crate's. Each instance reads `C::RANGES`, `C::LABEL`
/// and `C::new` as that type's impl of the bound's trait gives them, as
/// rustc resolves them. The output is `cargo run`'s.
#[test]
fn an_associated_item_of_a_generic_parameters_bound_is_its_instances_types() {
    let (rawr, cargo) = both_printed("ranges.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("map pad 0 HSL 0..=360@16 [Increment] 1.0 1.0@16")
            && rawr.contains("4 message Lab(Hsl { hue: 25.0,")
            && rawr.ends_with("[0.75, 0.0, 0.0] [0.0, 0.0, 0.0] [25.0, 0.0, 0.0]@16"),
        "{rawr}"
    );
}

/// iced's geometry (#599): `fn view(..) -> impl Widget<Never>`, iced's
/// `Never` being std's `Infallible`, whose body nests containers around a
/// column. The type the body reveals names `Infallible` as the boxed
/// children's message, and the runner writes it and passes it to the
/// crate's generic items. The output is `cargo run`'s.
#[test]
fn a_view_that_sends_no_message_names_infallible_in_its_revealed_type() {
    let (rawr, cargo) = both_printed("never.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with(
            "last view pad 0 pad 0 pad 0 pad 20 rainbow@16 \
             'In this example we draw a custom widget Rainbow'"
        ),
        "{rawr}"
    );
}

/// iced's geometry (#608, #616): `SolidVertex2D { position, color }` fills
/// a field of an array type and one of a crate type whose own field is
/// private, which only the crate's `pack` makes, and `Mesh::Solid { .. }`
/// a variant's array field. The program is `run((), view)`: the update is
/// the crate's impl for `()`, and the view of `&()` gives widgets that
/// borrow string literals, which the slot's own pins hold.
/// `renderer.with_translation(v, |renderer| renderer.draw_mesh(mesh))`
/// gives the closure the receiver's type for the trait method's `&mut
/// Self`, as rustc does (#624). The output is `cargo run`'s.
#[test]
fn a_vertex_literal_and_a_view_of_unit_state_run() {
    let (rawr, cargo) = both_printed("geometry.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.starts_with(
            "3 vertices, last Some(SolidVertex2D { position: [4.0, 0.0], color: \
             Packed([0.5, 0.25, 0.0, 1.0]) }), 1 triangles at [4.0, 1.5]\n\
             [1.0, 2.0] Packed([0.5, 0.25, 0.0, 1.0])\n\
             drew 3 vertices at [2.0, 3.0]\ntitle ()"
        ) && rawr.ends_with(
            "last view pad 0 pad 20 rainbow@16 'In this example we draw a custom widget \
             Rainbow' 'Move your cursor over it'"
        ),
        "{rawr}"
    );
}

/// A literal of a crate struct whose public field is a function pointer,
/// which rawr doesn't support yet, is reported at the literal, naming the field
/// and its type as the crate writes them (#608, D664).
#[test]
fn a_literal_names_the_public_field_rawr_cannot_hold() {
    let stderr = checked("shaded.rs");
    assert!(stderr.contains("main.rs:13:18"), "{stderr}");
    assert!(
        stderr.contains("field `shade` has type `fn(f32) -> f32`, which rawr doesn't support yet"),
        "{stderr}"
    );
}

/// A value of a function pointer type, where a crate function takes a
/// function pointer, is reported at the argument: only a named function
/// that captures nothing fills it, by its own slot (D594), as rustc coerces
/// only a function item. Before, the adapter passed the closure Rawr makes,
/// which rustc refuses (E0308), as D1123's seeds of `produce` showed.
#[test]
fn a_function_pointer_value_for_a_crate_function_pointer_fails_at_check() {
    let stderr = checked("pointer_value.rs");
    assert!(stderr.contains("main.rs:13:13"), "{stderr}");
    assert!(
        stderr.contains("where a crate function takes a function pointer is not supported"),
        "{stderr}"
    );
}

/// A crate's function given by its path where a crate function takes a
/// function pointer, as rawr-hot's documented
/// `Subscription::run(rawr_hot::generations)` gives, passes the function's
/// own native pointer: a plain one, and a generic one at the instance the
/// pointer's type fixes. The output is `cargo run`'s.
#[test]
fn a_crate_function_fills_a_crate_function_pointer() {
    let (rawr, cargo) = both_printed("crate_pointer.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "produced 11\nbuilt 11\ngeneric 3\ngeneric built 3");
}

/// fount's `.title("fount – system font")`: iced's `title(impl
/// Title<State>)` is implemented for `&'static str`, so the literal lives
/// for the program, as rustc's literals do. A view calls
/// `Named::with_name(&'static str)` every frame, and a loop calls
/// `heading(impl Heading)`, implemented for `&'static str` alone. Each
/// site holds its literal once, with no copy (#667). The output is `cargo
/// run`'s.
#[test]
fn a_literal_lent_for_the_program_lives_as_long_as_it() {
    let (rawr, cargo) = both_printed("titled.rs", "Count,Count");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.starts_with("headings 42\n")
            && rawr.contains("last view pad 0 <Count:0> \"2\" \"9\"\nnamed fount – system font"),
        "{rawr}"
    );
}

/// Literals passed as `impl Into<T>` take the type rustc infers from `T`'s
/// `From` impls. iced's `.id(SCROLLABLE)` and `operation::focus("new-task")`
/// pass a literal or a `&'static str` const as `impl Into<Tag>`, whose
/// `From` impl for a string is at `'static`: the string is pinned for the
/// program, by a method and by a function, as rustc's `'static` literal is
/// (#726). iced's `window_size((500.0, 800.0))` passes a float pair as
/// `impl Into<Size>`, whose `impl<T> From<(T, T)> for Size<T>` makes it
/// `(f32, f32)` (#1941). The output is `cargo run`'s.
#[test]
fn a_literal_passed_as_impl_into_takes_the_type_rustc_infers() {
    let (rawr, cargo) = both_printed("tagged.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "tasks #list | owned #kept\n8 4\n10 15");
}

/// A local `String` borrowed where only a `&'static str` goes is rustc's
/// E0597 at the borrow: by a `&'static str` input, and by a type
/// parameter whose trait is implemented for `&'static str` (#667).
#[test]
fn a_borrowed_local_where_a_static_str_goes_does_not_live_long_enough() {
    for (variant, at) in [
        ("lent_name.rs", "main.rs:10:37"),
        ("lent_heading.rs", "main.rs:10:28"),
    ] {
        let stderr = checked(variant);
        let cargo = cargo_s_report(&stderr);
        assert!(
            cargo.contains("error[E0597]: `name` does not live long enough") && cargo.contains(at),
            "{variant}: {stderr}"
        );
    }
}

/// iced's clock: a crate type compared with a number, `rotation < 180.0`,
/// through `PartialOrd<f32>`, whose impl writes only `partial_cmp`, so `<`
/// is std's provided `lt`. The type is also `PartialOrd` with itself, and
/// rustc picks the impl by the right-hand side (T412). The output is
/// `cargo run`'s.
#[test]
fn a_crate_type_compares_with_a_number_through_std_provided_methods() {
    let (rawr, cargo) = both_printed("compared.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "turn left\ntrue false false true false\ntrue false");
}

/// A crate's generic `largest` and `sorted_partially` at program types
/// order them by the program's own `Ord` and `PartialOrd`, which the
/// runner's class forwards (D1137.4): `Rank` orders backwards by hand and
/// `Pair` derives its order. The output is `cargo run`'s.
#[test]
fn a_crate_generic_orders_program_values_by_the_programs_ord() {
    let (rawr, cargo) = both_printed("ordered_class.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "largest rank Some(Rank(1))\nsorted ranks [Rank(3), Rank(2), Rank(1)]\n\
         largest pair Some(Pair(2, 'b'))\nsorted pairs [Pair(1, 'z'), Pair(2, 'a'), Pair(2, 'b')]"
    );
}

/// iced's game_of_life: `translation + (cursor - start) * (1.0 / scaling)`
/// on a generic `Point` with two `Sub` impls, `Sub<Point>` whose `Output`
/// is a `Vector` and `Sub<Vector>` whose `Output` is `Self`. Each operator
/// takes the impl its right-hand side picks, and that impl's `Output`, as
/// rustc does (T502). The output is `cargo run`'s.
#[test]
fn an_operator_takes_the_output_of_the_impl_its_operand_picks() {
    let (rawr, cargo) = both_printed("plane.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Vector { x: 4.5, y: 10.0 }\nPoint { x: 5.5, y: 10.0 } Point { x: 10.0, y: 20.0 }"
    );
}

/// iced's scrollable: `-translation` of a crate's generic `Vector`, a
/// unary minus through the crate's `impl Neg`, as rustc calls it, where it
/// was refused as a number's (E0308). The output is `cargo run`'s.
#[test]
fn a_unary_operator_on_a_crate_value_calls_its_impl() {
    let (rawr, cargo) = both_printed("plane_negated.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Vector { x: -1.5, y: 2.0 } Point { x: 1.5, y: 6.0 }");
}

/// A program's generic impl of a std operator trait whose method takes a
/// crate's type at the impl's parameter, as iced_core's `impl<T>
/// Add<Vector<T>> for Point<T>` reads `vector.x` when `Point` runs from
/// source and `Vector` stays native, runs once per instance its callers
/// use (D629). The output is `cargo run`'s.
#[test]
fn a_programs_operator_impl_reads_a_crate_types_field_at_its_parameter() {
    let (rawr, cargo) = both_printed("plane_held.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Point { x: 11.0, y: 22.0 } Point { x: 4, y: 6 }");
}

/// iced's bezier_tool and game_of_life: `.map(Message::Curve)` on a canvas
/// whose program sends its own messages. The crate's `map` gives `Map<Self,
/// F, Message>`, naming the closure's type, and the runner writes the
/// closure as `Box<dyn Fn(Curve) -> Message>` (T417). The runner's own
/// bindings declare `map` as the check's do (T423). `column!` boxes the
/// `Map` beside the controls through `impl<W, A, B, F, Theme, Renderer>
/// Widget<B, Theme, Renderer> for Map<W, F, A>`, whose type names its
/// parameters in another order than the impl declares them, and whose `F`
/// is the boxed closure the receiver holds (T425). The output is `cargo
/// run`'s.
#[test]
fn a_crate_method_whose_output_names_its_closure_type_runs() {
    let (rawr, cargo) = both_printed("mapped.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 message Curve(Drawn(\"Increment\"))")
            && rawr.ends_with("last view pad 0 map canvas[primary curves 4#1] pad 0 4 curves@16"),
        "{rawr}"
    );
}

/// iced's game_of_life (#1060): `grid(..).map(Message::Curve.with(version))`
/// on the `impl Widget<Curve>` a program function returns. The crate's
/// `Function::with` gives an `impl Fn(Curve) -> Message`, which fills
/// `map`'s `F` as itself, as the `Box<dyn Fn(Curve) -> Message>` that
/// `Map<Self, F, Message>` names. The output is `cargo run`'s.
#[test]
fn a_crate_callable_value_fills_a_callable_its_output_names() {
    let (rawr, cargo) = both_printed("mapped_with.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 message Curve(0, Drawn(\"Increment\"))")
            && rawr.ends_with("last view pad 0 map canvas[primary curves 4#1] pad 0 4 curves@16"),
        "{rawr}"
    );
}

/// iced's bezier_tool (#990): `{:?}` of the crate's `Action<Curve>` that
/// publishes a program's curve. The crate's derived `Debug` prints the
/// curve, whose own `Debug` prints the crate's points it holds while the
/// outer value's is printing. The output is `cargo run`'s.
#[test]
fn a_crate_values_debug_prints_the_crate_values_a_program_value_holds() {
    let (rawr, cargo) = both_printed("published.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.starts_with(
            "Action { message: Some(Curve { from: Point { x: 5.0, y: 5.0 }, to: Point { x: \
             45.0, y: 75.0 } }), captured: true }"
        ),
        "{rawr}"
    );
}

/// iced's layout (#991): `container(pin("• (50, 50)").x(..))`, whose
/// argument is a `Pin<&str>`, a crate value whose type has a lifetime only
/// its elided `&str` names. The runner takes it as it takes any value
/// whose type has lifetimes, and builds. The output is `cargo run`'s.
#[test]
fn a_crate_value_whose_type_elides_a_lifetime_fills_a_generic_argument() {
    let (rawr, cargo) = both_printed("pinned.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 container 0 pin 30 '• (50, 50)' [Increment] 30@16"),
        "{rawr}"
    );
}

/// Opaque `impl Widget` outputs as cargo checks them (edition 2024): one
/// made of its parameter (T462) and one of a `&'static str` (T428) take no
/// input's lifetime, and a canvas behind one is mapped (T424) and boxed by
/// `column!` through the trait's own `boxed`, as `Map`'s impl has
/// parameters its type doesn't. A button behind `impl Widget<Part>` is
/// mapped too: its impl of `Widget` is at any renderer, so `map` is called
/// through the trait at the arguments `impl Widget<Part>` fixes (T428). As
/// iced's bezier_tool, the canvas comes from a module's method that borrows
/// its state and the curves, behind `impl Framed<Curve>`, the extension
/// trait `map` belongs to, and its program borrows both (T567). The output
/// is `cargo run`'s.
#[test]
fn opaque_widget_outputs_take_no_lifetime_and_map_as_cargo_checks_them() {
    let (rawr, cargo) = both_printed("opaque.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "1 view pad 0 [Increment] map [Decrement] [Decrement] map canvas[primary curves 0 0#1]"
        ) && rawr.contains("4 message Part(Down)")
            && rawr.ends_with(
                "last view pad 0 [Increment] map [Decrement] [Decrement] map canvas[primary curves 0 0#1]"
            ),
        "{rawr}"
    );
}

/// iced's loupe (#845): `zoomed` gives the program's `Zoomed<impl
/// Widget<Message> + 'a>`, an `impl Trait` inside the output, whose hidden
/// type the checker infers from the body, as rustc does. The output is
/// `cargo run`'s.
#[test]
fn an_opaque_type_inside_a_program_functions_output_is_the_bodys_type() {
    let (rawr, cargo) = both_printed("wrapped.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 pad 0 [Increment] 2@50 pad 3 [Decrement]"),
        "{rawr}"
    );
}

/// iced's ferris and layout (#885): `explain`, a method of the
/// blanket-implemented `Framed`, gives an `impl Widget` from the trait's own
/// default body. It sits in `column!` as it is, is boxed through `Widget`'s
/// own `boxed`, and through `Framed::framed`, which the blanket impl over
/// `Widget` gives it. The output is `cargo run`'s.
#[test]
fn a_trait_methods_opaque_output_from_its_default_body_is_usable() {
    let (rawr, cargo) = both_printed("explained.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with(
            "last view pad 0 [Increment] 2@50 explain #ffffff rule 1 explain #0000ff rule 2 \
             explain #00ff00 rule 3 [Decrement]"
        ),
        "{rawr}"
    );
}

/// iced's layout (#936): `self.example().explain(color).boxed()` calls
/// `explain` on an `Element<'_, ..>` a method of the program gives, so the
/// opaque type it gives borrows what the element borrows. The runner holds
/// it in the frame's region by the family a wrapper function's output
/// projects, as Rust code can't name the type. The output is `cargo run`'s.
#[test]
fn an_opaque_output_that_borrows_an_element_is_held_in_its_region() {
    let (rawr, cargo) = both_printed("explained_element.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 [Increment] 2@50 explain #0000ff rule 4 [Decrement]"),
        "{rawr}"
    );
}

/// iced beside iced_test (#1660): `tester` re-exports `parts`, as
/// iced_test re-exports iced_core, and no path of it reaches `Framed`, as
/// none of iced_test's reaches iced_widget. `explain` on `parts`'s `Map`
/// gives one opaque type, declared beside `Framed`'s method in `events` and
/// beside `Map` in `tester`, each naming its parameters after its own
/// declaration. The output is `cargo run`'s.
#[test]
fn an_opaque_output_two_crates_reach_is_one_type() {
    let manifest = CROSSING.read("Cargo.toml").replace(
        "[dependencies]",
        "[dependencies]\ntester = { path = \"tester\" }",
    );
    let main = CROSSING.read("variants/tested.rs");
    let root = CROSSING.lease(&[("Cargo.toml", &manifest), ("src/main.rs", &main)]);
    let (rawr, cargo) = both_printed_in(&root, "", &[]);
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 [Increment] 3@50 explain #0000ff map rule 4"),
        "{rawr}"
    );
}

/// iced_test's `ui.click("Increment")` (#1678): `click` is generic over a
/// `Selector` the crate implements for `&str` and for closures over a
/// `Candidate<'_>`, a form rawr doesn't take, and a string literal fills
/// it as itself. The output is `cargo run`'s.
#[test]
fn a_selector_a_closure_also_fills_takes_a_string() {
    let (rawr, cargo) = both_printed("clicked.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("click Err(NotFound(\"text \\\"Reset\\\"\"))\nmessage Increment")
            && rawr.ends_with("message Decrement\nvalue 1"),
        "{rawr}"
    );
}

/// iced_test's `ui.click(|candidate| ..)` (#1694): `click`'s `Selector` is
/// implemented for `FnMut(Candidate<'_>) -> Option<T>`, and a closure over
/// the lifetime-carrying candidate fills it, one capturing what it looks
/// for. The output is `cargo run`'s.
#[test]
fn a_closure_over_a_lifetime_carrying_candidate_fills_a_selector() {
    let (rawr, cargo) = both_printed("clicked_closure.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.starts_with("click Ok(\"Increment\")\nclick Ok(\"Decrement\")\n")
            && rawr.contains("click Err(NotFound(\"a closure\"))\nmessage Increment")
            && rawr.ends_with("message Decrement\nvalue 0"),
        "{rawr}"
    );
}

/// iced_test's `ui.simulate(click())` (#1679): the opaque `impl
/// Iterator<Item = Event>` `click()` gives fills `simulate`'s `impl
/// IntoIterator<Item = Event>`, from a call and from a local. The
/// annotation `Simulator<'_, Message>` fills the theme and renderer from
/// the struct's defaults, as rustc does (#459). The output is `cargo
/// run`'s.
#[test]
fn an_opaque_iterator_fills_an_iterable_parameter() {
    let (rawr, cargo) = both_printed("simulated.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("message Increment\nmessage Decrement\nmessage Decrement\nvalue -1"),
        "{rawr}"
    );
}

/// iced's `tooltip(button(..), label, ..)` in a view the program calls
/// itself, out of any slot (#2057): the button carries a lifetime and the
/// `&str` fills a type parameter the output keeps, so both join at
/// `'static`, the string pinned for the runner's life. The output is
/// `cargo run`'s.
#[test]
fn a_lifetime_carrying_widget_and_a_str_join_out_of_any_region() {
    let (rawr, cargo) = both_printed("hinted.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.starts_with("never true\n")
            && rawr.ends_with("never false\nsimulated [Captured, Ignored]\npresses 2"),
        "{rawr}"
    );
}

/// A simulator of the program's own widget whose message is a crate type
/// (#2058): its type names no script type, yet its `&mut self` methods
/// call the program's `labels` and `press` back, so each lends the arena
/// while it runs. The output is `cargo run`'s.
#[test]
fn a_method_of_a_value_holding_a_script_widget_erased_calls_it_back() {
    let (rawr, cargo) = both_printed("simulated_widget.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("found true\nsimulated [Captured, Ignored]\nmessage Pressed"),
        "{rawr}"
    );
}

/// A view the program calls itself borrows the state's crate value, out
/// of any slot, in pins that live as long as the runner (#2059): once the
/// simulator that holds the view drops, `update`'s `&mut` of the value
/// lets them go, as rustc ends the borrow, and changes the value in
/// place. The output is `cargo run`'s.
#[test]
fn a_mut_of_a_value_a_dropped_view_borrowed_out_of_any_slot_lets_it_go() {
    let (rawr, cargo) = both_printed("qr_simulated.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.ends_with("grown true"), "{rawr}");
}

/// iced_test's `simulator(counter.view())` beside iced (#1680): `tester`
/// takes any `parts` widget, and no impl its facade can name fixes the
/// theme and renderer of the widget `events` makes. The view's `impl
/// Shown<Message>`, a method's and a function's, fixes them, the trait's
/// defaults, with no annotation. The output is `cargo run`'s.
#[test]
fn a_views_opaque_bound_fixes_what_its_value_fills() {
    let manifest = CROSSING.read("Cargo.toml").replace(
        "[dependencies]",
        "[dependencies]\ntester = { path = \"tester\" }",
    );
    let main = CROSSING.read("variants/sighted.rs");
    let root = CROSSING.lease(&[("Cargo.toml", &manifest), ("src/main.rs", &main)]);
    let (rawr, cargo) = both_printed_in(&root, "", &[]);
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("sight badge 3\nsight badge Counter"),
        "{rawr}"
    );
}

/// `outlined` gives an opaque type of a type no public path names, on an
/// `Element<'_, ..>`, held in its region as `explain`'s is (#936). It is a
/// default method of the trait `explain` is one of, and each method's
/// opaque type has members of its own (#943). The output is `cargo run`'s.
#[test]
fn an_opaque_output_of_a_private_type_that_borrows_an_element_is_held() {
    let (rawr, cargo) = both_printed("outlined_element.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 [Increment] 2@50 outlined rule 4 [Decrement]"),
        "{rawr}"
    );
}

/// iced's markdown (#1098): `titled(title, on_press)` takes two `impl
/// Trait` inputs, one a callable, as `code_block` does, and `explain` on
/// what it gives names that opaque type as its `Self` with the arguments
/// the function's output has. The output is `cargo run`'s.
#[test]
fn a_member_of_an_opaque_type_that_leaves_out_a_callable_names_it_whole() {
    let (rawr, cargo) = both_printed("titled_explained.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 [Increment] 3@50 explain #00ff00 titled code"),
        "{rawr}"
    );
}

/// `explain` on what `explain` gives on an `Element<'_, ..>` (#936): the
/// outer opaque type takes the inner one, and the region holds it boxed
/// through a trait of the runner's, as no wrapper over another compiles.
/// The output is `cargo run`'s.
#[test]
fn an_opaque_output_of_an_opaque_output_that_borrows_is_held_boxed() {
    let (rawr, cargo) = both_printed("explained_twice.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with(
            "last view pad 0 [Increment] 2@50 explain #00ff00 explain #0000ff rule 4 [Decrement]"
        ),
        "{rawr}"
    );
}

/// A crate trait's method with a `&mut Vec<String>` argument, called on a
/// program function's opaque `impl Widget` output in `main` and in the
/// crate's `run`, fills the program's `Vec` where it is. The output is
/// `cargo run`'s.
#[test]
fn a_crate_trait_method_fills_a_mut_argument_through_an_opaque_output() {
    let (rawr, cargo) = both_printed("labelled_opaque.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.starts_with("main "), "{rawr}");
}

/// Two `let`s of an invariant text that borrows a string, passed to one
/// call, and two of what `explain` gives on it, passed to another (#1335):
/// Rust infers one lifetime for both borrows. In a view both are made in
/// the view's region; out of one, the first `let` opens a scope frame and
/// the second joins its region, a literal's too, so the call takes both at
/// one lifetime. The element the frame holds is lent to a crate function
/// by `&` and to its own `labels(&mut Vec<String>)` (#1366, #1369), and two
/// values of one opaque type go to one call, `hover(below, above)` (#1368).
/// The output is `cargo run`'s.
#[test]
fn two_lets_of_an_invariant_or_opaque_type_go_to_one_call() {
    let (rawr, cargo) = both_printed("joined.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.starts_with(
            "main pad 0 'left' 'right' [\"pad 0\", \"'left'\", \"'right'\"]\n\
             main pad 0 'left' 'right'\n\
             main hover explain #0000ff rule 1 explain #00ff00 rule 2\n\
             main pad 0 explain #0000ff 'left' explain #00ff00 'right'\n"
        ),
        "{rawr}"
    );
    assert!(
        rawr.ends_with(
            "last view pad 0 [Increment] pad 0 'count' 'presses' 2@50 pad 0 explain #0000ff 'first' explain #00ff00 rule 2 [Decrement]"
        ),
        "{rawr}"
    );
}

/// What `explain` gives on an element that borrows a local, kept past the
/// block the local lives in, is rustc's E0597 at the borrow (#936).
#[test]
fn an_opaque_output_that_outlives_what_it_borrows_does_not_live_long_enough() {
    let stderr = checked("explained_outlived.rs");
    assert!(
        stderr.contains("error[E0597]: `local` does not live long enough"),
        "{stderr}"
    );
}

/// iced's loupe (#885, #913): the program's own `Zoomed<W>` implements the
/// crate's `Widget` for any `W: Widget` through `W`'s methods, and holds
/// what `explain` gives of a rule. The runner compiles the impl for each
/// type it is used at, and names the opaque type in `Zoomed<impl Widget>`
/// by a name of its own, as the proxy holds only the script's value. Its
/// `self.content.labels(labels)` reaches the `&mut Vec<String>` the crate
/// lent it where it is. The output is `cargo run`'s.
#[test]
fn a_program_impl_at_a_crates_opaque_type_runs() {
    let (rawr, cargo) = both_printed("zoomed_rule.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("zoom 3 explain #000000 rule 4"), "{rawr}");
}

/// As `zoomed_rule.rs`, with `zoomed` generic over its message (#1218):
/// a call takes the message from its `impl Widget<Message>` argument's
/// impl, or from a turbofish. The output is `cargo run`'s.
#[test]
fn a_generic_functions_parameter_is_inferred_through_an_impl_trait_arguments_bound() {
    let (rawr, cargo) = both_printed("zoomed_generic.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("zoom 3 explain #000000 rule 4 zoom 2 explain #000000 rule 5"),
        "{rawr}"
    );
}

/// iced's loupe itself (#913): as `zoomed_rule.rs`, but the button that
/// `explain` takes borrows the view, so what it gives is a value of the
/// view's region, which the program's `Zoomed` holds and the crate reaches
/// after the view returns: the slot keeps the region as long as the view's
/// state is unchanged (#1217). The output is `cargo run`'s.
#[test]
fn a_program_impl_at_a_crates_opaque_type_of_the_views_values_runs() {
    let (rawr, cargo) = both_printed("zoomed.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("zoom 3 explain #000000 [Increment]"),
        "{rawr}"
    );
}

/// iced's download_progress (#568): the program's own native
/// `download(url: impl AsRef<str>) -> impl Steps` gives an opaque type
/// that captures its `impl AsRef<str>` input, which Rawr fills with a
/// `String`, so the opaque type takes no argument for it. The value fills a
/// crate function's generic `S`, and a variant takes the last step. The
/// output is `cargo run`'s.
#[test]
fn a_native_opaque_output_of_a_string_input_fills_a_crate_generic() {
    let (rawr, cargo) = both_printed("stepped.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Finished(27))\nSome(Finished(0))");
}

/// iced's `Task::sip` shape: the program's own native `impl Sip<Item =
/// u32>` fills `S`, and a variant fills `impl FnMut(S::Item) -> T`, whose
/// input the opaque type's binding decides. The output is `cargo run`'s.
#[test]
fn a_closure_takes_the_item_a_native_opaque_type_binds() {
    let (rawr, cargo) = both_printed("sipped.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Downloading(18))");
}

/// iced's `Task::sip` also takes `impl FnOnce(<S as Future>::Output) ->
/// T` with `S: Core`: a std trait's associated type of its own type
/// parameter. The program's own native `impl Straw<u32, u32, String>` fills
/// `S`, and binds `Future::Output` through `Sipper` and `Core`, as sipper's
/// traits do. Two variants fill the two callables, and the second takes the
/// `Result<u32, String>` that binding decides, as rustc reads it (#621). The
/// output is `cargo run`'s.
#[test]
fn a_closure_takes_the_output_a_native_opaque_future_binds() {
    let (rawr, cargo) = both_printed("finished.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Finished(Ok(27)))");
}

/// A native generic call that takes a program value, `wrapped(Message::Add)`,
/// stages its argument before the call. In the head of a `for`, an `if`, a
/// `match` and a `while`, the staging is part of the head, as a headless run
/// of iced's download_progress loops over a task's outputs (#314). Before,
/// the runner refused the `for` as a block where its iterable goes. The
/// output is `cargo run`'s.
#[test]
fn a_staged_native_call_in_a_loop_or_branch_head_runs() {
    let (rawr, cargo) = both_printed("headed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "for Download(3)\nif one\nmatch one\nwhile 1");
}

/// iced's gallery (#637): `Task::future(image.download(size))`, where the
/// program's own native method gives `impl Straw<Bytes, u32, String>`, so
/// `Task::future`'s T is the `Result<Bytes, String>` the opaque type's
/// `Future` binds through `Straw`, `Sipper` and `Core`, as rustc reads it.
/// `.and_then` and `.then` take it from there. The output is `cargo run`'s.
#[test]
fn a_native_opaque_future_fills_a_future_parameter() {
    let (rawr, cargo) = both_printed("futured.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Some(Downloaded(Ok(Bytes(40))))\nSome(Downloaded(Err(\"empty\")))"
    );
}

/// iced's color_palette (#638): palette's `ShiftHue::shift_hue(self, amount:
/// Self::Scalar)` and `Lighten::lighten`, whose input is the trait's own
/// associated type that each impl sets (`type Scalar = T`). The receiver's
/// type decides the amount's, as rustc reads it. The output is `cargo
/// run`'s.
#[test]
fn a_method_takes_its_traits_associated_type_of_the_receiver() {
    let (rawr, cargo) = both_printed("hued.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.starts_with("hue 220 85"), "{rawr}");
}

/// iced's color_palette (#727): `hsl.shift_hue(-105.0).darken(0.075)`,
/// where palette's blanket `impl<T: Lighten> Darken for T { type Scalar =
/// T::Scalar; }` applies to `Hsl` through its own `Lighten` impl. The
/// application keeps `Scalar`, resolved in that impl's context, so the
/// factor is `<Hsl as Lighten>::Scalar`, as rustc normalizes it. The output
/// is `cargo run`'s.
#[test]
fn a_blanket_impls_associated_type_resolves_through_the_impl_it_applies_by() {
    let (rawr, cargo) = both_printed("darkened.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "hsl 115 1 0.596875");
}

/// iced's gallery (#728): `Task::sip(image.download(..),
/// Message::BlurhashDecoded.with(id), Message::ThumbnailDownloaded.with(id))`
/// passes two closures that capture `id`. An item of several callable
/// parameters takes a capturing closure in each, by that parameter's own
/// call, and beside a script function that fills one as a slot. The
/// closure's `Result<Bytes, String>` input holds a native value, which
/// crosses through the arena. The output is `cargo run`'s.
#[test]
fn capturing_closures_fill_each_of_several_callable_parameters() {
    let (rawr, cargo) = both_printed("withed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Some(ThumbnailDownloaded(4, Ok(Bytes(21))))\nSome(Failed(Err(\"empty\")))\n\
         Some(ThumbnailAllocated(4, 9))"
    );
}

/// iced's gallery (#597): `Message::BlurhashDecoded.with(id)` through a
/// crate trait shaped like iced's `Function`, whose blanket impl over
/// `Fn(A, B) -> O` gives every callable `with`, on a variant's constructor,
/// a plain function and a capturing closure. Each runs the crate's own
/// `Function::with`, and the `impl Fn(B) -> O` it returns fills
/// `Task::finish`'s and `Task::map`'s callable parameters as itself. No
/// trait of a crate path of its own is special. The output is `cargo run`'s.
#[test]
fn a_trait_method_over_fn_runs_on_functions_and_its_callable_crosses() {
    let (rawr, cargo) = both_printed("functioned.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Some(ThumbnailDownloaded(4, Ok(Bytes(21))))\nSome(Tagged(50, 9))\nSome(Tagged(104, 2))"
    );
}

/// iced's game_of_life (#1043, #1051): `rows.cartesian_product(columns)` of
/// two let-bound `a..=b` ranges through a crate trait shaped like
/// itertools' `Itertools`, which a blanket impl gives every `Iterator` and
/// a `use` in the function's body brings into scope. A program's iterator
/// crosses as a native iterator that pulls from it on each `next()`: a
/// mapped iterator's closure runs as the crate pulls, an unbounded one is
/// pulled only as far as `take` asks, and the `Product` the crate gives
/// back is an iterator the program drives, with a `for` loop, `map` and
/// `filter`. That crate iterator fills the trait's `Self` and a crate
/// function's `I: Iterator` as itself. A clone the crate makes part way
/// through goes on from the same item, as Rust's clone of an iterator
/// copies its state (#1056). The output, and so the order of each side
/// effect, is `cargo run`'s.
#[test]
fn a_program_iterator_crosses_lazily_into_a_crate_traits_blanket_method() {
    let (rawr, cargo) = both_printed("paired.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "8 Some(Cell { i: -1, j: 4 })\nmade\ncolumn a\nrow 0\nSome((0, 'a'))\ncolumn b\n0b\n\
         column a\nrow 1\n10a\ncolumn b\n10b\ncolumn a\npull 1\npull 2\n\
         [(1, 0), (1, 1), (2, 0)]\n05x 05y 06x 06y 15x 15y 16x 16y \n6 4\n5\n\
         [(10, [20, 30]), (20, [30]), (30, [])]"
    );
}

/// A program's `a..=b` of an integer other than `i64` (#1055) crosses as a
/// `RangeInclusive` of its own type where a crate's `J: IntoIterator` or `T`
/// takes it by value, so rustc fills the parameter with it, and as an
/// iterator of that type where a crate takes `I: Iterator`. A range a type
/// parameter gives back is the program's range of that type. An `a..b` of
/// one fills `I: Iterator` and `J: IntoIterator` as an iterator, and a
/// plain `T` as its `Range` (#1105). The output is `cargo run`'s.
#[test]
fn a_range_of_a_narrower_integer_crosses_as_a_range_of_its_type() {
    let (rawr, cargo) = both_printed("kinded.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[(0, -1), (0, 0), (0, 1), (1, -1), (1, 0), (1, 1)]\n3 4\n[10, 11, 12] [-2, -1, 0]\n\
         9 2..=4 4\n-3..0 -3 3"
    );
}

/// A crate function over `I: Iterator` (#1051) takes an iterator: an
/// array there is rustc's E0277, as `cargo build` reports it, where a `J:
/// IntoIterator` takes one.
#[test]
fn an_array_where_a_crate_takes_an_iterator_is_e0277() {
    let stderr = rejected_as_cargo("paired_array.rs", "E0277");
    assert!(stderr.contains("Iterator"), "{stderr}");
}

/// fount's loading program: iced's `Task::future(impl Future<Output = T>)`
/// of an async block that awaits a crate's `async fn`, then a closure that
/// takes the block's output and matches on it. The output is a `Result`
/// holding the crate's own error, so it crosses as Rust's own type, made on
/// the thread that holds the program's values (#652). The block also calls
/// `std::fs::read` by its full path (#659). The output is `cargo run`'s.
#[test]
fn a_closure_takes_the_output_of_an_async_block_a_future_parameter_binds() {
    let (rawr, cargo) = both_printed("loaded.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Some(Loaded(7))\nSome(Failed(\"no font named \\\"\\\"\"))\nSome(Read(true))"
    );
}

/// iced's toast (#1073): `Task::perform(future, f)` takes a future and a
/// closure over its output, as `Task::perform(tokio::time::sleep(..), move
/// |_| Message::Close(id))` does. A crate's own future fills the future
/// parameter, and so does an async block, each beside a capturing closure,
/// whose input is the future's output. The output is `cargo run`'s.
#[test]
fn a_closure_beside_a_future_parameter_takes_the_futures_output() {
    let (rawr, cargo) = both_printed("performed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Close(7))\nSome(Waited(8, 10))");
}

/// A crate function whose output future's `Output` names its future
/// parameter's `S::Output`, as futures' adapters keep their input's output:
/// that projection is the future's own synthetic `SOutput`, not a second
/// one of the same name (E0403 in inboard's Bind). The output is `cargo
/// run`'s.
#[test]
fn a_future_parameters_output_named_in_the_output_future_is_its_own() {
    let (rawr, cargo) = both_printed("passed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Waited(4, 15))");
}

/// A crate's own generic may be named as Rawr's synthetic parameters were:
/// `SOutput` beside a future parameter `S`, and `impl_1` beside an
/// argument's `impl Trait` at index 1. Each synthetic is named by what it
/// is, which no Rust name spells, so neither clashes (E0403). The output is
/// `cargo run`'s.
#[test]
fn a_crates_generic_named_as_a_synthetic_parameter_is_its_own() {
    let (rawr, cargo) = both_printed("passed_named.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Waited(15, 7))\n7");
}

/// A crate future's output that holds a `&'static str` (#1700):
/// `passed_beside(.., "beside")` gives `(u32, &str)`, and a script closure
/// takes it apart and keeps the string, as rustc allows. The output is
/// `cargo run`'s.
#[test]
fn a_futures_output_holding_a_static_str_reaches_a_closure() {
    let (rawr, cargo) = both_printed("passed_label.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "Some(Waited(15, \"beside\"))");
}

/// iced's game_of_life (#1659): `Task::perform(task, Message::Grid.with(version))`
/// takes the `impl Future + use<>` a program method gives from an async
/// block beside a crate callable value, and a capturing closure in its
/// place. Check and run key the call alike. The output is `cargo run`'s.
#[test]
fn a_programs_opaque_future_beside_a_crate_callable_value_performs() {
    let (rawr, cargo) = both_printed("ticked.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "Some(Grid(1, Ticked { cells: 15 }))\nSome(Ticked(2, 10))\nqueued 2"
    );
}

/// iced's gallery (#570): `card(image, preview, ..).boxed()` in a `map`
/// closure over the program's own native images, where `card` is written
/// after the view and borrows the image and an `Option<&String>` an `if`
/// chooses, behind `impl Widget<Message> + 'a`. The receiver of `boxed` is
/// `card`'s opaque type, as rustc infers it. The output is `cargo run`'s.
#[test]
fn a_borrowing_opaque_widget_is_boxed_in_a_closure_before_its_function() {
    let (rawr, cargo) = both_printed("gallery.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 [Increment] pad 1 ...@16 ...@16")
            && rawr.ends_with(
                "last view pad 0 [Increment] pad 1 pad 2 pad 0 [image#0] preview0@16 \
                 pad 2 [image#1] pad 2 pad 0 [image#2] preview2@16"
            ),
        "{rawr}"
    );
}

/// iced's gallery (#623): `Viewer::view` gives `Option<impl
/// Widget<Message>>`, and its body returns `Some(opaque(..))`, whose theme
/// and renderer the crate's `opaque` leaves open. The written `impl
/// Widget<Message>` fixes them by the trait's defaults, as it does for a
/// bare `impl Widget<Message>`, and as rustc does. The output is `cargo
/// run`'s.
#[test]
fn an_option_of_an_opaque_widget_takes_the_written_bounds_defaults() {
    let (rawr, cargo) = both_printed("viewer.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("2 view pad 0 [Increment] none")
            && rawr.contains("3 view pad 0 [Increment] opaque pad 0 0..=10@2/None")
            && rawr.ends_with("last view pad 0 [Increment] opaque pad 0 0..=10@3/None"),
        "{rawr}"
    );
}

/// iced's gallery (#626): `stack![content, viewer]` takes the `Option<impl
/// Widget<Message>>` itself, through the crate's `impl Widget for
/// Option<T>`. It is `None` before anything made a value of the opaque
/// type, and the call that boxes it runs at that type all the same, from
/// the table the call that makes such values compiles. The output is
/// `cargo run`'s.
#[test]
fn an_option_of_an_opaque_widget_crosses_whole_while_it_is_none() {
    let (rawr, cargo) = both_printed("stacked.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 [Increment] none")
            && rawr.ends_with("last view pad 0 [Increment] opaque pad 0 0..=10@3/None"),
        "{rawr}"
    );
}

/// iced's modal (#955), without what borrows the view: a script function
/// `wrapped<'a, Message>(content: impl Widget<Message> + 'a, ..) -> impl
/// Widget<Message> + 'a` wraps an opaque widget in a container and a mouse
/// area, whose types declare a lifetime, and puts that in another opaque
/// widget. The runner names each type with its lifetimes, as rustc does: a
/// witness of `MouseArea<'_, Message, Container<'_, _>>` names them, and so
/// does each receiver that holds the opaque type. Beside it, a field
/// borrows the state's email for the view's lifetime through `Field<'a,
/// ..>::value(self, &'a str) -> Self`, a crate method rustc reads as keeping
/// it borrowed (#598). The output is `cargo run`'s.
#[test]
fn a_script_function_wraps_an_opaque_widget_in_types_that_declare_a_lifetime() {
    let (rawr, cargo) = both_printed("areas.rs", "rule,rule,Email,outside,Email");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("3 view pad 0 |Email| opaque area container 2 opaque rule 2")
            && rawr.contains("4 view pad 0 |me2@rawr| opaque area container 2 opaque rule 2")
            && rawr.ends_with("last view pad 0 |me0@rawr| opaque area container 2 opaque rule 0"),
        "{rawr}"
    );
}

/// iced's modal (#955, #1190) itself: as `areas.rs`, but the content the
/// opaque widget wraps borrows the view, so `opaque(content)` is made in
/// the view's region, and so are the container and mouse area that hold
/// it. Rust code can't name their types, so the region holds each boxed,
/// through a trait of the runner's implemented for the type's shape with a
/// parameter at the opaque position, whose methods are the calls the
/// program makes on it. The container's `style(|_theme| ..)` takes a script
/// closure, which the trait's method takes boxed, as the crate's `Fn` bound
/// takes it. The output is `cargo run`'s.
#[test]
fn a_script_function_wraps_opaque_widgets_in_types_that_declare_a_lifetime() {
    let (rawr, cargo) = both_printed("modal.rs", "Show,Email,outside,Show,Submit");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("3 view pad 0 container 10 pad 0 [Show] <x Shown:0> opaque area container 2 shade 80 opaque container 1 pad 0 |me1@rawr| [Submit]")
            && rawr.contains("5 message HideModal")
            && rawr.ends_with("last view container 10 pad 0 [Show] <Shown:0>"),
        "{rawr}"
    );
}

/// iced's component (#965, #1075): the view gives `container(opaque(..))
/// .padding(..)`, a `Container<'_, impl Widget, Theme>` of an opaque
/// widget a crate function made of script values, so no region holds it.
/// Rust code can't name its type, so the slot is generic over it, and the
/// witness of the opaque type, the output of the crate function's item at
/// its inputs, picks it where `run` takes the slot. The output is `cargo
/// run`'s.
#[test]
fn a_slot_gives_a_container_of_an_opaque_widget_made_of_script_values() {
    let (rawr, cargo) = both_printed("composed.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view container 0 opaque [Increment]")
            && rawr.ends_with("last view container 3 opaque [Increment]"),
        "{rawr}"
    );
}

/// iced's pane_grid (#1190): `pane(opaque(column![..]))` holds an opaque
/// widget made of the view's values, `Pane<'_, (), impl Widget>`, held
/// boxed in the view's region as modal's are, and its `title_bar` takes
/// another value of the region, a container of a field that borrows the
/// state's title. The output is `cargo run`'s.
#[test]
fn a_boxed_region_value_takes_another_value_of_its_region() {
    let (rawr, cargo) = both_printed("titled_pane.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with(
            "last view pane container 1 |pane 3| opaque pad 0 [Increment] 2@50 [Decrement]"
        ),
        "{rawr}"
    );
}

/// iced's pane_grid (#1191, #1082): `Panes::new(&self.board, |index,
/// tile, last| ..)` calls its closure while the view's region is open, and
/// the closure gives a `Pane<'a, ..>` at the panes' own lifetime,
/// invariant in it. The closure's call runs in a region of its own,
/// anchored on the pins of the region the call is made in, and its pane
/// comes out of it at that lifetime; its `title_bar` takes a container of
/// the same region. The output is `cargo run`'s.
#[test]
fn a_closure_gives_a_value_at_its_calls_lifetime_from_a_region_of_its_own() {
    let (rawr, cargo) = both_printed("board.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with(
            "last view panes 2 pane container 4 0@16 [Decrement] pane container 4 1@16 [Pane] pane container 4 2@16 [Pane] pane container 4 3@16 [Increment]"
        ),
        "{rawr}"
    );
}

/// As `board.rs`, but each pane's body is a crate's opaque widget, so the
/// closure gives `Pane<'a, T, impl Widget>` and `Panes::new` gives a type
/// that holds the opaque type it never takes. The output is `cargo run`'s.
#[test]
#[ignore = "blocked: `Panes::new` counts as the producer of the opaque type its closure gives, so its table compiles `title_bar` and `pane` at its own output's type (E0308 in `take_like`); new gap from #1191"]
fn a_closure_gives_a_value_holding_an_opaque_type_at_its_calls_lifetime() {
    let (rawr, cargo) = both_printed("board_opaque.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("pane container 4 3@16 opaque pad 0 [Increment] 30@16"),
        "{rawr}"
    );
}

/// iced's lazy (#328, #1081): `lazy(self.version, |_| ..)` is a widget only
/// where what its closure gives is `'static`, as its impl's `W: Widget +
/// 'static` says, and a container and `column!` take it. The widgets the
/// closure makes own what they show, so rustc names them at `'static` and
/// so does the runner, and the literal of each row's `button("Delete")`,
/// made while the widget lays out and outside the view's region, is a
/// `&'static str`. The output is `cargo run`'s.
#[test]
fn a_widget_whose_closure_gives_static_widgets_is_boxed_in_a_view() {
    let (rawr, cargo) = both_printed("lazy.rs", "Add,Add,Delete,Add");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("3 view pad 0 container 1 lazy pad 0 row 0 item2@16 [Delete] row 0 item3@16 [Delete] [Add]")
            && rawr.contains("3 message Delete(\"item2\")")
            && rawr.ends_with("last view pad 0 container 1 lazy pad 0 row 0 item2@16 [Delete] row 0 item3@16 [Delete] [Add]"),
        "{rawr}"
    );
}

/// iced's progress_bar: `transition(value, |at| ..)` keeps a closure that
/// makes its content each time it shows, as `view: Box<dyn Fn(..) -> W>`,
/// and the view's `column!` boxes it. A closure gives its widget from the
/// arena, at `'static`, so the region holds the transition with `W` at
/// `'static`, not at the view's lifetime (#1083). The output is `cargo
/// run`'s.
#[test]
fn a_widget_whose_closure_reads_the_state_is_boxed_in_a_view() {
    let (rawr, cargo) = both_printed("transition.rs", "Add,Add");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 transition 20@22 transition 2@16 [Add]"),
        "{rawr}"
    );
}

/// iced's progress_bar with a view closure that captures nothing (#1130):
/// native code lends the closure a crate value, `&Spring`, as
/// `transition`'s view takes `&Animation<f32>`, and the closure gives a
/// widget at the view's lifetime. The closure is a function native code
/// calls with the value it lends. The output is `cargo run`'s.
#[test]
fn a_view_function_lent_a_crate_value_is_boxed_in_a_view() {
    let (rawr, cargo) = both_printed("animated.rs", "Add,Add");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.ends_with("last view pad 0 animated 22@20 [Add]"),
        "{rawr}"
    );
}

/// iced's progress_bar (#1129): a transition made before an `if` moves
/// into a `row!` in one branch and a `column!` in the other, and each
/// branch's widget is spaced or padded, boxed and centered. Each region
/// value keeps its own family whichever container it joins. The output is
/// `cargo run`'s.
#[test]
fn a_region_value_moved_into_a_row_or_a_column_keeps_its_family() {
    let (rawr, cargo) = both_printed("oriented.rs", "Add,Flip,Add,Flip");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("row 2 transition 20@21 [Flip]")
            && rawr.ends_with("last view pad 0 pad 0 pad 3 transition 20@20 [Flip] [Add]"),
        "{rawr}"
    );
}

/// iced's pick_list: `column!` boxes a string literal through the crate's
/// impl of its trait for `&str`, and a choice takes an `Option` of a script
/// enum, a script `&[T]` constant as its `L: Borrow<[T]>`, and the enum's
/// `Display` as a callable, and compares options by the enum's derived
/// `PartialEq`. The output is `cargo run`'s.
#[test]
fn a_choice_of_script_values_beside_a_string_literal_runs() {
    let (rawr, cargo) = both_printed("pick.rs", "Ruby,Some other language");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "1 view pad 0 'Which is your favorite language?' \
             <Choose a language...: Elm|Ruby|Rust|Some other language>"
        ) && rawr.contains("1 message LanguageSelected(Ruby)")
            && rawr.contains("2 message LanguageSelected(Other)")
            && rawr.contains(
                "last view pad 0 'Which is your favorite language?' \
                 <Some other language: Elm|Ruby|Rust|*Some other language>"
            ),
        "{rawr}"
    );
}

/// iced's pokedex (#1632): `column!` boxes a `String`'s `as_ref()`, whose
/// `AsRef` target only the crate's `impl Widget for &str` fixes, as rustc
/// selects the one impl whose self type is a shared reference. The output
/// is `cargo run`'s.
#[test]
fn a_strings_as_ref_takes_its_target_from_the_widget_impl_it_boxes() {
    let (rawr, cargo) = both_printed("lent.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 message Increment") && rawr.contains("'pressed 1'"),
        "{rawr}"
    );
}

/// iced's solar_system and qr_code (#591): `pick(..)`'s `V: Borrow<T>` is a
/// reference to a crate enum the state holds, from `Some(&self.backend)`
/// and `self.chosen.as_ref()`, and a reference to a script enum, and its
/// `L` is a crate's `&'static [Self]` constant. The view borrows the crate
/// value, which `update` then replaces. The output is `cargo run`'s.
#[test]
fn a_reference_to_a_crate_or_script_value_fills_a_crate_type_argument() {
    let (rawr, cargo) = both_printed("selected.rs", "Software,Elm");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains(
            "1 view pad 0 <Best: *Best|Software> <Mine: Best|Software> <Rust: *Rust|Elm>"
        ) && rawr.ends_with(
            "last view pad 0 <Software: Best|*Software> <Mine: Best|Software> <Elm: Rust|*Elm>"
        ),
        "{rawr}"
    );
}

/// iced's qr_code (#590): `qr_code<'a, Theme>(data: &'a Data) ->
/// QRCode<'a, Theme>` borrows the state's data for the view's lifetime.
/// The data isn't `Clone` and counts its draws, so the count shows each
/// view borrows the one value, and `update` changes it in place once no
/// view borrows it. The output is `cargo run`'s.
#[test]
fn a_widget_borrows_a_crate_value_of_the_state_for_the_views_lifetime() {
    let (rawr, cargo) = both_printed("qr.rs", "Limit,Limit");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 <Limit:0> qr 9@10 draw 1")
            && rawr.contains("2 view pad 0 <x Limit:0> qr 11@16.923077 draw 2")
            && rawr.ends_with("last view pad 0 <Limit:0> qr 13@10 draw 3"),
        "{rawr}"
    );
}

/// iced's combo_box: `combo_box(&'a state, .., selection: Option<&T>, ..)`
/// lends its selection at a late-bound lifetime for the call alone. The
/// output is `cargo run`'s.
#[test]
fn an_option_of_a_late_bound_reference_is_lent_for_the_call() {
    let (rawr, cargo) = both_printed("chosen.rs", "Elm,Rust");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 <Type a language...? Rust|Elm>")
            && rawr.contains("2 view pad 0 <Elm? Rust|Elm>")
            && rawr.ends_with("last view pad 0 <Rust? Rust|Elm>"),
        "{rawr}"
    );
}

/// iced's changelog: `markdown::view<'a>(items: &'a [Item], ..) -> impl
/// Widget<Uri, ..> + 'a` borrows the state's items for the view's lifetime,
/// and `map` and `column!` take the opaque widget. The items aren't `Clone`
/// and count their draws, so the counts show each view borrows the one
/// value of each item, while `update` changes the rest of the state. The
/// output is `cargo run`'s.
#[test]
#[ignore = "blocked: `.map(..)` takes the borrowing value by value, and a lent cell's value moves only where it implements its one trait, without arguments, through its proxy (#856); `Framed<String, Theme, Renderer>` has arguments"]
fn an_opaque_widget_borrows_a_slice_of_crate_values_for_the_views_lifetime() {
    let (rawr, cargo) = both_printed("notes.rs", "first,Reset");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view pad 0 [Reset] map md first@16 draw 1 md second@16 draw 1")
            && rawr.contains("1 message LinkClicked(\"first\")")
            && rawr.contains("2 view pad 0 [Reset] map md first@12 draw 2 md second@12 draw 2")
            && rawr.ends_with("last view pad 0 [Reset] map md first@16 draw 3 md second@16 draw 3"),
        "{rawr}"
    );
}

/// #846: `view<'a>(items: &'a [Item]) -> impl Show + 'a` keeps the items
/// borrowed for as long as its result lives, as rustc has it. The items are
/// read while it lives and pushed to once it drops, at `drop` and at the
/// end of a block. A result invariant in its lifetime (`Cell<&'a Item>`)
/// and one kept in a struct field across calls run too, and a program
/// struct lends `&self.items` (#848). An `Item` has no `Clone` and counts
/// each time it is shown, so the counts show every result borrowed the one
/// value of each item, which went back to its place after. The output is
/// `cargo run`'s.
#[test]
fn an_opaque_result_borrows_its_slice_for_as_long_as_it_lives() {
    let (rawr, cargo) = both_printed("shelf.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("picked <first> <second>")
            && rawr.contains("panel 2 [first second third more fourth]")
            && rawr.contains("shown first:6,second:6,third:3,more:2,fourth:2,fifth:0")
            && rawr.ends_with("counted first:8,second:8,third:5,more:4,fourth:4,fifth:2"),
        "{rawr}"
    );
}

/// #846: pushing to the items while a result that borrows them lives, after
/// its last use but before it drops, and moving them meanwhile, are rustc's
/// E0502 and E0505, which stop the program before anything runs, with
/// cargo's report alone.
#[test]
fn using_what_an_opaque_result_borrows_while_it_lives_is_rustcs_error() {
    let mutable = "cannot borrow `items` as mutable because it is also borrowed as immutable";
    for (variant, code, message, at) in [
        ("shelf_push.rs", "E0502", mutable, "main.rs:7:5"),
        ("shelf_dropped.rs", "E0502", mutable, "main.rs:8:5"),
        (
            "shelf_move.rs",
            "E0505",
            "cannot move out of `items` because it is borrowed",
            "main.rs:7:17",
        ),
    ] {
        let stderr = checked(variant);
        let cargo = cargo_s_report(&stderr);
        assert!(
            cargo.contains(&format!("error[{code}]: {message}")) && cargo.contains(at),
            "{variant}: {stderr}"
        );
    }
}

/// #849: a borrowing `impl Stocked<Item = String> + 'a` result of a trait
/// that can't be a trait object: a supertrait's method, a generic method at
/// two types, the associated type, the associated const through a method,
/// and a method that gives `Self`, whose result outlives the first and
/// borrows the same items. Each result says when it drops, and the items
/// count each show, so the output, which is `cargo run`'s, shows each
/// result dropped where rustc drops it and borrowed the one value of each
/// item.
#[test]
fn an_opaque_result_of_a_trait_that_cant_be_an_object_runs_through_its_proxy() {
    let (rawr, cargo) = both_printed("stock.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("tag n3 73")
            && rawr.contains("again 1[second third] second\ndrop 0\nstill 2[third]\ndrop 2")
            && rawr.ends_with("drop 1\npushed first:1,second:2,third:2,fourth:0"),
        "{rawr}"
    );
}

/// #849: a result that `again(&self) -> Self` gives borrows the items the
/// first borrowed, after the first drops: pushing to them while it lives is
/// rustc's E0502, which stops the program before anything runs, with
/// cargo's report alone.
#[test]
fn a_result_a_method_gives_as_self_keeps_the_items_borrowed() {
    let stderr = checked("stock_again.rs");
    let cargo = cargo_s_report(&stderr);
    assert!(
        cargo.contains(
            "error[E0502]: cannot borrow `items` as mutable because it is also borrowed as immutable"
        ) && cargo.contains("main.rs:10:5"),
        "{stderr}"
    );
}

/// #856: a crate function that takes a borrowing result by value,
/// `wrap(shown: impl Show) -> impl Show`, gives a result that keeps the
/// items borrowed for as long as it lives, as rustc has it: wrapped once,
/// wrapped again, moved out of a binding, and in a block. The counts show
/// every show read the one value of each item. The output is `cargo run`'s.
#[test]
fn a_crate_call_takes_a_borrowing_result_by_value() {
    let (rawr, cargo) = both_printed("shelf_wrap.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("twice (([first second]))")
            && rawr.contains("scoped (<first>) (<second>)")
            && rawr.ends_with("counted first:4,second:4,third:1,fourth:0,fifth:0"),
        "{rawr}"
    );
}

/// #1997: a crate call takes by value a borrowing result whose trait has a
/// type argument and a supertrait, `tally(rack: impl Rack<u32>)` of
/// `rack(&items)`, whose `Rack<u32>: Labeled` has `notes<'a>(&'a mut self,
/// marks: &'a mut Vec<T>) -> Vec<Note<'a, T>>`, as iced's
/// `UserInterface::build` takes integration's `controls.view()`. The
/// program calls a method of the result before the call takes it. The
/// output is `cargo run`'s.
#[test]
fn a_crate_call_takes_a_borrowing_result_of_a_trait_with_arguments_and_a_supertrait() {
    let (rawr, cargo) = both_printed("rack.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("tally shelf of 2 marked 2 [shelf:1 shelf:11]")
            && rawr.ends_with("names first:3,second:3,third:0"),
        "{rawr}"
    );
}

/// #2001: a program's impl of a crate trait whose `fn palette(&self) ->
/// &Palette` gives a crate value the program holds, by a field that
/// borrows it or by one that owns it, as markdown's `Viewer::theme` gives
/// `self.theme`: native code reads the value where it is, the same place
/// on each call, and the program changes it `&mut` once the borrow ends.
/// The output is `cargo run`'s.
#[test]
fn a_script_impl_gives_native_code_a_reference_to_a_crate_value_it_holds() {
    let (rawr, cargo) = both_printed("styled.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "lent dusk true\nagain noon true\nowned dawn true");
}

/// #2099: a method call on a value of a script function's `impl Tune`
/// result sees only `Tune`'s methods, as rustc does, so `notes()` is
/// `Tune::notes(&self)` and not the hidden `Tuner`'s inherent builder
/// `notes(self, ..)` of the same name, by value and through a reference.
/// A generic function's `Open::open(open, ..)?` and `Sheet::write(&mut
/// sheet, ..)?`, as a derived serializer writes them, call the crate
/// type's own impl members, whose outputs are at the impl's types. The
/// output is `cargo run`'s.
#[test]
fn a_method_of_an_opaque_result_is_its_bound_s_and_not_the_hidden_type_s() {
    let (rawr, cargo) = both_printed("tuned.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "by value [\"do\", \"re\"]\nlent 2 do-re over silence\nrebuilt [\"mi\"] mi over silence\n\
         Ok(\"notes: do: re\") Err(\"empty\")"
    );
}

/// #2099: a value of a script function's `impl Tune` whose hidden type is
/// the program's own, with inherent namesakes of `Tune`'s methods (a
/// builder of another arity and a `name` of the trait method's shape),
/// sees only `Tune`'s methods, by value and through a reference, and
/// `Tune::name(&own)` calls the program's impl over the inherent `name`.
/// The output is `cargo run`'s.
#[test]
fn a_method_of_an_opaque_result_of_a_program_type_is_its_bound_s() {
    let (rawr, cargo) = both_printed("scale.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "hidden [\"do\", \"re\"] scale of 2\nlent 2 scale of 2\nown inherent scale of 1"
    );
}

/// #2102: a crate trait's `&self` method that lends a slice of a type
/// naming the trait's associated types, on a script function's `impl
/// Staged` result, lends the slice in place though its elements don't
/// clone and hold the program's own `Board`, and an element `find` gives
/// crosses back as `Option<&Stage<..>>`.
/// In a macro's body, whose tokens share one position, only the member of
/// the `impl Staged` value is the trait's. A bound naming the associated
/// types, `impl Staged<State = u32, Note = String>`, fixes the hidden
/// type's literal and notes (#2106). The output is `cargo run`'s.
#[test]
fn a_trait_method_lends_a_slice_of_its_associated_types_in_place() {
    let (rawr, cargo) = both_printed("staged.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "stages 2\nfound Some(\"full\")\nstarted (2, 2)\nmissing (1, 2)\ncounted (2, 1)\n\
         start 4294967295 []"
    );
}

/// #2013: a program's impl of a crate trait whose method gives `impl
/// Shape<T> + 'a` gives a crate type holding another crate function's
/// opaque output, as markdown's `Viewer::code_block` gives `Hover<impl
/// Widget, ..>`. The runner's impl gives the box the value is held in,
/// which implements `Shape<u32>` and its supertrait through the boxed
/// value, the trait's argument by its default. The output is `cargo run`'s.
///
/// #2020, #2021: as markdown's `view_with(content.items(), ..)` and its
/// `Viewer::code_block`, a crate call whose output keeps a slice a crate
/// method lent takes that slice where it is, and the impl's crate value
/// that borrows what it was given (`traced(label)`) joins a region's value
/// (`caption(label)`) in one call.
///
/// #2022: as markdown's `Viewer::code_block(.., lines: &'a [Text])` calls
/// `code_block(self, settings, lines, Message::LinkClicked)`, a crate call
/// in the impl whose output keeps the slice native code lent the impl, and
/// that takes the impl's value and a function, gives a value that keeps the
/// slice where native code lent it.
#[test]
fn a_script_impl_gives_a_crate_type_holding_an_opaque_type_as_its_trait_s_opaque_output() {
    let (rawr, cargo) = both_printed("framing.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "square framed 10 [\"side\", \"oak\"]\nsquare framed 26 [\"side\", \"oak\"]\n[\"beam\", \"post\"]: trace framed 5 [\"plan\", \"plan\"]; lined #beam #post framed 5 [\"beam\", \"post\", \"oak\"]"
    );
}

/// #1987, #1988, #1985: what iced's tour and gallery hand iced and tokio. A
/// crate's `impl Into<String>` takes a unit enum by the program's own
/// `impl From<Language> for String`; `FromIterator::from_iter<T:
/// IntoIterator<Item = Span>>` takes an array of spans; and a `Send`
/// closure run on another thread reads the crate value it captured. The
/// output is `cargo run`'s.
#[test]
fn a_crate_takes_a_program_conversion_a_collected_line_and_a_closure_off_thread() {
    let (rawr, cargo) = both_printed("handed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "[Rust] [Elm]\ntrunk\n12");
}

/// #1957, #1986: a script future polled on a thread of its own, as a tokio
/// worker polls pokedex's `Pokemon::search()`, gives its output with the
/// crate values it made there to the function that maps it, as
/// `Task::perform(future, Message::PokemonFound)` does, and the program
/// reads them on its own thread. The output is `cargo run`'s.
#[test]
fn a_future_s_output_brings_the_crate_values_it_made_off_thread() {
    let (rawr, cargo) = both_printed("searched.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "found [1, 2, 3]\nfault Empty\nfound [1, 2, 3, 4, 5]");
}

/// #856: pushing to the items while a wrapped result that borrows them
/// lives is rustc's E0502, which stops the program before anything runs,
/// with cargo's report alone.
#[test]
fn using_what_a_wrapped_result_borrows_while_it_lives_is_rustcs_error() {
    let stderr = checked("shelf_wrap_push.rs");
    let cargo = cargo_s_report(&stderr);
    assert!(
        cargo.contains(
            "error[E0502]: cannot borrow `items` as mutable because it is also borrowed as immutable"
        ) && cargo.contains("main.rs:7:5"),
        "{stderr}"
    );
}

/// #851: a function in a module nested under a module the program imports,
/// `b::c::f` after `use events::nested::b`, at any depth and through a
/// re-export of the module, as iced's `operation::scrollable::snap_to` is
/// reached. The output is `cargo run`'s.
#[test]
fn a_function_in_a_module_nested_under_an_imported_module_runs() {
    let (rawr, cargo) = both_printed("nested.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "f 2\ng deep\nthrough 42\ndeeper deep\ncount 10 11");
}

/// `rawr-import check` of a lane of the fixture with `variant` as its
/// `main.rs`, which fails: its stderr.
fn checked(variant: &str) -> String {
    checked_in(&lane(Some(variant)))
}

/// `rawr-import check` of a lane of the fixture with `variant` as its
/// `main.rs`, which passes.
fn passes_check(variant: &str) {
    let root = lane(Some(variant));
    let check = crate::support::rawr_import()
        .arg("check")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}

/// `rawr-import check` of a lane of the fixture with `variant` as its
/// `main.rs`, which fails with rustc's `code`, as `cargo build` of the
/// same lane does: rawr's stderr.
fn rejected_as_cargo(variant: &str, code: &str) -> String {
    let root = lane(Some(variant));
    let stderr = checked_in(&root);
    let build = Command::new("cargo")
        .args(["build", "-q"])
        .current_dir(&*root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .output()
        .unwrap();
    let rustc = String::from_utf8_lossy(&build.stderr);
    let error = format!("error[{code}]");
    assert!(!build.status.success() && rustc.contains(&error), "{rustc}");
    assert!(stderr.contains(&error), "{stderr}\nrustc:\n{rustc}");
    stderr
}

/// `rawr-import check` of the project at `root`, as `checked` gives it.
fn checked_in(root: &std::path::Path) -> String {
    let check = crate::support::rawr_import()
        .arg("check")
        .arg(root)
        .env("RAWR_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&check.stderr).into_owned();
    assert!(!check.status.success(), "{stderr}");
    stderr
}

/// iced's canvas examples: the program's own type implements the crate's
/// `canvas::Program`, and `canvas(self)` takes the view's `&self`. The
/// crate calls the impl's `draw` back while it lays the view out, lending
/// it a pen and a theme whose methods it calls, and its `update` while it
/// handles a press, with a script state lent `&mut` and an event it
/// matches. A script color crosses into the crate's `impl Into<Color>`
/// through the script's `impl From<Shade> for Color`, as lazy's does. The
/// output is `cargo run`'s.
#[test]
fn a_script_impl_of_a_crate_trait_is_called_back_by_the_crate() {
    let (rawr, cargo) = both_printed("program.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view canvas[primary plain 0#1, primary 40x30 after 0 rgb(10, 20, 30)#2]")
            && rawr.contains(
                "pressed Increment: canvas[primary plain 0#1, primary 40x30 after 1 rgb(10, 20, 30)#2]"
            )
            && rawr.contains("1 message Pressed(\"Increment\")")
            && rawr.contains(
                "last view canvas[primary plain 36#1, primary 40x30 after 0 rgb(10, 20, 30)#2]"
            ),
        "{rawr}"
    );
}

/// game_of_life's `self.grid.update(message)`: the program's type has an
/// inherent `update(&mut self, message)` and implements the crate's
/// `canvas::Program`, whose `update` takes four arguments. The trait is
/// not in scope at the call, so the call is the inherent function, as
/// rustc's probe finds it. The output is `cargo run`'s.
#[test]
fn an_inherent_method_before_a_crate_trait_method_out_of_scope() {
    let (rawr, cargo) = both_printed("inherent.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("presses 9"), "{rawr}");
}

#[test]
fn native_trait_callbacks_preserve_builtin_result_signatures_and_variants() {
    let (rawr, cargo) = both_printed("results.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "check Ok(()) Err(\"check\")\nvalue Ok(17) Err(\"value\")\necho Ok(23) Err(\"input\")"
    );
}

/// A crate's `-> !` functions cross: a call of one is a value of whatever
/// type its place takes, in an `if` or `match` arm and a `let .. else`,
/// and `finish` ends the process with its code, as `std::process::exit`
/// does. The output is `cargo run`'s.
#[test]
fn a_crate_function_returning_never_is_a_value_of_any_type() {
    let (rawr, cargo) = both_printed("diverging.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "3\n2 5\nfinishing");
}

/// A match binds a crate variant's fields without `Clone` as rustc does
/// (#678): by value, also below a `Result`'s `Err`, it moves a `Door` and
/// an `io::Error` out, so a consuming method and a by-value call take
/// them, and a guard reads them by reference first; through a reference it
/// lends a `Door`, so `&self` methods and `&T` parameters reach it while
/// the arm reads the matched value too, and a test of the variant reads no
/// field. Each field is read alone (#785): a pattern below a variant's
/// tests its field lent to it and moves or lends what it binds, and a
/// `Copy` field is copied beside a field without `Clone`. Through `&mut`
/// and as `ref mut` it lends a `Door` mutably (#786), so a `&mut self`
/// method changes the matched value. A field bound through a reference is
/// borrowed where it is, a `Clone` one too (#782), so a crate function sees
/// the very field the value holds, and the borrow outlives its arm (#783):
/// a function returns it, a `match` gives it to a `let`, and a `let`-`else`
/// keeps it for the statements after; `.clone()` of it is a value of its
/// own. The output is `cargo run`'s.
#[test]
fn a_match_moves_or_lends_variant_fields_without_clone() {
    let (rawr, cargo) = both_printed("matched.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, MATCHED);
}

/// `let Press::Down(door) = ..;` on a crate enum of that one variant
/// destructures it, as rustc does (#1681), while the same `let` on one
/// marked `#[non_exhaustive]` is E0005, as the driver reads the marker.
/// The output is `cargo run`'s.
#[test]
fn a_let_on_a_crate_enums_only_variant_runs_unless_non_exhaustive() {
    let (rawr, cargo) = both_printed("pressed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "down closed gate\nheld vent");
    let stderr = rejected_as_cargo("pressed_sealed.rs", "E0005");
    assert!(stderr.contains("pattern `_` not covered"), "{stderr}");
}

/// A match on a crate enum covers a variant by the literals and ranges of
/// its field's patterns, `On(true)` and `On(false)` together (#812), and a
/// match on a crate struct covers it by its fields' patterns together,
/// `Some(_)` and `None` (#1972), as rustc reads them. The output is `cargo
/// run`'s.
#[test]
fn a_match_on_crate_values_covers_them_by_the_patterns_below() {
    let (rawr, cargo) = both_printed("patterned.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "on off below zero above none\nsome on some off empty");
}

/// What `matched.rs` prints, as `cargo run` does.
const MATCHED: &str = "ok 4\nclosed vent\nfailed\n\
                       door door door open\nclosed door\nfailed\n3 consumed refused\n\
                       gate closed gate\nclosed hatch\nidle\n\
                       below closed cellar\ntried 4 attempts\nquiet\n2 counted\n\
                       above door attic\nagain failed\nbarn 5\n6\n7 by value\n\
                       deck door deck open\nstoop door stoop open\nclosed terrace\nbarn 3\n\
                       kept true\ndoor kept open\nloft door loft\n\
                       Tag { label: \"blue\" } blue true\nblue true\nblue true false\ntrue";

/// #893: a program runs in a project as it would in a fresh one after
/// another program ran there. The first program's `column!` reaches the
/// crate through its macros' `$crate`, so the project's remembered demand
/// keeps the crate's types at their hidden paths too. The next program's
/// values of those types are the types a crate signature or adapter names
/// at their public paths, as rustc has them, and a crate method that gives
/// an opaque receiver's own type keeps what the receiver keeps.
#[test]
fn a_program_runs_as_it_would_fresh_after_another_ran_in_its_project() {
    let root = lane(None);
    assert_eq!(
        printed_in(&root),
        format!("title crossing::Counter\n{EVENTS}")
    );
    let replace = |variant: &str| {
        fs::write(
            root.join("src/main.rs"),
            CROSSING.read(&format!("variants/{variant}")),
        )
        .unwrap();
    };
    replace("matched.rs");
    assert_eq!(printed_in(&root), MATCHED);
    replace("stock_again.rs");
    let stderr = checked_in(&root);
    assert!(
        cargo_s_report(&stderr).contains(
            "error[E0502]: cannot borrow `items` as mutable because it is also borrowed as immutable"
        ),
        "{stderr}"
    );
}

/// iced's `keyboard::Key<C = SmolStr>`: an enum whose every type parameter
/// has a default is matched below a variant that names it without
/// arguments, as modal's `KeyPressed { key: Key::Named(Named::Tab), .. }`,
/// and made at the instance its use infers, its default where nothing else
/// fixes it. The output is `cargo run`'s.
#[test]
fn an_enum_with_defaulted_parameters_is_matched_and_made() {
    let (rawr, cargo) = both_printed("keys.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "back\nforward\nclose\ntyped a\nother\nother\nNamed(Escape)\nup up down"
    );
}

/// iced's layout: a crate closure takes a key press whose fields hold an
/// `Option` of the key's defaulted text type, destructured by value with a
/// literal field and `..`. Each crate value below a variant's fields, an
/// `Option`'s too, has its own type (#971). The output is `cargo run`'s.
#[test]
fn a_variants_optional_crate_field_has_its_own_type() {
    let (rawr, cargo) = both_printed("typed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[\"character A\", \"escape\"]\n[Some(\"A\"), None, None]"
    );
}

/// iced's layout: each example is a `fn() -> Element<'static, Message>` in
/// a constant table, called through its pointer by the view. One makes a
/// `column![..]`, sets its padding and boxes it, as layout's `column_`
/// does (#971). The output is `cargo run`'s.
#[test]
fn a_column_an_example_pointer_boxes_is_shown() {
    let (rawr, cargo) = both_printed("examples.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("pad 40 A column can be used to@"), "{rawr}");
}

/// iced's bezier_tool: a `Copy` cursor's by-value method gives an `Option`
/// of a point whose coordinate type has a default, read directly, through
/// `?` and in a closure native code calls with the cursor. The point has
/// the output's type. The output is `cargo run`'s.
#[test]
fn a_by_value_methods_optional_crate_output_has_its_type() {
    let (rawr, cargo) = both_printed("cursor.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "5 10\nSome(Point { x: 10.0, y: 10.0 })\nNone\nSome(15.0)"
    );
}

/// String-like generics follow their bound, not their spelling (#713): `S:
/// Into<String>` takes what `impl Into<String>` takes, and `AsRef<str>`,
/// `AsRef<Path>`, `Into<PathBuf>`, `AsRef<[u8]>` and `ToString` take a
/// literal, a `String`, a borrow of one, a `PathBuf` and a borrow of one,
/// as std's impls for them say. The output is `cargo run`'s.
#[test]
fn string_like_generics_take_what_their_bounds_impls_take() {
    let (rawr, cargo) = both_printed("named.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("spelled Grace\nspelled Ada\n5 4 4\nopened icon.png in assets\nopened inter.ttf in assets/fonts"),
        "{rawr}"
    );
}

/// iced's editor (#1713): a crate's `impl From<Picked> for PathBuf`, as
/// rfd's `From<FileHandle>`, is an impl of a std trait for a std type
/// Rawr's std holds, seen as rustc sees it: a program function's and
/// method's `impl Into<PathBuf>`, compiled at each caller's type, and the
/// crate's take a `Picked` and a literal, and `.into()` into a `PathBuf`
/// and `PathBuf::from` call the crate's impl. A value of the generic's
/// type that reaches `.into()` by another binding and a tuple converts by
/// the bound too (#1720). The output is `cargo run`'s.
#[test]
fn a_crates_from_impl_for_a_held_std_type_is_callable() {
    let (rawr, cargo) = both_printed("picked.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "loaded picked/a.txt\nloaded b.txt\npicked/c.txt\npicked/d.txt\npicked/e/owned\n\
         docs opened picked/f.txt\ndocs opened g.txt\nmoved picked/h.txt\nmoved i.txt"
    );
}

/// A crate generic's parameter that appears only inside an argument's
/// bound, as `L` of `rich(impl AsRef<[Span<'a, L>]>)`, is the one std's or
/// the crate's impl of the bound for the argument's type gives: a `Vec`, an
/// array, a slice, through `AsRef`, `Borrow`, `IntoIterator` and a crate
/// trait, in a function and a method; and a function a `use` names takes a
/// turbofish, as `span::<()>("e")`. The output is `cargo run`'s.
#[test]
fn a_crate_generics_parameter_is_inferred_through_an_arguments_bound() {
    let (rawr, cargo) = both_printed("spans.rs", "");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("rich a|b at 13\nrich c|d at 16"), "{rawr}");
}

/// image's `ImageBuffer::from_fn(w, h, |x, y| ..)`: an `FnMut` with no
/// `'static` bound is borrowed for the call, so the closure changes what
/// it captures and the program reads the change after, and function
/// pointers of none, two and three inputs take script functions (#715),
/// and so does one that borrows its input, `fn(&Grid) -> String` (#966).
/// A borrowed tuple that holds borrows, as log's `&(&str, &'static str,
/// &'static Location)`, is lent as rustc lends it (#1559). A
/// `#[track_caller]` function's `&'static Location` is the program's call,
/// and crosses back as the `'static` borrow it was (#1560). A `&str` inside
/// a borrowed value's type argument, as wgpu's `&DeviceDescriptor<'_>`
/// holds, is lent for the call (#1953), and a builder holds a borrow of a
/// `?Sized` key, as iced's `Sensor::key_ref` does (#801). A closure takes a
/// trait object lent for the call, as iced's `window::run` lends `&dyn
/// Window` (#28), and a builder keeps a borrow of a static or of the
/// program's value in `Self`, as loading_spinners' `Linear::easing` does
/// (#610). A function or closure, borrowed or boxed, is a crate trait's
/// object through the crate's impl of the trait for every callable, and a
/// script impl gives a borrowed function as one, as iced's markdown gives
/// `&Code::highlight` as a `&dyn Highlighter<Code>` (#1981). The output is
/// `cargo run`'s.
#[test]
fn a_non_static_fn_mut_and_function_pointers_of_any_arity_run() {
    let (rawr, cargo) = both_printed("grid.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "4x3 after 12 calls\n0 31 22\n12 seen, 64 at (3, 2)\nsum 384\n123 7\ngrid 4x3\nevents grid:7\nlocated src/main.rs:56:40\nrequested 5\nkeyed \"north\" 5\nscreen 640\nscaled 5 10 15\nstyled 106 106 104\ntones 11 19"
    );
}

#[test]
fn native_sequence_callbacks_retain_mutations_ownership_and_unwind_history() {
    let (rawr, cargo) = both_printed("sequences.rs", "");
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("local len=1 drops=0 capacity=8 allocation=true"),
        "{rawr}"
    );
    assert!(rawr.contains("local final-drops=1"), "{rawr}");
    assert!(
        rawr.contains(
            "counted mode=0 values=[1, 2, 3] clones=0 drops=0 capacity=6 allocation=true"
        ),
        "{rawr}"
    );
    assert!(
        rawr.contains("counted mode=3 values=[1, 2, 3] clones=1 drops=1"),
        "{rawr}"
    );
    assert!(
        rawr.contains("slot values=[\"entry-slot\", \"slot call\"] cap=12 vector=true string=true"),
        "{rawr}"
    );
    assert!(
        rawr.contains(
            "mode=8 values=[\"native-native\", \"native call\"] cap=16 vector=true string=true"
        ),
        "{rawr}"
    );
    assert!(
        rawr.contains(
            "closure values=[\"entry-closure\", \"closure call\"] cap=12 vector=true string=true"
        ),
        "{rawr}"
    );
}

/// An `Rc` or `Arc` of a crate's type crosses as the crate's own pointer
/// (#775): one the crate gives keeps the copy the crate holds in its count
/// and is `ptr_eq` to another of the same allocation; an `Arc` taken by
/// value sees rawr's other pointers in its count; one passed and given
/// back is the same pointer; and one the program makes with `Arc::new`
/// becomes the crate's pointer the first time it crosses. Its value's
/// methods run through `Deref`. The output is `cargo run`'s.
#[test]
fn an_arc_of_a_crate_value_crosses_as_the_crates_own_pointer() {
    let (rawr, cargo) = both_printed("pointers.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "shared 3 true shared\nmade 2 true\nkept true 2 2\nlevel 2\n\
         after 1 Config { name: \"made\", level: 2 }\nown true 2\nheld 3\n\
         back true 2 own\nnode leaf node leaf\nholders 3\ndropped 1"
    );
}

/// std's maps and sets in a crate's signature are rawr's (#777): a
/// `&HashMap` and a `&BTreeMap` of crate values without `Clone` lend each
/// value to the call and keep it after, a `&HashSet` of strings and a
/// `HashMap` by value are made from rawr's, and a `BTreeMap`, a `HashMap`
/// of crate values, a `BTreeSet` and a `HashSet` given back are rawr's,
/// in key order. The output is `cargo run`'s.
#[test]
fn maps_and_sets_cross_as_rawrs_keyed_collections() {
    let (rawr, cargo) = both_printed("keyed.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "total 7\nkept 3 2\ncheapest nib nib\nprices {\"a\": 1, \"b\": 2}\n\
         catalog [\"cup\", \"mug\"] 5\ntags 8\nevens {0, 2, 4, 6}\n\
         letters ['a', 'b', 'c']\ninvert {1: \"one\", 2: \"two\"}"
    );
}

/// A crate type's derived `Ord` keys a `BTreeMap` in the crate's order,
/// not its hash's (#363), and a method that gives the same enum at a type
/// borrowing its receiver, as iced's `Key::as_ref(&self) -> Key<&str>`,
/// is matched at that type, a `&str` literal against the borrowed
/// character (#345). The output is `cargo run`'s.
#[test]
fn a_crate_order_keys_a_btree_map_and_a_borrowed_instance_matches() {
    let (rawr, cargo) = both_printed("ordered.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "windows [\"third\", \"second\", \"first\"]\nfirst Id(8) third\n\
         Some(\"toggle\")\nSome(\"reset\")\nother q\nNone\nNone\nNone"
    );
}

/// std's types in a crate's signature are its own in every position (D711
/// step 5, #707): a tuple taken and given, `&String`, `&Vec<T>`,
/// `Range<usize>` taken and given, `&Path` and a `Box<i64>` taken, given
/// and passed back. A crate type's std trait impls are demanded like its
/// own trait's (#709): `Index` through `grid[2]`, and `FromStr` through
/// `.parse::<Coords>()` and a `parse()` whose target a later annotation
/// fixes. The output is `cargo run`'s.
#[test]
fn std_types_cross_in_every_position_and_std_trait_impls_are_demanded() {
    let (rawr, cargo) = both_printed("signatures.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "area 12\nswap (\"one\", 1)\nshout HI\ncount 2 total 6\nspan 5 halves 0..5\n\
         stem file\nboxed 8 unbox 6\nrebox 9\n\
         parsed Coords { x: 1, y: 2 } 3 false\nrefused Err(\"no comma in 12\")\ngrid 20 30"
    );
}

/// An edit to the body of a script impl's function, which native code calls
/// through the proxy, takes effect at its next call, in the same process
/// with the state kept.
#[test]
fn an_edit_to_a_script_impl_takes_effect_at_its_next_call() {
    let root = lane(Some("program.rs"));
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
        ],
    );
    let pid = run.until(|line| line.starts_with("pid "));
    run.until(|line| line.starts_with("3 view canvas[primary plain 18#1"));

    let text = fs::read_to_string(&main).unwrap();
    let written = "pen.stroke(&format!(\"{} {}\", theme.name(), self.presses)),";
    assert!(text.contains(written), "{text}");
    fs::write(
        &main,
        text.replace(
            written,
            "pen.stroke(&format!(\"{} {} edited\", theme.name(), self.presses)),",
        ),
    )
    .unwrap();
    // The presses go on from where they were: the state was kept. A save
    // that keeps the previous generation fails at once, and one that has
    // not swapped by the program's 1000th event fails there, not after
    // its last.
    let edited = run.until_unless(
        |line| line.contains(" edited#1"),
        |line| line.contains("previous build still running") || line.starts_with("1000 view "),
    );
    let presses = edited
        .split("plain ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .and_then(|presses| presses.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("{edited}"));
    assert!(presses > 18, "{}", run.seen.join("\n"));
    let seen = run.seen.join("\n");
    assert!(!seen.contains("restarting"), "{seen}");
    assert_eq!(
        run.seen
            .iter()
            .filter(|line| line.starts_with("pid "))
            .count(),
        1,
        "{seen}"
    );
    assert!(run.seen.contains(&pid));

    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// A save that changes the associated type of a program impl that a crate
/// loop run from source reads, as iced's `run` holds the program's
/// `Program::Message`, restarts the program with one line that names the
/// loop: the live frame's lowering changed, and a frame runs on only in
/// the body it started in (D1141.2). The loop runs from source from the
/// start, as it takes the program's own `show`.
#[test]
fn a_save_that_changes_an_associated_type_a_live_crate_loop_reads_restarts() {
    let root = lane(Some("pumped.rs"));
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
        ],
    );
    let pid = run.until(|line| line.starts_with("pid "));
    run.until(|line| line == "3 unit 3");

    let text = fs::read_to_string(&main).unwrap();
    let written =
        "    type Unit = i64;\n\n    fn next(&mut self, step: i64) -> i64 {\n        step\n    }";
    let shown = "fn show(unit: &i64) -> String {";
    assert!(text.contains(written) && text.contains(shown), "{text}");
    fs::write(
        &main,
        text.replace(
            written,
            "    type Unit = String;\n\n    fn next(&mut self, step: i64) -> String {\n        \
             format!(\"s{step}\")\n    }",
        )
        .replace(shown, "fn show(unit: &String) -> String {"),
    )
    .unwrap();
    run.until_unless(
        |line| line.starts_with("pid ") && *line != pid,
        |line| line.starts_with("1000 unit "),
    );
    run.until(|line| line == "1 unit s1");
    let seen = run.seen.join("\n");
    assert_eq!(seen.matches("changed its lowering").count(), 1, "{seen}");

    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// A save that changes a script impl's shape, here a function it adds to
/// override the trait's provided `update` with no native use of its own,
/// reaches native code: it calls the new function, not the provided one
/// the running build was written with (#326).
#[test]
fn an_edit_to_a_script_impls_shape_reaches_native_code() {
    let program = CROSSING.read("variants/program.rs");
    let update = "    fn update(&self, state: &mut Self::State, event: &Event, bounds: Bounds) -> Option<Message> {\n        state.count += 1;\n        match event {\n            Event::Pressed(label) if bounds.area() > 0 => Some(Message::Pressed(label.clone())),\n            Event::Pressed(_) => None,\n        }\n    }\n\n";
    assert!(program.contains(update), "{program}");
    let root = CROSSING.lease(&[("src/main.rs", &program.replace(update, ""))]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("600")),
            ("EVENTS_STOP", root.join("stop")),
        ],
    );
    // The presses a `N view canvas[primary plain P#..` line shows.
    let presses = |line: &str| {
        line.split_once(" view canvas[primary plain ")
            .and_then(|(_, rest)| rest.split(['#', ' ']).next())
            .and_then(|presses| presses.parse::<i64>().ok())
    };
    let before = run.until(|line| line.starts_with("3 view canvas["));
    assert_eq!(presses(&before), Some(0), "{}", run.seen.join("\n"));

    // Each press now gives a message of five letters, through no native
    // use the running build lacks.
    let pressing = "    fn update(&self, state: &mut Self::State, _event: &Event, _bounds: Bounds) -> Option<Message> {\n        state.count += 1;\n        Some(Message::Pressed(\"press\".to_owned()))\n    }\n\n";
    fs::write(&main, program.replace(update, pressing)).unwrap();
    let pressed = run.until(|line| presses(line).is_some_and(|presses| presses > 0));
    assert!(presses(&pressed) > Some(0), "{}", run.seen.join("\n"));

    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// `event` and the count a `N view count X` line shows.
fn parse(line: &str) -> Option<(i64, i64)> {
    let (event, count) = line.split_once(" view count ")?;
    Some((event.trim().parse().ok()?, count.trim().parse().ok()?))
}

#[test]
fn a_body_edit_takes_effect_at_the_next_event_with_the_state_kept() {
    let root = lane(None);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
        ],
    );
    let pid = run.until(|line| line.starts_with("pid "));
    let before = run.until(|line| parse(line).is_some_and(|(_, count)| count >= 3));
    let (_, kept) = parse(&before).unwrap();

    let text = fs::read_to_string(&main).unwrap();
    assert!(text.contains("counter.value += 1;"), "{text}");
    fs::write(
        &main,
        text.replace("counter.value += 1;", "counter.value += 10;"),
    )
    .unwrap();
    // The next events count by ten from where the state was.
    let previous = std::cell::Cell::new(None::<i64>);
    run.until(|line| {
        let Some((_, count)) = parse(line) else {
            return false;
        };
        let stepped = previous
            .get()
            .is_some_and(|previous| count - previous == 10);
        previous.set(Some(count));
        stepped
    });
    let counts = run
        .seen
        .iter()
        .filter_map(|line| parse(line))
        .map(|(_, count)| count)
        .collect::<Vec<_>>();
    let jump = counts
        .windows(2)
        .position(|pair| pair[1] - pair[0] == 10)
        .unwrap_or_else(|| panic!("{}", run.seen.join("\n")));
    // The state was kept: the count went on from where it was.
    assert!(counts[jump] >= kept, "{}", run.seen.join("\n"));
    assert!(
        counts[..=jump]
            .windows(2)
            .all(|pair| pair[1] - pair[0] == 1),
        "{}",
        run.seen.join("\n")
    );
    let seen = run.seen.join("\n");
    assert!(!seen.contains("restarting"), "{seen}");
    assert_eq!(
        run.seen
            .iter()
            .filter(|line| line.starts_with("pid "))
            .count(),
        1,
        "{seen}"
    );
    assert!(run.seen.contains(&pid));

    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// The state a native generic `run` holds as `S` takes each save's fields
/// in place (#2026): a new field, read by the new code at its `Default`, the
/// fields in another order, and the new field removed again. The count goes
/// on from where it was in one process, each save says what it kept, and
/// the last source prints what `cargo run` prints.
#[test]
fn the_state_a_native_run_holds_keeps_its_count_as_its_fields_change() {
    let root = lane(None);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
        ],
    );
    let pid = run.until(|line| line.starts_with("pid "));
    run.until(|line| parse(line).is_some_and(|(_, count)| count >= 3));

    let save = |from: &[(&str, &str)]| {
        let mut text = fs::read_to_string(&main).unwrap();
        for (from, to) in from {
            assert!(text.contains(from), "{from}\n{text}");
            text = text.replace(from, to);
        }
        fs::write(&main, text).unwrap();
    };
    // Waits for an event that counts by `step`, after the last one seen.
    let previous = std::cell::Cell::new(None::<i64>);
    let counted = |run: &mut crate::support::Run, step: i64| {
        run.until(|line| {
            let Some((_, count)) = parse(line) else {
                return false;
            };
            let stepped = previous
                .get()
                .is_some_and(|previous| count - previous == step);
            previous.set(Some(count));
            stepped
        });
    };

    // A new field: its first step is 10 from its `Default` of 0.
    save(&[
        (
            "    label: String,\n}",
            "    label: String,\n    step: i64,\n}",
        ),
        (
            "counter.value += 1;",
            "counter.value += 10 + counter.step;\n            counter.step += 1;",
        ),
    ]);
    counted(&mut run, 10);
    // The fields in another order.
    save(&[
        (
            "    value: i64,\n    label: String,\n    step: i64,\n",
            "    step: i64,\n    label: String,\n    value: i64,\n",
        ),
        (
            "counter.value += 10 + counter.step;\n            counter.step += 1;",
            "counter.value += 100;",
        ),
    ]);
    counted(&mut run, 100);
    // The new field removed, and the fixture's own step.
    save(&[
        ("    step: i64,\n", ""),
        ("counter.value += 100;", "counter.value += 1;"),
    ]);
    counted(&mut run, 1);

    fs::write(root.join("stop"), "").unwrap();
    let status = run.wait();
    let seen = run.seen.join("\n");
    assert!(status.success(), "{seen}");
    // The count went up at each event: the state was kept.
    let counts = run
        .seen
        .iter()
        .filter_map(|line| parse(line))
        .map(|(_, count)| count)
        .collect::<Vec<_>>();
    assert!(counts.windows(2).all(|pair| pair[1] > pair[0]), "{seen}");
    assert!(!seen.contains("restarting"), "{seen}");
    assert_eq!(
        run.seen
            .iter()
            .filter(|line| line.starts_with("pid "))
            .count(),
        1,
        "{seen}"
    );
    assert!(run.seen.contains(&pid));
    let kept = run
        .seen
        .iter()
        .filter_map(|line| line.strip_prefix("stderr: rawr: "))
        .filter(|line| line.ends_with("state kept"))
        .collect::<Vec<_>>();
    assert_eq!(
        kept,
        [
            "`Counter` gained `step` (default), state kept",
            "`Counter` reordered its fields, state kept",
            "`Counter` dropped `step`, state kept",
        ],
        "{seen}"
    );
    assert_eq!(
        printed_in(&root),
        format!("title crossing::Counter\n{EVENTS}")
    );
}

/// A save that first names a crate's module through a `use` that binds a
/// function of the same name, as `use iced::widget::button;` binds both
/// and `.style(button::success)` names the module's item, in a view whose
/// `impl Widget` output is revealed from its body, takes effect as a fresh
/// start of the same text runs it: the running build never asked for the
/// module, so the path is a miss against native code (#2004).
#[test]
fn a_save_that_first_names_a_module_beside_a_function_of_its_name_takes_effect() {
    let text = CROSSING.read("variants/counter.rs");
    let pressed = "button(\"Increment\").on_press(Message::Increment)";
    assert!(text.contains(pressed), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    // A save that fails says so in the events, which ends the wait.
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));

    let idle = format!("{pressed}.pressing(button::idle)");
    fs::write(&main, text.replace(pressed, &idle)).unwrap();
    // The button takes no more presses: two views in a row show the same.
    let previous = std::cell::RefCell::new(None::<String>);
    run.until(|line| {
        let Some((_, shown)) = line.split_once(" view ") else {
            return false;
        };
        previous.replace(Some(shown.to_owned())).as_deref() == Some(shown)
    });

    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// A save that first calls a crate's macro whose name is also a module,
/// as `use iced::color; color!(0xff0000)` beside `border::color(c)`, takes
/// effect, and prints what `cargo run` prints. The running build reached
/// the module `tint` only through the type it defines, which the program
/// names at the root, so it holds no `tint!`: the call is a miss against
/// native code, which preparation answers, never a module that is not a
/// macro.
#[test]
fn a_save_that_first_calls_a_macro_named_as_a_module_takes_effect() {
    let text = CROSSING.read("variants/tinted.rs");
    let calls = [
        (
            "use events::{outline, tint, Tint};",
            "use events::{outline, Tint};",
        ),
        (
            "let red: Tint = tint!(0xff0000);",
            "let red = Tint::default();",
        ),
        (
            "let edge = outline::tint(red).width(1);",
            "let edge = outline::wide(2);",
        ),
    ];
    let before = calls.iter().fold(text.clone(), |before, (call, earlier)| {
        assert!(before.contains(call), "{before}");
        before.replace(call, earlier)
    });
    let root = CROSSING.lease(&[("src/main.rs", &before)]);
    // A save that fails says so in the events, which ends the wait.
    let mut run = start(
        &root,
        &[
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
        ],
    );
    run.until(|line| line.starts_with("0 "));

    fs::write(root.join("src/main.rs"), &text).unwrap();
    let shown = run.until(|line| line.contains("width: 1"));
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    // The stop file is there, so each shows its line once.
    let (rawr, cargo) = both_printed_in(&root, "", &[]);
    assert_eq!(rawr, cargo);
    assert_eq!(
        shown.split_once(' ').map(|(_, shown)| shown),
        cargo.strip_prefix("0 "),
        "{}",
        run.seen.join("\n")
    );
}

/// A crate module's generic code runs from the crate's own source, with
/// no list naming the module, but `shade(impl Into<Tint>)` bumps the
/// module's private static `SHADED`, which native code holds and no other
/// crate names. A canonical copy of the crate once lent it to the body;
/// with no copy (D1197.1, D1197.7) the start fails at that use, naming
/// the static, and runs nothing.
#[test]
fn a_crate_modules_generic_code_that_names_its_private_static_fails_at_the_use() {
    let root = lane(Some("tinted_shaded.rs"));
    let run = crate::support::rawr_import()
        .arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .env_remove("EVENTS_COUNT")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("`SHADED`") && stderr.contains("tinted.rs"),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

/// A crate's private method holds a static counter, as iced_core's
/// `image::Id::unique` holds `NEXT_ID`. A save stamps the program's own
/// type, so the crate's generic `Stamp::new` runs the method from source,
/// and the crate's concrete `Stamp::plain` counts with it natively: both
/// count with the crate's one static, so the numbers are cargo's, one
/// sequence.
#[test]
fn a_crate_body_run_from_source_counts_with_the_crates_one_static() {
    let root = lane(Some("numbered_before.rs"));
    let saved = printed_then_saved(&root, "numbered.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert!(rawr.starts_with("ready "), "{rawr}");
    });
    assert_eq!(saved, cargo_printed(&root));
    assert!(saved.ends_with("1 2 3 4\n"), "{saved}");
}

/// A crate module's private static counts the crate's ticks, as
/// iced_widget's `combo_box` counts its states' versions in `VERSION`. A
/// save ticks the program's own type, so the crate's generic `tick` runs
/// from source, and the crate's concrete `tick_plain` and `count` use the
/// static natively: both count with the crate's one static, bound at the
/// symbol rustc exported (D1198.3), so the numbers are cargo's, one
/// sequence.
#[test]
fn a_crate_body_run_from_source_counts_with_its_modules_one_static() {
    let root = lane(Some("counted_static_before.rs"));
    let saved = printed_then_saved(&root, "counted_static.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert!(rawr.starts_with("ready "), "{rawr}");
    });
    assert_eq!(saved, cargo_printed(&root));
    assert!(saved.ends_with("1 calm#2 3 calm#4 4\n"), "{saved}");
}

/// A save to a running program that first calls a crate's generic helper
/// whose module no seed opened, inside the crate's macro, as M1's edit1
/// first calls iced's `container(..)` inside `column![..]`, grows what runs from source once and takes effect: its
/// rounds converge, each one growing the inclusion set, building the
/// runner or refusing, and none repeats its own verdict. The save changes
/// one item and leaves `main`, whose records it keeps. The output after
/// the save is `cargo run`'s of the saved text.
#[test]
fn a_save_that_first_calls_a_generic_helper_of_an_unopened_module_converges() {
    const WAITING: &str = "waiting";
    let saved_text = CROSSING.read("variants/tinted_framed.rs");
    let call = "events::shown!(events::framed(Label(\"framed\".into())))";
    assert!(saved_text.contains(call), "{saved_text}");
    let before = saved_text.replace(call, "\"unframed\".to_owned()");
    let root = CROSSING.lease(&[("src/main.rs", &before)]);
    let stop = root.join("stop");
    let mut run = start(
        &root,
        &[
            ("EVENTS_STOP", stop.clone()),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line == WAITING);
    let heard = run.seen.len();

    fs::write(root.join("src/main.rs"), &saved_text).unwrap();
    // Each round's verdicts, as it prints them before the next round's
    // load reads its seeds.
    let rounds = std::cell::RefCell::new((Vec::<Vec<String>>::new(), Vec::<String>::new()));
    run.until_unless(
        |line| line == WAITING,
        |line| {
            let (done, round) = &mut *rounds.borrow_mut();
            if line.contains("run from source next round") {
                round.push(line.to_owned());
            } else if line.contains(" seeds include ") && !round.is_empty() {
                let verdicts = std::mem::take(round);
                if done.contains(&verdicts) {
                    return true;
                }
                done.push(verdicts);
            }
            false
        },
    );
    let saved = run.seen[heard..]
        .iter()
        .filter(|line| !line.starts_with("stderr: ") && *line != WAITING)
        .fold(String::new(), |text, line| text + line.as_str() + "\n");
    fs::write(&stop, "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let _ = fs::remove_file(&stop);
    let cargo = cargo_printed(&root);
    assert_eq!(
        saved,
        cargo.replace("waiting\n", ""),
        "{}",
        run.seen.join("\n")
    );
    assert!(saved.contains("framed"), "{saved}");
}

/// A save to a running program whose crate macro boxes a plate of the
/// crate's generic type by the path to its trait's provided method, as
/// M1's edit1's `column![container(..)]` boxes a `Container` by
/// `$crate::core::Widget::_boxed(..)`, runs the provided method from its
/// source at the plate (D1144.5): the runner holds no instance of it, so
/// its rounds grow what runs from source, each reading the records the
/// last kept (D1140.2), and the save prepares no other native build. The
/// output after the save is `cargo run`'s of the saved text.
#[test]
#[ignore = "the running program holds the plate natively, so the plate is resident and `stacked` at it is a native miss (D1152.5), which prepares while no piece supplies it (D1149.5)"]
fn a_crate_macro_boxing_a_from_source_frame_runs_the_provided_method_from_source() {
    const WAITING: &str = "waiting";
    let saved_text = CROSSING.read("variants/tinted_held.rs");
    let call = "events::stacked!(plate(Word(\"held\".into())))";
    assert!(saved_text.contains(call), "{saved_text}");
    // The running program labels the plate already, so the runner holds
    // the plate's native impl of the trait, as M1's base holds iced's
    // widgets'.
    let before = saved_text.replace(call, "events::labelled!(plate(Word(\"held\".into())))");
    let root = CROSSING.lease(&[("src/main.rs", &before)]);
    let stop = root.join("stop");
    let mut run = start(
        &root,
        &[
            ("EVENTS_STOP", stop.clone()),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line == WAITING);
    let heard = run.seen.len();

    fs::write(root.join("src/main.rs"), &saved_text).unwrap();
    run.until(|line| line == WAITING);
    let lines = &run.seen[heard..];
    let saved = lines
        .iter()
        .filter(|line| !line.starts_with("stderr: ") && *line != WAITING)
        .fold(String::new(), |text, line| text + line.as_str() + "\n");
    let uncovered = lines
        .iter()
        .filter(|line| line.contains("not covered") || line.contains("rawr: rebuilding: "))
        .collect::<Vec<_>>();
    fs::write(&stop, "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let _ = fs::remove_file(&stop);
    assert!(uncovered.is_empty(), "{}", run.seen.join("\n"));
    let cargo = cargo_printed(&root);
    assert_eq!(
        saved,
        cargo.replace("waiting\n", ""),
        "{}",
        run.seen.join("\n")
    );
    assert!(saved.contains("[_held_]"), "{saved}");
}

/// A save to a running counter that adds a padded container of text to its
/// `column![..]`, as M1's edit1 does, takes effect. `column!` boxes each
/// widget by `$crate::widgets::Widget::boxed`, whose provided body calls
/// the generic `Element::new(self)`, as iced's `Widget::_boxed` does. The
/// container is a crate type the program uses first, so it runs from
/// source from birth. `text("framed")` is a new instance of `text`, whose
/// body builds the resident `Text` with its private fields: it can't run
/// from source, so it is the build's miss, and no round opens `Element`'s
/// module for it (D1152.5). The miss prepares while no piece supplies it
/// (D1149.5, D1152.4).
#[test]
fn a_save_that_boxes_a_container_by_the_elements_constructor_takes_effect() {
    let text = CROSSING.read("variants/counter.rs");
    let imports = "use events::widgets::{button, column, text, Widget};";
    let shown = "text(self.value).size(50),";
    assert!(text.contains(imports) && text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text
        .replace(
            imports,
            "use events::widgets::{button, column, container, text, Widget};",
        )
        .replace(
            shown,
            &format!("{shown}\n            container(text(\"framed\")).padding(2),"),
        );
    fs::write(&main, saved).unwrap();
    run.until(|line| line.contains(" view ") && line.contains("container 2"));
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let opened = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("element::Element::new at") && line.ends_with(": not in the runner")
                || line.contains("widgets::element` at")
        })
        .collect::<Vec<_>>();
    assert!(opened.is_empty(), "{opened:#?}");
}

/// M1's edit1 in the fixture: a save that adds `container(text(..))
/// .padding(20)` to a `column![..]` of text and a button. `column!` boxes
/// each widget by `Widget::boxed`, whose provided body calls the generic
/// `Element::new(self)`. The container is a crate type the program uses
/// first, so it runs from source from birth and crosses as `Widget`'s
/// stand-in, while the text, the button and `Element` stay native
/// (D1152.5): the resident text and button box natively, and no round
/// opens `Element`'s module, so `Element` keeps one representation. The
/// floor holds `boxed` at the stand-in from the start, as the native
/// boxes anticipate it (D1156.3), so the save prepares no native build.
#[test]
fn a_save_that_adds_a_container_to_a_boxed_column_takes_effect() {
    let text = CROSSING.read("variants/tinted_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            container(text(\"framed\")).padding(20),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("container 20"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| line.contains("rawr: rebuilding: ") || line.contains("rawr_proxies"))
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
    // A use of the resident `Element`'s constructor is native, never one a
    // round runs from source.
    let opened = run
        .seen
        .iter()
        .filter(|line| line.contains("crate use events::widgets::element::Element::new at"))
        .filter(|line| !line.ends_with(": native") && !line.ends_with(": covered"))
        .collect::<Vec<_>>();
    assert!(opened.is_empty(), "{opened:#?}");
}

/// M1's edit1 whole in the fixture: the save's container is styled by a
/// program function, as `.style(container::rounded_box)` styles iced's,
/// beside its padding. The styled container crosses as `Widget`'s
/// stand-in as the plain one does, so the save prepares no native build
/// (D1152.4).
#[test]
fn a_save_that_adds_a_styled_container_to_a_boxed_column_takes_effect() {
    let text = CROSSING.read("variants/tinted_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            container(text(\"framed\")).padding(20).style(shade),"),
    ) + "\nfn shade(_theme: &events::Theme) -> u16 {\n    7\n}\n";
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("container 20 shade 7"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's edit1 as M1 writes it: the program names the widgets through an
/// inline module that re-exports them, as `iced::widget`
/// re-exports `iced_widget`'s. The save first uses `Container` at the
/// program's types, so it runs from source, and the program's
/// `container(..)`, `.padding(..)` and `.style(..)` are that instance's:
/// they bind the opened items through the re-export, never the native
/// ones (D1152.5).
#[test]
fn a_save_that_adds_a_container_through_a_reexporting_module_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            container(text(\"framed\")).padding(20).style(shade),"),
    ) + "\nfn shade(_theme: &events::Theme) -> u16 {\n    7\n}\n";
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("container 20 shade 7"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's edit1 to the letter: the save styles its container by
/// `container::rounded_box`, a crate function in the module of the
/// container function's name, as iced's. The container's theme is fixed
/// only by that later method call, and its content's by the column's
/// element type and the view's `impl Widget<Message>`, as rustc infers
/// them from the rest of the body (#2698).
#[test]
fn a_save_that_styles_a_container_by_a_crate_function_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            container(text(\"framed\"))\n                .padding(20)\n                \
             .style(container::rounded_box),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("container 20 shade 9"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// M1's edit1 on a base that never imports the container, as a project
/// written from scratch: the save imports `container` and uses it first,
/// styled by `container::rounded_box`, inside the boxed `column![..]`. The
/// running build was made from a program that named no container, so
/// nothing of it is native, and the save still takes effect in place with
/// what a fresh compile of it prints (D1186.1, #2698).
#[test]
fn a_save_that_imports_a_container_the_base_never_named_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let imports = "use events::via::{button, column, container, text, Widget};";
    let shown = "text(\"tinted\"),";
    assert!(text.contains(imports) && text.contains(shown), "{text}");
    let base = text.replace(imports, "use events::via::{button, column, text, Widget};");
    let root = CROSSING.lease(&[("src/main.rs", &base)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            container(text(\"framed\"))\n                .padding(20)\n                \
             .style(container::rounded_box),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("container 20 shade 9"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's scroll save in the fixture: a save wraps the view's text in a
/// scroller, a widget the base never named, as iced's `scrollable(..)`.
/// Its struct keeps a boxed callback no floor holds a value of, so it
/// runs from source as the stand-in's type, with its `Widget` impl and
/// the private types that impl holds in turn: `State`, its `Segment` and
/// `Interact`, and `Interact`'s `Content`, whose name a public enum's
/// variant shares. Its `Widget` impl boxes a private `Icon` into the
/// crate's native `overlay::Element`, which the program's adapters hold at
/// `Widget`'s stand-in's arguments the start holds, as rustc's record of
/// the impl's body names it (D1157.2, D1159.1), at the path `overlay`
/// re-exports it by from its private module, as iced_core's `overlay`
/// does, so the element stays native (D1156.1), and the icon crosses as
/// `Overlay`'s stand-in (D1156.2). The icon is generic over the class it
/// borrows, and its `Overlay` impl is for the theme's class, which only
/// the trait's `Theme` names, as iced's `AutoScrollIcon`'s is. Its
/// element's arguments are inferred from the `Vec` it is collected into,
/// so the icon's members are found once the body's types are known. The
/// icon writes a crate's caption with `..` from another, which reads
/// fields the body names nowhere else, as iced's `AutoScrollIcon::draw`
/// writes `core::Text { .., ..arrow }`, so the record names those reads
/// (D1157.1). It calls the derived `Default` and `PartialEq` of a type a
/// `macro_rules!` writes, as iced's scrollable calls `keyboard::Modifiers::default()` of
/// `bitflags!`, which the floor binds through the trait from rustc's
/// record alone (D1157.2). Its private generic `Action::perform` matches
/// a public enum at the program's message, which no native code makes or
/// matches, as iced's `Action::perform` does, so the floor holds the
/// enum's rows at the runner's class (D1157.2). The save takes effect in
/// place, with nothing rebuilt (D1186 (d), D1143.1).
#[test]
fn a_save_that_first_uses_a_scroller_with_private_state_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    // What an earlier test's start in this directory demanded would read the
    // members this one's runner must hold on its own (D1157.2).
    for kept in ["cache/demand", "runner-demand.json", "runner-paths"] {
        let _ = fs::remove_file(root.join("target/rawr").join(kept));
    }
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            events::scrolled::scroller(text(\"scrolled\")),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| {
            line.contains(" view ")
                && line.contains("scroller 0+10 at 1 y bar 3 traced 5")
                && line.contains("action idle")
                && line.contains("icon 0 ^ of 40 >27. up true")
        },
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's scroll save at iced's `AutoScrollIcon::draw`, which reads
/// `Renderer::ICON_FONT` and four arrows: a save first uses a crate
/// function whose body reads five consts of a crate trait through its
/// parameter, at a renderer over two backends whose impl gives each as its
/// first backend's. The build holds none of them at the renderer, so each
/// runs from its impl's source (D1197.2), and the reveal keeps all five
/// for the round that declares the first, and the save takes effect in
/// place.
#[test]
fn a_save_that_first_reads_several_consts_of_a_fallback_impl_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            text(events::arrowed::arrows(\"arrows\").as_str()),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("arrows 12 ^v<>"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    // The fallback impl's five consts join in one round, before the round
    // that joins the first backend's they read.
    let joins = |impl_member: &str| {
        run.seen[heard..]
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(impl_member) && line.contains("joins the compile"))
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
    };
    let (fallback, first) = (joins("#Arrows_impl2::"), joins("#Arrows_impl0::"));
    assert_eq!(fallback.len(), 5, "{}", run.seen.join("\n"));
    assert!(
        fallback.iter().max() < first.iter().min(),
        "{}",
        run.seen.join("\n")
    );
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's scroll save at iced's `AutoScrollIcon::draw`, which calls
/// `renderer.with_layer(bounds, |renderer| ..)`: a save first uses a
/// widget whose from-source body calls a provided trait method that takes
/// a closure, on a native theme whose impl leaves it to the trait, and no
/// native code calls it. The build holds no native code of it at the
/// theme, so the trait's own body runs from source with the theme native
/// (D1197.2, D1159.1, D1156.1), and the save takes effect in place.
#[test]
fn a_save_that_first_calls_a_provided_method_taking_a_closure_on_a_native_type_takes_effect() {
    let base = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(base.contains(shown), "{base}");
    // The base names the theme's trait, so the build holds the theme's
    // impl of it, as M1's base holds the renderer's.
    let text = base
        .replace(
            "use events::via::",
            "use events::layering::Layers;\nuse events::via::",
        )
        .replace(shown, "text(events::Theme.ink(1).as_str()),");
    let shown = "text(events::Theme.ink(1).as_str()),";
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            events::layering::layered(2, text(\"inked\")),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("layered plain@3"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's scroll save at log's `trace!`: a save first uses a crate widget
/// whose body runs from source and calls a dependency's macro, which
/// expands to a call of the dependency's free generic function at its own
/// concrete type, as iced_widget's `log::trace!` calls
/// `__private_api::log` at `[(), GlobalLogger]`, and no native code calls
/// it. rustc recorded the call, closed under resident types, so the floor
/// holds it natively as it holds a trait impl member's (D1157.2, D1159.1),
/// and the save takes effect in place.
#[test]
fn a_save_that_first_calls_a_crates_macro_expanding_to_a_free_generic_function_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            events::sending::sending(7, text(\"sent\")),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("sent 7"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's scroll save in the fixture: saves change the type behind the
/// view's `impl Widget<Message>`, which the from-source `controls::run`
/// hands to the native `application(..)`, which holds the view for the
/// whole run. The base's view gives a native column; one save wraps it in
/// a scroller the base never named, which runs from source; the next
/// gives a native button the base boxes; the last gives the program's own
/// widget. The view's output crosses at the stand-in of its bound from
/// the start (D1200), so each save takes effect in the running process.
#[test]
fn a_save_that_changes_the_type_behind_a_views_output_takes_effect() {
    let text = CROSSING.read("variants/ran_view.rs");
    let root_widget = "column![text(\"tinted\"), button(\"Press\").on_press(Message::Press),]";
    assert!(text.contains(root_widget), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("[Press]"));
    let heard = run.seen.len();
    let saves = [
        (
            format!("events::scrolled::scroller({root_widget})"),
            "scroller 0+10",
        ),
        (
            "button(\"Pressed\").on_press(Message::Press)".to_owned(),
            " view [Pressed]",
        ),
        ("Shown".to_owned(), " view shown"),
    ];
    let shown = "\nstruct Shown;\n\n\
        impl Widget<Message> for Shown {\n    \
        fn labels(&self, labels: &mut Vec<String>) {\n        \
        labels.push(\"shown\".to_owned());\n    }\n\n    \
        fn press(&self, _label: &str) -> Option<Message> {\n        \
        Some(Message::Press)\n    }\n}\n";
    for (widget, expected) in saves {
        let saved = format!("{}{shown}", text.replace(root_widget, &widget));
        fs::write(&main, saved).unwrap();
        run.until_unless(
            |line| line.contains(" view ") && line.contains(expected),
            |line| line.contains("previous build still running") || line.starts_with("2000 view "),
        );
    }
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save in the fixture: a save adds a picker, a widget the
/// base never named, as iced's `combo_box(..)`. The picker's module re-exports its `Mark` and
/// `Tick` by name from private modules, as iced_core's root re-exports
/// `Size` and `Background`. The running build holds `Mark` where it is
/// re-exported, so the save never opens its private module (D1156.1), and
/// the picker's opened module leaves out its `use`s through private
/// modules nothing opened, which its glob of the native module binds. The
/// save takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_first_uses_a_picker_through_reexported_private_modules_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            events::picked::picker(\n                \
             vec![\"apple\".to_owned(), \"pear\".to_owned()],\n                \
             |_: String| Message::Press,\n            ),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("picker 7 of apple/pear shade 8"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `text::Input`: a save adds a keeper, a
/// widget the base never named, as iced's `combo_box(..)`, whose `Widget`
/// impl builds its private `Internal`, whose private `Editor` holds the
/// crate's public generic `Entry` at the program's option type, as
/// combo_box's holds iced_core's `text::Input<R>` at the program's
/// renderer. The base holds no entry, so the runner holds no member or
/// row of it at any instance: it is first used, and runs from source from
/// its birth with the keeper's private state (D1152.5, D1156.1), where
/// the native entry reached its adapters as a type they don't take. The
/// save takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_first_uses_a_widget_whose_private_state_holds_an_unheld_crate_type_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            events::kept::keeper(\n                \
             vec![\"fig\".to_owned(), \"lime\".to_owned()],\n                \
             |_: String| Message::Press,\n            ),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("kept figlime at 0 of 0"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `IntoFragment`: a save first calls a
/// crate's generic function whose body turns its `impl IntoHint<'a>`
/// arguments into hints, a `&str` and a pair, as iced's `combo_box` calls
/// `placeholder.into_fragment()` on the program's `"fruit"`. The base never
/// uses either impl, so the floor holds neither member: each runs from its
/// impl's source, found by the trait and the impl's self type in the crate
/// index (D1197.2, D1143.1). The save takes effect in place, with nothing
/// rebuilt.
#[test]
fn a_save_that_first_calls_a_trait_member_of_a_pathless_type_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            events::hinted::hinted(\n                vec![\"apple\".to_owned()],\n                \"fruit\",\n                (3_u8, 4_u8),\n            ),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("hinted fruit at 3x4 of apple shade 8"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `combo_box::Catalog`: a save first
/// calls a crate's generic function whose body takes its widget's class and
/// width from provided functions of its theme's catalog with no receiver,
/// `<Theme as Catalog>::default_class()` and `make()`, as `ComboBox::new`
/// calls `<Theme as Catalog>::default_input()`. The theme's impl leaves
/// both to the trait, and the base never calls them: each runs the trait's
/// own body from source at the theme (D1197.2). The save takes effect in
/// place, with nothing rebuilt.
#[test]
fn a_save_that_first_calls_a_provided_function_with_no_receiver_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            events::defaulted::defaulted(vec![\"apple\".to_owned()]),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("defaulted 41 wide of apple shade 8"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update<Message>`, which calls
/// `editor::State::update::<Message>` with its `R::Editor` and its caller's
/// key binding: a type's own method, generic over a message, an editor and
/// a callable, that writes a private type of its module, which only
/// compiled code names. A save first uses a widget that reaches it at the
/// program's message. The floor holds the recorded call at the class, at
/// each editor a renderer gives and at a closure slot (D1157.2, D1131.2),
/// so the save takes effect in place, and what native code gives back is
/// the answer of the from-source body's own closure. A body the floor holds
/// at the class alone answers at the program's message too (D1159.3).
/// The build holds beside it a member that borrows the editor for its call
/// alone and gives a borrow of its receiver, as `State::input_method`.
#[test]
fn a_save_that_calls_a_crate_method_with_a_closure_at_its_message_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let plain = "text(events::edited::input().plain().as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {plain}"));
    assert!(text.contains(plain), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("plain"));
    let heard = run.seen.len();
    let saved = text.replace(
        plain,
        &format!("{plain}\n            events::edited::Pressing(3u8),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 pressed 5 typed 41 5 2 4"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Shell`: a save first calls a crate's
/// generic function whose body builds a struct whose private field holds
/// a shared callable, `Waker { wake: Arc<dyn Fn() + Send + Sync> }`, from
/// a closure, as iced_core's `Waker::new` does, and hands it to native
/// code, which calls it. The literal is built in native storage at rustc's
/// recorded layout, its callable the program's closure (D1197.3), so the
/// save takes effect and native code's call reaches the closure.
#[test]
fn a_save_that_builds_a_struct_whose_private_field_is_a_shared_callable_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            text(events::woken::waked(3u8).as_str()),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 waked"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let after = &run.seen[heard..];
    assert!(
        after.iter().any(|line| line.trim() == "woken"),
        "{}",
        run.seen.join("\n")
    );
    let rebuilt = after
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `text::Input`: a save first calls a
/// crate method generic over its own parameter, as `Input::update`,
/// whose body reads a private field typed by the associated type of its
/// struct's parameter, `editor: R::Editor`, of an input native
/// code made at a renderer whose impl has a parameter of its own, as
/// iced's fallback renderer's `type Editor = A::Editor`. The field is in
/// the struct's shape, typed at the instance by its impls (D1197.3), so
/// the save takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_reads_a_private_field_of_a_projected_type_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let plain = "text(events::secured::input().plain().as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {plain}"));
    assert!(text.contains(plain), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("plain"));
    let heard = run.seen.len();
    let saved = text.replace(plain, "text(events::secured::input().shown(3u8).as_str()),");
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 plain"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update`, which calls
/// `editor.cursor()` of its `R::Editor`: a save first calls a crate
/// method generic over its own parameter, whose body calls a member of a
/// crate trait at the associated type of its struct's parameter, which
/// another crate's type implements and no native code calls, as
/// iced_graphics' `text::Editor` implements iced_core's. rustc's record
/// of the body holds the call, so the floor binds the member at each
/// concrete type an impl of the renderer's trait gives the associated type
/// (D1157.2, D1158.2), and the save takes effect with nothing rebuilt.
#[test]
fn a_save_that_calls_a_trait_member_at_a_projected_type_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let plain = "text(events::edited::input().plain().as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {plain}"));
    assert!(text.contains(plain), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("plain"));
    let heard = run.seen.len();
    let saved = text.replace(
        plain,
        "text(events::edited::input().counted(3u8).as_str()),",
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 counted 5"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at the `apply` and `translate` nested in iced_core's
/// `Input::update`, which call `Editor::perform` and `Editor::line` at an
/// `impl Editor` of their own: a save first calls a crate method whose
/// nested helpers call a crate trait's members at their own parameter, one
/// of them giving a value that borrows the editor. rustc's record names no
/// type for either call, so the floor binds each at the types the trait's
/// members are called at through an associated type (D1157.2, D1158.2),
/// and the save takes effect in place.
#[test]
fn a_save_whose_helper_calls_a_trait_member_at_its_own_parameter_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let plain = "text(events::edited::input().plain().as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {plain}"));
    assert!(text.contains(plain), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("plain"));
    let heard = run.seen.len();
    let saved = text.replace(plain, "text(events::edited::input().edited(3u8).as_str()),");
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 edited 6 plain!"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update`, which borrows the
/// editor it edits as `self.secure.as_ref().unwrap_or(&self.editor)`: a
/// from-source body borrows the payload of a private `Option` field of
/// an input native code made, shared and then mutably, beside a borrow
/// of a sibling field in the same statement. The payload is lent where
/// it is, never copied (D1197.3, D1193.1), so native code reads the
/// write back. A receiver chain that runs a closure before the sibling's
/// borrow runs first, as rustc evaluates it.
#[test]
fn a_save_that_borrows_a_private_option_field_in_place_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let secret = "text(events::secured::input().secret().as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {secret}"));
    assert!(text.contains(secret), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("****"));
    let heard = run.seen.len();
    let hidden = "text(events::secured::input().hidden(3u8).as_str()),";
    fs::write(&main, text.replace(secret, hidden)).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 ****"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    let asked = "text(events::secured::input().asked(5u8).as_str()),";
    fs::write(&main, text.replace(secret, asked)).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("5 1 ****"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    let typed = "text({ let mut input = events::secured::input(); input.typed(4u8); \
                 input.secret() }.as_str()),";
    fs::write(&main, text.replace(secret, typed)).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("****4"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `ComboBox::update`, which calls
/// `is_focused` of iced_core's `text::Input<Renderer>`: a from-source body
/// generic over a renderer calls the members of a crate trait that a held
/// generic type's impl writes. rustc's record fixes the call at no
/// instance, so the floor binds neither member, and each runs from the
/// impl's source over the native value (D1197.2, D1156.1).
#[test]
fn a_save_that_first_calls_a_trait_member_a_generic_types_impl_writes_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let secret = "text(events::secured::input().secret().as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {secret}"));
    assert!(text.contains(secret), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    // What an earlier test's start in this directory demanded would hold
    // members this one's runner must hold on its own (D1157.2).
    for kept in ["cache/demand", "runner-demand.json", "runner-paths"] {
        let _ = fs::remove_file(root.join("target/rawr").join(kept));
    }
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("****"));
    let heard = run.seen.len();
    let blurred = "text(events::secured::blurred(events::secured::input(), 6u8).as_str()),";
    fs::write(&main, text.replace(secret, blurred)).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("6 true false"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update`, which borrows
/// `self.secure`: the base holds a generic crate struct natively at one
/// instance only through a crate body that calls some of its methods, as
/// iced_widget's text input holds `Input<Renderer>`, and a save runs a
/// method of it from source that borrows a private field no compiled body
/// touched. The floor holds the fields an inherent method touches at its
/// impl's parameters at each instance it holds the impl at (D1157.2), so
/// the save takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_borrows_a_private_field_of_a_type_the_floor_holds_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let shown = "text(events::drafted::shown(1u8).as_str()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {shown}"));
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("1 draft"));
    let heard = run.seen.len();
    let noted = "text(events::drafted::noted(3u8).as_str()),";
    fs::write(&main, text.replace(shown, noted)).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 #kept"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update` where the build holds
/// `Input<Renderer>` only through the program's adapters: a crate's
/// widget generic over its renderer calls some of a draft's methods in
/// its `Widget` impl, as iced_widget's `TextInput` calls `Input::new`, so
/// the program's adapters hold those calls at the program's renderer
/// (D1159.1). A save first uses another widget, which runs from source
/// and borrows a private field of a draft at that renderer that no
/// compiled body touched. The program's adapters hold the fields the
/// draft's own methods touch wherever they hold its calls (D1159.3,
/// D1157.2), so the save takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_borrows_a_private_field_of_a_type_the_programs_adapters_hold_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let drafting = "events::drafted::Drafting,";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {drafting}"));
    assert!(text.contains(drafting), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("drafting"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(drafting, "events::drafted::Noting(3u8),"),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 kept"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `ComboBox::operate`, which passes its
/// native `text::Input<Renderer>` to `Operation::focusable` as a `&mut dyn
/// Focusable`: only code compiled for a type makes its vtable (D874). A
/// save first uses a widget that runs from source and lends a native
/// draft, at the program's renderer, to a native operation as an object,
/// by `&mut` and by `&`, and a `String` and a number the crate implements
/// the trait for, as iced_widget's menu lends an option's `String` to
/// `Operation::text`. rustc's record holds the coercion (D1157.2), so
/// the program's adapters hold the operation's methods at the draft
/// wherever they hold the draft (D1159.1), and the save takes effect in
/// place. What the operation writes through the object is the draft's.
#[test]
fn a_save_that_lends_a_native_value_as_a_crate_traits_object_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let drafting = "events::drafted::Drafting,";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {drafting}"));
    assert!(text.contains(drafting), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    // What an earlier test's start in this directory demanded would hold
    // calls this one's runner must hold on its own (D1157.2).
    for kept in ["cache/demand", "runner-demand.json", "runner-paths"] {
        let _ = fs::remove_file(root.join("target/rawr").join(kept));
    }
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("drafting"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(drafting, "events::drafted::Focusing(3u8),"),
    )
    .unwrap();
    run.until_unless(
        |line| {
            line.contains(" view ")
                && line.contains("lent false shared true text false number true draft! 3!")
        },
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update<Message>`, which matches
/// `text::editor::Update<Message>` in its own body and in a nested `fn
/// apply<Message>`, at the program's message: a save first uses a widget
/// whose labels call a draft's generic method from source, and the method
/// and the function nested in it make and match a crate's generic enum
/// at a parameter of their own that nothing bounds. The floor holds those
/// rows at the runner's class (D1157.2), so the save takes effect in
/// place, with nothing rebuilt.
#[test]
fn a_save_that_matches_a_crate_enum_at_a_nested_functions_own_parameter_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let drafting = "events::drafted::Drafting,";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {drafting}"));
    assert!(text.contains(drafting), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("drafting"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(drafting, "events::drafted::Changing(3u8),"),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 draft changed 2"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update`, which builds
/// `clipboard::Kind::Standard`, a variant of a `#[non_exhaustive]` enum
/// the running build holds natively: a save first uses a widget whose
/// labels call a draft's method from source, and the method builds and
/// matches a variant of its crate's own `#[non_exhaustive]` enum. The
/// floor binds the enum's variant rows, as other crates may build its
/// variants and match them with a wildcard arm (D1157.2), so the save
/// takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_builds_a_variant_of_a_crates_non_exhaustive_enum_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let drafting = "events::drafted::Drafting,";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {drafting}"));
    assert!(text.contains(drafting), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("drafting"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(drafting, "events::drafted::Copying(3u8),"),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 draft copied to primary"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Input::update`, whose nested
/// `translate` reads `line.text` of the `text::editor::Line<'_>` its
/// native editor gives: a save first uses a widget whose labels call a
/// draft's method from source, and the method reads a public field of a
/// line the build makes natively, a crate's concrete struct whose one
/// parameter is a lifetime. The floor binds the field's read at the
/// type's own lifetime (D1157.2), so the save takes effect in place, with
/// nothing rebuilt.
#[test]
fn a_save_that_reads_a_field_of_a_crate_struct_with_a_lifetime_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let drafting = "events::drafted::Drafting,";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {drafting}"));
    assert!(text.contains(drafting), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("drafting"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(drafting, "events::drafted::Lining(3u8),"),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 draft lined 5"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `overlay::menu`, whose `Menu::new`
/// writes the literal of `Menu`: a from-source body builds a crate's
/// public struct with private fields that the running build holds
/// nowhere, so no native value of it exists to lay it out by. The type
/// runs from source from birth, as a first-used type does (D1152.5,
/// D1156.1), and the save takes effect in place, with nothing rebuilt.
/// The struct is another crate's, and the body names its `new` by its
/// full path, which lowers to the piece's function as the call through a
/// `use` of the type does (D1143.1). The struct's module imports a variant
/// of std's `Ordering`, so the compile's models read the program again
/// when its piece joins, after a round revealed `view`'s output: the
/// models read again keep the outputs the compile revealed, which the base
/// kept across the rounds digested, where before the runner panicked with
/// "a carried function's digest is its base's". The body calls
/// `relay::styled::styled(&class)`, whose `Theme` only the class's type
/// gives, as `Menu::new(.., &self.menu_class)` does, which was refused
/// with "the type parameter `Theme` of `styled` must be known", and
/// `relay::styled::picked(&mut internal.menu, &mut internal.hovered, ..)`
/// with `internal` a `&mut` local a method gave, which was refused as
/// E0499.
#[test]
fn a_save_that_builds_a_crate_struct_the_build_holds_nowhere_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let drafting = "events::drafted::Drafting,";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {drafting}"));
    assert!(text.contains(drafting), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("drafting"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(drafting, "events::drafted::Listing(3u8),"),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 #3"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `overlay::menu`, whose from-source
/// `Menu::overlay` builds a private `Overlay` whose field holds
/// `Scrollable::new(List { .. }).height(height)`: a save first builds a
/// crate's menu, whose layer, of its module's private types, holds a
/// generic struct of another module, with private fields and a bounded
/// theme, at the module's private content, through the struct's
/// constructor and a builder method that stores a private field. The
/// start holds the struct natively at another content, where the program
/// builds one, as M1's floor holds `Scrollable` at an element, but no
/// native code holds it at this one, so it isn't resident there: `new`
/// builds it through `with_height`'s literal, and the type joins from
/// source before `new` and before the menu's piece, whose layer's field
/// names it (D1152.5, D1187.5), so the store is to a from-source value.
#[test]
fn a_save_that_builds_a_crate_struct_through_its_own_constructor_at_a_new_content_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let unrolled =
        "text(events::relayed::Rolled::<Message, u8, events::relayed::Plain>::new(2).height(2u16).shown()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {unrolled}"));
    assert!(text.contains(unrolled), "{text}");
    let shown = unrolled;
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("rolled 2@"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            shown,
            &format!("{shown}\n            events::drafted::Rolling(3u8),"),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 #3 rolled 3"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `Scrollable::overlay`, which calls
/// `self.content.overlay(..)` at its `W`, the private `overlay::menu::List`,
/// whose impl of the resident `Widget` leaves `overlay` to the trait: a
/// from-source generic body calls a provided method of a resident trait on
/// a from-source type whose impl leaves it to the trait, which rustc runs
/// as the trait's own body at that type. The start holds the trait
/// natively, through a roll of `u8`, whose impl writes the method; the
/// save's trait body at the private content runs from source (D1197.2).
#[test]
fn a_save_that_calls_a_resident_traits_provided_method_on_a_from_source_type_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let overlaid =
        "text(events::relayed::Rolled::<Message, u8, events::relayed::Plain>::new(2).overlaid()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {overlaid}"));
    assert!(text.contains(overlaid), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("over 2"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            overlaid,
            &format!("{overlaid}\n            events::drafted::Overlaid(3u8),"),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 bare 3"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `Scrollable::overlay`, which calls
/// iced_core's `Widget::overlay` on the private `overlay::menu::List`
/// through its bound alone: a from-source generic body calls a provided
/// method of another crate's resident trait, which no `use` of its module
/// names, on a private from-source type whose impl leaves it to the trait.
/// The call is kept for the reveal, which finds the type's impl in the
/// type's own crate, where its module sees it, and runs the trait's own
/// body at the type (D1197.2).
#[test]
fn a_save_that_calls_another_crates_provided_method_on_a_private_from_source_type_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let laid =
        "text(events::relayed::Rolled::<Message, u8, events::relayed::Plain>::new(2).laid()),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {laid}"));
    assert!(text.contains(laid), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("laid 2"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            laid,
            &format!("{laid}\n            events::drafted::Laying(3u8),"),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 unlaid 3"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `Shell::write_clipboard`, which assigns
/// `self.clipboard.write`: a from-source method of a resident generic
/// struct, at an instance the build holds no native code of, assigns a
/// field of its private field, a struct that isn't `Copy`. The
/// field below is lent `&mut` where it is, at the offset rustc recorded,
/// at any instance (D1193.1, D1197.3), and the store changes it there.
/// The start holds `write` at `&str`; the save calls it at `String`.
#[test]
fn a_save_that_assigns_a_field_of_a_generic_structs_private_field_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let written = "text({ let mut shelf = events::relayed::Shelf::<Message>::new(); shelf.write(\"a\"); shelf.written() }),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {written}"));
    assert!(text.contains(written), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("a 0"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            written,
            &format!(
                "{written}\n            text({{ let mut shelf = events::relayed::Shelf::<Message>::new(); shelf.write(String::from(\"b\")); format!(\"shelf {{}}\", shelf.written()) }}),"
            ),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("shelf b 0"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `InputMethod::merge`: a from-source body
/// writes whole values that native code holds, through the borrows of them
/// it was lent: `*self = ..` in a callee and in a match's arm,
/// `mem::replace` and `mem::swap`. Each write reaches the private field (D1193.1), never the
/// variable that holds the loan.
#[test]
fn a_save_that_writes_whole_values_native_code_holds_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let written = "text({ let mut shelf = events::relayed::Shelf::<Message>::new(); shelf.write(\"a\"); shelf.written() }),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {written}"));
    assert!(text.contains(written), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    // What an earlier test's start in this directory demanded would hold
    // rows this one's runner must hold on its own (D1157.2).
    for kept in ["cache/demand", "runner-demand.json", "runner-paths"] {
        let _ = fs::remove_file(root.join("target/rawr").join(kept));
    }
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("a 0"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            written,
            &format!(
                "{written}\n            text({{ let mut shelf = events::relayed::Shelf::<Message>::new(); let clips = shelf.restock(String::from(\"b\")); format!(\"clips {{}}\", clips) }}),"
            ),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("clips - spare - b"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `InputMethod::to_owned`, which hands
/// `Preedit::to_owned` to `map`: a from-source method builds a struct of
/// its own type at its defaults, `Shown`, a `Shown<String>`, which the
/// build holds in a field of the `Asked<String>` a native shelf holds. So
/// it is resident (D1156.1), and the save never holds it from source
/// beside the native one (D1143.1). The start asks for no input method;
/// the save does.
#[test]
fn a_save_that_builds_a_type_a_held_types_field_holds_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let written = "text({ let mut shelf = events::relayed::Shelf::<Message>::new(); shelf.write(\"a\"); shelf.written() }),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {written}"));
    assert!(text.contains(written), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    // What an earlier test's start in this directory demanded would hold
    // rows this one's runner must hold on its own (D1157.2).
    for kept in ["cache/demand", "runner-demand.json", "runner-paths"] {
        let _ = fs::remove_file(root.join("target/rawr").join(kept));
    }
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("a 0"));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            written,
            &format!(
                "{written}\n            text({{ let mut shelf = events::relayed::Shelf::<Message>::new(); shelf.ask(String::from(\"b\")); format!(\"asked {{}}\", shelf.asked()) }}),"
            ),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("asked b"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo at iced_core's `Input::input_method` while a preedit is
/// open: a from-source body builds a crate value around one that borrows,
/// `Asked::On` around the `Shown<&str>` its owned value lends, which the
/// build holds in a scope frame's region. The literal joins it there
/// (D558), so what the body asks for is what the text says. So is one
/// native code builds around its own.
#[test]
fn a_save_that_builds_a_value_around_one_that_borrows_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let shown = "text(format!(\"off {}\", events::relayed::Composer::<Message>::new().asked())),";
    let text = CROSSING
        .read("variants/via_boxed.rs")
        .replace(tinted, &format!("{tinted}\n            {shown}"));
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view ") && line.contains("off - - 0"));
    let heard = run.seen.len();
    let composed = "text({ let mut composer = events::relayed::Composer::<Message>::new(); composer.compose(String::from(\"ka\")); format!(\"on {}\", composer.asked()) }),";
    let saved = text.replace(shown, &format!("{shown}\n            {composed}"));
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("on ka ka! 0"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save adds fields to the program's state and a variant to its
/// message, which it makes no longer `Copy`. The crate's entry point runs
/// from source under it, as iced's `run` does, and hands both types to a
/// native builder that loops. A type is the same type whatever a save makes
/// of its fields, so the live frame's calls keep their names (D1141.2), the
/// state migrates in place (D976), and its value goes on. One new field is
/// of a crate's generic type first used there, whose `Default` the crate
/// writes, as `combo_box::State<String>` is.
#[test]
fn a_save_that_changes_the_state_and_message_of_a_live_crate_frame_keeps_the_state() {
    let text = CROSSING.read("variants/launched_looped.rs");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("3 view many"));
    let mut saved = text;
    for (from, to) in [
        (
            "    value: i64,\n",
            "    value: i64,\n    picks: events::launched::Picks<String>,\n    pick: Option<String>,\n",
        ),
        ("#[derive(Debug, Clone, Copy)]", "#[derive(Debug, Clone)]"),
        ("    Increment,\n}", "    Increment,\n    Pick(String),\n}"),
        (
            "Message::Increment => self.value += 1,",
            "Message::Increment => self.value += 1,\n            Message::Pick(pick) => self.pick = Some(pick),",
        ),
        (
            "_ => \"many\",",
            "_ if events::launched::picking(&self.picks) == 0 && self.pick.is_none() => \"kept\",\n            _ => \"picked\",",
        ),
    ] {
        assert!(saved.contains(from), "{from}\n{saved}");
        saved = saved.replace(from, to);
    }
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view kept"),
        |line| {
            line.contains("previous build still running")
                || line.contains("restarting")
                || line.contains(" view none")
                || line.starts_with("200 view ")
        },
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// A restart after M1's combo save: the save first uses a crate's generic
/// type whose members the runner holds at no instance, so it runs from
/// source in the save, and its from-source helper reads its private
/// fields, as `ComboBox::diff` reads `self.state.version` of iced_widget's
/// `combo_box::State`. The save also changes `main`, so the program
/// restarts, and the runner it respawns with no check starts the program
/// with the type from source again: its start loads against the running
/// build's carrier, as the save's rounds do (D1187.5), and never reads the
/// fields natively, where the build holds no row of them.
#[test]
fn a_restart_after_a_save_that_first_uses_a_crate_type_runs_it_from_source() {
    let text = CROSSING.read("variants/launched_looped.rs");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("3 view many"));
    let mut saved = text;
    for (from, to) in [
        (
            "    value: i64,\n",
            "    value: i64,\n    picks: events::launched::Picks<String>,\n",
        ),
        (
            "_ => \"many\",",
            "_ if events::launched::picking(&self.picks) == 0 => \"kept\",\n            _ => \"picked\",",
        ),
        ("fn main() {\n", "fn main() {\n    let _restarted = ();\n"),
    ] {
        assert!(saved.contains(from), "{from}\n{saved}");
        saved = saved.replace(from, to);
    }
    let heard = run.seen.len();
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view kept"),
        |line| {
            line.contains("runner protocol failed")
                || line.contains("previous build still running")
                || line.starts_with("200 view ")
        },
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let after = &run.seen[heard..];
    let restarted = after
        .iter()
        .position(|line| line.contains("restarting: `main` changed"))
        .unwrap_or_else(|| panic!("{}", run.seen.join("\n")));
    assert!(
        after[restarted..]
            .iter()
            .any(|line| line.starts_with("1 view none")),
        "{}",
        run.seen.join("\n")
    );
}

/// M1's combo save at iced_core's `text::input`, which calls
/// unicode_segmentation's `graphemes` on a `String`: a from-source body
/// calls the method of a crate's extension trait, implemented for `str`,
/// on a `String` value, which no native code calls. Rust's method lookup
/// finds no such method on `String` and goes through its deref to `str`,
/// where the impl applies, so the member binds at `str`. The trait in
/// scope declares `lines` too, which `str`'s own comes before, as iced_core's
/// `text::Editor` does where its `text::input` calls `str::lines`.
#[test]
fn a_save_that_calls_an_extension_method_of_str_on_a_string_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            text(events::clustered::masked(3u8, \"pla\\u{{301}}in\").as_str()),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 masked ***** *****"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_widget's `List::layout`, which takes
/// `f32::from(text_line_height)` of a `Pixels`: a from-source body
/// converts a crate type to a primitive through the crate's `impl
/// From<Pixels> for f32`, an impl of a std trait that the orphan rule puts
/// in the crate of the trait's argument. No native code calls it, so the
/// floor holds it from rustc's record of the body (D1157.2).
#[test]
fn a_save_that_converts_a_crate_type_to_a_primitive_through_its_crates_impl_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            text(events::conversions::measured(3u8, events::conversions::Pixels(2.5)).as_str()),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 measured 5"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at `List::layout`'s `f32::from(text_line_height)` as
/// M1 has it: the crate type and its `impl From<Spacing> for f32` are of a
/// private module its parent re-exports, as iced_core's `Pixels` is of its
/// private `pixels`.
#[test]
fn a_save_that_converts_a_private_modules_type_to_a_primitive_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            text(events::conversions::spaced(3u8, 2.0).as_str()),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 spaced 2.5"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `text::input`, which sums
/// `graphemes(true).take(grapheme).map(str::len)`: the extension trait's
/// method gives a type with a lifetime parameter, unicode_segmentation's
/// `Graphemes<'a>`, whose `impl<'a> Iterator` a provided `take` steps. The
/// impl's `next` binds at the type's own lifetime, as rustc instantiates
/// it, so the save takes effect.
#[test]
fn a_save_that_steps_a_trait_impl_of_a_type_with_a_lifetime_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!(
            "{shown}\n            text(events::clustered::marked(3u8, \"pla\\u{{301}}in\", 3).as_str()),"
        ),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 marked 5"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at iced_core's `text::input`, which calls
/// unicode_segmentation's `graphemes` on a `String`: the extension trait's
/// crate is a plain dependency of the crate whose body runs from source,
/// and none of its own bodies does. The floor binds the trait crate's impl
/// for `str` all the same, so the save takes effect.
#[test]
fn a_save_that_calls_an_extension_method_of_a_plain_dependency_on_a_string_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            text(events::clustered::hidden(3u8, \"glyph\").as_str()),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 hidden #####"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// A launch whose state holds a crate type that the program's compile runs
/// from source, `events::picked::State<String>` lent to the from-source
/// `picker_of`, as M1's `combo_box::State<String>` after its save:
/// the binding build emits no native use of the type, so the program runs.
#[test]
fn a_launch_whose_state_holds_a_crate_type_run_from_source_runs() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    let field = "    count: u32,\n}";
    assert!(text.contains(shown) && text.contains(field), "{text}");
    let text = text
        .replace(
            field,
            "    count: u32,\n    picks: events::picked::State<String>,\n}",
        )
        .replace(
            shown,
            &format!(
                "{shown}\n            events::picked::picker_of(&self.picks, |_: String| \
                 Message::Press),"
            ),
        );
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.contains(" view ") && line.contains("picker 7 of  shade"));
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// M1's combo save at its `helpers` piece in the fixture: a save first
/// calls a crate's generic helper whose module the crate root globs
/// (`events::helped`), and whose module reaches a sibling module through
/// `use crate::picked::{self, Mark};` beside its own function `picked`,
/// as iced_widget's `helpers`
/// writes `use crate::button::{self, Button};` beside `fn button`. The
/// path through `picked` is the module's, never the function's, so the
/// helper's piece resolves and the save takes effect.
#[test]
fn a_save_that_first_calls_a_helper_named_as_its_sibling_module_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            text(events::picked(2u8).as_str()),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("2 1@"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's combo save at its `helpers` piece, one import further: a save
/// first calls a crate's generic helper whose module the crate root globs
/// (`events::kitted`), and whose module writes `use crate::core;` and `use
/// crate::core::graphics;` beside the root's `pub use parts as core;`, as
/// iced_widget's `helpers` writes `use crate::core;` and `use
/// crate::core::theme;` beside `pub use iced_renderer::core;`. The piece's
/// `use crate::core;` binds the root's `core` itself, so the path through
/// it goes on through the root's re-export, never back to that `use`, and
/// the save takes effect.
#[test]
fn a_save_that_first_calls_a_helper_through_a_reexported_crates_module_takes_effect() {
    let text = CROSSING.read("variants/via_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            text(events::labelled_key(3u8).as_str()),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("3 keys 2"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's edit1 at its next step in the fixture: a save first uses a widget
/// whose from-source `Widget` impl diffs its content through a generic
/// method of a type the running build holds natively, lending the content
/// as a one-element mutable slice, as iced's `Container::diff` calls
/// `tree.diff_children(std::slice::from_mut(&mut self.content))`. The
/// build holds that method at no instance, so it runs from source at the
/// content's type, the tree staying native, and the save takes effect with
/// no preparation (D1152.4, D1156.1, D1157.3). The widget also builds the
/// resident `Span<usize>` by its literal, as iced's `Container::size`
/// builds `Size<Length>`, through the construction row the floor holds at
/// that instance from the body's record (D1157.2), and defaults it through
/// `Option::unwrap_or_default`, through the derived `Default` the floor
/// holds at the instance the span's default parameter fixes (D1158.2), as
/// `Container::operate` defaults a `Rectangle<f32>`. The `column![..]`
/// boxes the widget by the trait's provided `boxed(self)`, which the impl
/// doesn't write, and the element it gives still calls the impl's
/// `children`, as iced's `Element` calls `Container::diff` (#2698).
#[test]
fn a_save_whose_widget_diffs_through_a_resident_generic_method_takes_effect() {
    let text = CROSSING.read("variants/tree_boxed.rs");
    let shown = "text(\"tinted\"),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text.replace(
        shown,
        &format!("{shown}\n            framer(text(\"framed\")),"),
    );
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("holds 1 framer 2 framed@16"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| line.contains("rawr: rebuilding: ") || line.contains("restarting"))
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's `row` save in the fixture: a native loop keeps each view's element
/// until the next view replaces it, as iced's retained widget tree does. A
/// save adds a container of text the base already shows at its type, so
/// the container, a crate type the program uses first, runs from source
/// and the loop holds one. A later save stops naming the
/// container. The runner carries what its earlier compiles ran from source
/// (D1165.1), so the held container's type stays in the generation: the
/// save swaps in place, the count goes on, and the frame after it shows
/// the held container through its own methods.
#[test]
fn a_save_that_stops_naming_a_crate_type_a_native_loop_holds_keeps_state() {
    let text = CROSSING.read("variants/held_boxed.rs");
    let imports = "use events::widgets::{button, column, container, text, Element, Widget};";
    let named = "text(format!(\"tinted {}\", self.count)),";
    let pressed = "button(\"Increment\").on_press(Message::Increment),";
    assert!(
        text.contains(imports) && text.contains(named) && text.contains(pressed),
        "{text}"
    );
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let refused = |line: &str| {
        line.contains("previous build still running")
            || line.contains("restarting")
            || line.starts_with("2000 view ")
    };
    let framed = text.replace(
        pressed,
        &format!(
            "{pressed}\n            container(text(format!(\"framed {{}}\", self.count))).padding(20),"
        ),
    );
    fs::write(&main, framed).unwrap();
    run.until_unless(
        |line| line.contains(" held ") && line.contains("container 20"),
        refused,
    );
    let count = |line: &str, label: &str| {
        line.split_once(&format!(" {label} "))
            .and_then(|(_, rest)| rest.split(['@', ' ']).next())
            .and_then(|count| count.parse::<u32>().ok())
    };
    let before = run
        .seen
        .iter()
        .rev()
        .find_map(|line| count(line, "tinted"))
        .unwrap();
    let plain = text
        .replace(
            imports,
            "use events::widgets::{button, column, text, Element, Widget};",
        )
        .replace(named, "text(format!(\"plain {}\", self.count)),");
    fs::write(&main, plain).unwrap();
    let shown = run.until_unless(|line| line.contains(" view pad 0 plain "), refused);
    let after = count(&shown, "plain").unwrap();
    assert!(after > before, "{}", run.seen.join("\n"));
    // The same frame shows the element the loop held from before the
    // save, through the from-source container's own methods.
    let event = shown.split(' ').next().unwrap().to_owned();
    let held = run.until_unless(|line| line.starts_with(&format!("{event} held ")), refused);
    assert!(
        held.contains("tinted") && held.contains("container 20"),
        "{}",
        run.seen.join("\n")
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let restarted = run
        .seen
        .iter()
        .filter(|line| line.contains("restarting") || line.contains("was removed"))
        .collect::<Vec<_>>();
    assert!(restarted.is_empty(), "{}", run.seen.join("\n"));
}

/// M1's edit2 in the fixture: a save that changes the text `view` shows,
/// where a crate entry point run from source hands `update` and `view` to
/// a native builder whose loop calls them, as iced's `run` hands them to
/// its `application`. The builder holds the entry point's closures, which
/// capture the program's function values. The next view after the save
/// shows the new text (D553.5).
#[test]
fn a_save_to_the_view_a_native_loop_holds_through_a_from_source_entry_takes_effect() {
    let text = CROSSING.read("variants/launched_looped.rs");
    let shown = "_ => \"many\",";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("3 view many"));
    fs::write(
        root.join("src/main.rs"),
        text.replace(shown, "_ => \"lots\","),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view lots"),
        |line| {
            line.contains("previous build still running")
                || line.contains("restarting")
                || line.starts_with("200 view ")
        },
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// M1's row save in the fixture: `row![..]` after `use
/// events::widgets::row;`, which binds the module `row` and the macro
/// `row!`, as rustc's import binds each namespace a name has. The runner
/// and the check each read the call as the crate's macro, so the save
/// takes effect.
#[test]
fn a_save_that_calls_a_macro_its_module_import_binds_takes_effect() {
    let text = CROSSING.read("variants/tinted_boxed.rs");
    let shown = "button(\"Press\").on_press(Message::Press),";
    assert!(text.contains(shown), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    let saved = text
        .replace(
            "use events::widgets::{button, column, container, text, Widget};",
            "use events::widgets::{button, column, container, row, text, Widget};",
        )
        .replace(shown, &format!("row![text(\"left\"), {shown}],"));
    fs::write(&main, saved).unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("left@"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    let macros = run.seen[heard..]
        .iter()
        .filter(|line| line.contains("not a macro"))
        .cloned()
        .collect::<Vec<_>>();
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    assert!(macros.is_empty(), "{}", macros.join("\n"));
}

/// A crate's generic type at the program's arguments is the program's own
/// type, read from the crate's source, as rustc compiles it in the
/// program's crate: the check opens `events::framed`, whose
/// `Framed<S>` frames a crate label and the program's own `Shown` type,
/// and whose `impl<S: Shown> Shown for Framed<S>` the crate's concrete
/// `shown_all` calls through `Box<dyn Shown>`, beside a plain program
/// type's box, and through its supertrait `Meta`, whose provided
/// `is_void` the program's `Blank` writes. `shown_one` takes a frame's
/// borrow or a `&dyn Shown`, and `events::held`'s generic `Held::new(impl
/// Shown)` takes a frame by value. Each crosses as the runner's one
/// stand-in for `Shown`, which holds no type of the program's, and the
/// runner holds no instance of `Framed`. The output is `cargo run`'s. An
/// edit that frames a frame and a new program type prints `cargo run`'s
/// output with no new runner build.
#[test]
fn a_crate_generic_type_at_the_programs_arguments_crosses_as_a_trait_object() {
    let root = lane(Some("framed_types.rs"));
    let run = |root: &std::path::Path| {
        let output = |mut command: Command| {
            let run = command
                .current_dir(root)
                .env_remove("CARGO_TARGET_DIR")
                .env_remove("RUSTFLAGS")
                .env_remove("RAWR_VERBOSE")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
            assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
            stdout
        };
        let mut rawr = crate::support::rawr_import();
        rawr.arg("run")
            .arg(root)
            .env("RAWR_HOME", crate::support::runtime_home());
        let mut cargo = Command::new("cargo");
        cargo.args(["run", "-q"]);
        (output(rawr), output(cargo))
    };
    let (rawr, cargo) = run(&root);
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "|calm| ~plain~ |blank| #~bright~#\n<~lent~>\n<*~lent~*>\n<+~given~+>\n(|~held~|)\n"
    );
    let adapters = root.join("target/rawr/runner/rawr-crates/adapters-events/src");
    let bound = adapter_sources(&adapters);
    assert!(!bound.contains("events::framed::Framed"), "{bound}");
    let built = runners(&root.join("target/rawr/store"));

    fs::write(
        root.join("src/main.rs"),
        CROSSING.read("variants/framed_nested.rs"),
    )
    .unwrap();
    let (rawr, cargo) = run(&root);
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "|calm| ~plain~ |blank| #~bright~# [|deep|[ |3 items|\n<~lent~>\n<*~lent~*>\n<+~given~+>\n(|~held~|)\n(!7 items!)\n"
    );
    assert_eq!(runners(&root.join("target/rawr/store")), built);
}

/// A crate's generic type whose field is the associated type its
/// parameter's crate trait gives, as iced's `Container<'a, W, Theme =
/// crate::Theme>` holds `Theme::Class<'a>`, is the program's type:
/// `events::framed`'s `Painted<'a, S, P = Ink>` holds `P::Class<'a>`, which
/// the crate's `impl Palette for Ink` makes a boxed closure, so the
/// program's closure fills it. One frame keeps the class it was made with,
/// and two take another through a bound on the projection (`P::Class<'a>:
/// From<EdgeFn<'a, P>>`), at `Ink`, where the projection is the crate impl's
/// type. Each crosses as the trait's stand-in. The output is `cargo run`'s.
#[test]
fn a_crate_generic_types_field_of_its_traits_associated_type_is_the_programs() {
    let root = lane(Some("framed_painted.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "|calm| |*~bright~*|\n<|*~lent~*|>\n");
}

/// A crate's generic helper in a private module its root re-exports by a
/// glob, as iced's `container(..)` is `widget::helpers`'s, runs from the
/// crate's source when the check opens that module beside the
/// module of the type it returns: `events::framed` is both the module and
/// `made`'s generic `framed`, whose body calls the `framed` module's
/// generic code, so a frame of the program's type is the program's
/// `Framed`, whose `reddened` names a type through the crate it calls
/// `core`, as iced's names iced_core, and whose `painted` names the
/// `framed` module's generic alias, which the program imports by its name
/// too. The output is `cargo run`'s, and an edit that frames a new
/// program type three deep prints `cargo run`'s output with no new runner
/// build.
#[test]
fn a_crate_helper_globbed_into_its_parent_runs_from_its_source() {
    let root = lane(Some("framed_made.rs"));
    let run = |root: &std::path::Path| {
        let output = |mut command: Command| {
            let run = command
                .current_dir(root)
                .env_remove("CARGO_TARGET_DIR")
                .env_remove("RUSTFLAGS")
                .env_remove("RAWR_VERBOSE")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
            assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
            stdout
        };
        let mut rawr = crate::support::rawr_import();
        rawr.arg("run")
            .arg(root)
            .env("RAWR_HOME", crate::support::runtime_home());
        let mut cargo = Command::new("cargo");
        cargo.args(["run", "-q"]);
        (output(rawr), output(cargo))
    };
    let (rawr, cargo) = run(&root);
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "#calm# ##~deep~##\n<*~lent~*>\n<!~red~!>\n<|~painted~|>\n"
    );
    let built = runners(&root.join("target/rawr/store"));

    fs::write(
        root.join("src/main.rs"),
        CROSSING.read("variants/framed_made_nested.rs"),
    )
    .unwrap();
    let (rawr, cargo) = run(&root);
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "#calm# ##~deep~## ###3 clouds###\n<*~lent~*>\n<!~red~!>\n<|~painted~|>\n"
    );
    assert_eq!(runners(&root.join("target/rawr/store")), built);
}

/// A crate helper of an opened module whose `where` clause bounds a
/// qualified projection that names its parameter's trait by the trait's
/// path, and another opened module's generic alias by its module, as
/// iced's `helpers::iced` writes `<Theme as container::Catalog>::Class<'a>:
/// From<container::StyleFn<'a, Theme>>`, runs from its source. The output
/// is `cargo run`'s.
#[test]
fn a_crate_helpers_qualified_projection_bound_names_its_trait_by_its_path() {
    let root = lane(Some("framed_badged.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "<|~badged~|>\n");
}

/// A crate helper of an opened module whose `where` clause names a generic
/// alias and a trait through a module that re-exports them from another
/// crate by a glob, as iced's `helpers::iced` writes `<Theme as
/// text::Catalog>::Class<'a>: From<text::StyleFn<'a, Theme>>`, where
/// iced_widget's `text` is `pub use crate::core::widget::text::*;` and the
/// helpers bind it by `use crate::text::{self, ..}` beside their function
/// `text`, finds both there, as rustc does. The output is `cargo run`'s.
#[test]
fn a_crate_helpers_bound_names_a_generic_alias_a_glob_re_exports() {
    let root = lane(Some("framed_marked.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "<|~marked~|>\n");
}

/// A crate helper of an opened module that returns a crate generic type
/// no opened module holds, as iced's `button(..)` returns `Button<'a,
/// Message, W, Theme>`, takes the types its arguments leave open from the
/// view's later uses and its output: `on_press` gives `Message` and `impl
/// Widget<Message>` the default `Theme`, as rustc infers them. The output
/// is `cargo run`'s.
#[test]
fn a_crate_helpers_open_types_are_what_the_body_and_its_output_give() {
    let root = lane(Some("framed_pressed.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .env_remove("EVENTS_COUNT")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
            .lines()
            .filter(|line| !line.starts_with("pid "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert!(
        rawr.contains("1 view [Increment]\n1 message Increment"),
        "{rawr}"
    );
}

/// A crate trait whose method takes `&mut` of the trait's parameter, as
/// iced's `Widget::draw` takes `&mut Renderer`, has the runner's stand-in:
/// the program's `Mood` and frames of it cross as it, and the crate's
/// concrete `drawn_all` lends each the canvas it makes, which the
/// program's `draw` marks. The output is `cargo run`'s.
#[test]
fn a_crate_traits_mut_parameter_input_is_lent_to_the_programs_impl() {
    let root = lane(Some("framed_drawn.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "|calm| ~plain~ ||~deep~|| \n");
}

/// A crate trait's provided method on the program's type, as iced's
/// `Widget::_boxed(self) where Self: Sized` that `column!` calls on a
/// program's widget, takes the value as the trait's runner stand-in: the
/// program's `Mood` and frames of it call `Shown::held`, by method and by
/// path, and `is_void(&self)` of the supertrait `Meta` lends the value as
/// its object. The output is `cargo run`'s, and a save in the live session
/// that holds a new program type in a new nesting prints `cargo run`'s
/// output with no new runner build.
#[test]
fn a_crate_traits_provided_method_takes_the_programs_value_as_its_stand_in() {
    let root = lane(Some("framed_held.rs"));
    let saved = printed_then_saved(&root, "framed_held_more.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert_eq!(
            rawr,
            "(calm)\n(~plain~)\n(|~deep~|)\n(!|two|!)\nfalse true\n"
        );
    });
    assert_eq!(saved, cargo_printed(&root));
    assert!(saved.ends_with("(|#3 items#|)\nfalse\n"), "{saved}");
}

/// A crate trait's provided method on the program's frame of a crate
/// value whose type parameter only the frame's impl fixes, as iced's
/// `Widget::_boxed(container(text(..)))` gives the text the container's
/// `Theme` through `impl Widget for Container<'_, W, Theme> where W:
/// Widget<Message, Theme, Renderer>`: the frame's `impl<S: Drawn<Canvas>>
/// Drawn<Canvas>` fixes the swatch's canvas by the crate's impl for
/// `Swatch<Canvas>`, as rustc infers it. The output is `cargo run`'s.
#[test]
fn a_program_impls_bound_fixes_what_a_crate_value_in_it_leaves_open() {
    let root = lane(Some("framed_drawn_boxed.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "|%teal| #|%rust|# ~calm \n");
}

/// `rawr-import run` with `events::framed` opened, and `cargo run`, on the
/// project at `root`: each one's stdout, once each has succeeded.
fn framed_and_cargo(root: &std::path::Path) -> (String, String) {
    let output = |mut command: Command| {
        let run = command
            .current_dir(root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    (output(rawr), output(cargo))
}

/// A crate generic type's field of its palette's class, a crate's
/// `Box<dyn Fn(&P) -> char + 'a>`, as iced's `Container` holds its
/// `StyleFn`: `Ink::default()` through the crate-bounded parameter `Ink`,
/// which shadows the crate's `Ink` as iced's `Theme` shadows its `use
/// crate::core::Theme`, is at the crate's `Ink` the crate's item, as
/// iced's `Theme::default()` is, and of the two impls' `default`s of `Ink`
/// (`Palette`'s and `Marking`'s) the one of the trait `Ink: Palette`
/// names, as rustc selects it; the
/// box native code makes crosses back to native code's `paint(&self,
/// &EdgeFn)` as itself, and so does the program's closure, boxed by the
/// runner, which lends the closure the crate's `&Ink`. A crate function
/// given as the class, as iced's `.style(container::rounded_box)`, takes
/// the `&Ink` as its own type though the box the program made carries no
/// witness of it. The output is `cargo run`'s.
#[test]
fn a_crate_boxed_closure_crosses_from_native_code_and_from_the_program() {
    let root = lane(Some("framed_classed.rs"));
    let (rawr, cargo) = framed_and_cargo(&root);
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "+\n#\n=\n");
}

/// A crate module's generic code that calls another crate's generic code
/// through its crate's re-export, as iced_widget's `Container::diff` calls
/// iced_core's `Tree::diff_children` through `crate::core::widget::tree`:
/// the check opens `events::tally`, which is `parts`' module, so
/// `framed`'s `crate::tally::tallied` is that module's program module and
/// runs from `parts`' source. The runner holds no instance of `tallied`.
/// The output is `cargo run`'s.
#[test]
fn a_crate_module_reexported_from_another_crate_runs_from_its_source() {
    let root = lane(Some("framed_tallied.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "0:3 1:5 2:8\n0:calm 1:deep\n");
    let adapters = root.join("target/rawr/runner/rawr-crates/adapters-events/src");
    let bound = adapter_sources(&adapters);
    assert!(!bound.contains("tally::tallied"), "{bound}");
}

/// A local annotated with a parameter's associated type, `let out:
/// S::Out`, in a program function rawr compiles once per instantiation
/// (its bound is a crate trait): each instance reads the annotation at its
/// own type, as rustc does.
#[test]
fn a_local_annotated_with_a_parameters_associated_type_runs_in_an_instance() {
    let root = lane(Some("projected.rs"));
    let rawr = printed_in(&root);
    assert_eq!(rawr, "step 2\ncount 2\ncount 1");
    assert_eq!(format!("{rawr}\n"), cargo_printed(&root));
}

/// A save that boots the program at its own message, which the runner
/// holds no instance at, runs the crate's generic `booted` from source.
/// Its body declares a type and its impl of a crate trait, and hands the
/// type, at `booted`'s own parameter, to a generic `run`, as iced's
/// `application` builds its block's `Instance` and runs it. Each output is
/// `cargo run`'s.
#[test]
fn a_crate_body_calls_a_generic_function_at_its_blocks_own_type() {
    let root = lane(Some("booted.rs"));
    let saved = printed_then_saved(&root, "booted_framed.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert_eq!(rawr, "calm 2 on Pool\n");
    });
    assert_eq!(saved, cargo_printed(&root));
    assert_eq!(saved, "calm 2 on Pool\ndeep 1 on Pool\n");
}

/// A crate's generic type run from source at the program's message names
/// a native alias of a pinned boxed object with an associated-type
/// binding, `Pin<Box<dyn Source<Item = i64> + Send>>`, in its bound and its
/// field, as iced_futures's subscription `Runner` names `EventStream`
/// (D1142). Naming it is no use: the body holds native code's pin in
/// place and hands it back to native code, which polls it. The start
/// holds the generic at a number; the save runs it from source. The
/// output is `cargo run`'s.
#[test]
fn a_crate_generic_type_holds_a_native_pinned_object_its_alias_names() {
    let root = lane(Some("fed.rs"));
    let saved = printed_then_saved(&root, "fed_messages.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert_eq!(rawr, "11\n");
    });
    assert_eq!(saved, cargo_printed(&root));
    assert_eq!(saved, "11\n12\n");
}

/// A crate's private enum that only its generic code builds, sends through
/// a native channel and reads, as iced_winit's `Control` crosses
/// futures's `mpsc::unbounded`, runs from source with that code at the
/// program's message, and the channel holds it as the class (D1143):
/// what it delivers, a send its closed channel rejects and a cancelled
/// receiver's queue, whose native notes are each dropped once. The output
/// is `cargo run`'s.
#[test]
fn a_crate_private_enum_only_its_generic_code_holds_crosses_a_native_channel() {
    let root = lane(Some("steered.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(
        printed,
        "ahead 0, ahead 1, held 2, Stop\ndropped 1\nfailed true, dropped 2\ncancelled, dropped 3"
    );
}

/// A crate's generic `run` at the program's type boxes and pins a private
/// async fn's future as `Pin<Box<dyn Future<Output = ()>>>`, holds it in its
/// body's own struct beside a `Context` of a native waker, and polls it by
/// hand from a native event loop's callbacks, as iced_winit's `run` polls
/// `run_instance` from its `Runner` (D1142.6): several polls, one that
/// ends, and one dropped before it ends, which lets go of what it holds.
/// The output is `cargo run`'s.
#[test]
fn a_crate_generic_fn_polls_its_pinned_boxed_future_from_native_callbacks() {
    let root = lane(Some("instanced.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(
        printed,
        "event 1 seen 1, event 2 seen 3, event 3 seen 6, polls 3, done false, held 1\n\
         event 1 seen 1, stop 2, polls 2, done true, held 1"
    );
}

/// A crate's generic code at the program's message pushes pinned boxed
/// objects, `Pin<Box<dyn Source<Item = M> + Send>>`, into a crate's
/// generic collection made by `Merged::new()`, as iced's `Task::batch`
/// pushes its tasks' `BoxStream`s into futures's `SelectAll::new()`: the
/// collection's type argument is the object at its binding, its auto trait
/// and its pin (D1142.4), where it was refused as a crate's type argument.
/// The output is `cargo run`'s.
#[test]
fn a_crate_generic_collection_holds_pinned_boxed_objects_at_the_programs_item() {
    let root = lane(Some("batched.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "3 [Added(1), Noted(\"one\"), Idle, Added(2)]");
}

/// A crate's generic code at the program's message calls a blanket
/// extension trait's method on a native trait object, `first.chain(second)`
/// of two `Pin<Box<dyn Source<Item = M> + Send>>`, as iced's `Task::chain`
/// calls futures-util's `StreamExt::chain` on a `BoxStream`. rustc selects
/// the method through `impl<T: Source + ?Sized> SourceExt for T` at the
/// pinned box, which is a `Source` itself. The output is `cargo run`'s.
#[test]
fn a_blanket_extension_traits_method_runs_on_a_native_trait_object() {
    let root = lane(Some("chained.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "[Added(1), Added(2), Noted(\"one\"), Idle]");
}

/// A crate's generic code at the program's message lends a field of a
/// local of its module's generic struct mutably, as iced's
/// `Instance::update` lends `&mut self.state`. The struct's native instance
/// can't lend the field as a place, so it runs from source (D1120.2),
/// alone, where every native callee of the body ran from source after
/// "`&mut` of a value that is not a place". The output is `cargo run`'s.
#[test]
fn a_mutable_borrow_of_a_crate_generic_structs_field_runs_the_struct_from_source() {
    let root = lane(Some("held.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "[Added(1), Added(2), Idle]");
}

/// A crate's generic code at the program's message builds a variant of
/// its module's private enum and stores it in a public handle's private
/// field, as iced_runtime's `Task::abortable` builds
/// `InternalHandle::Manual(handle)` into its `Handle`, where it failed
/// "can't run `abortable` from source". Native code holds the enum, so it
/// keeps its wrapper (D1143.1), and the generic code builds it through its
/// structural surface, compiled in its module (D1130.3). The handle's
/// native methods match it later, its `Drop` too. The output is `cargo
/// run`'s.
#[test]
fn a_crate_generic_body_builds_a_private_enum_a_public_type_holds() {
    let root = lane(Some("aborted.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(
        printed,
        "[Added(1), Added(2), Idle] false\ntrue\n[Added(3), Idle] false\ntrue"
    );
}

/// A crate module run from source re-exports a crate's type, `pub use
/// parts::Code`, whose name `parts::keyboard::Code`, which its generic
/// code reaches, shares, as iced's root re-exports `iced_core::Code`
/// beside `iced_core::keyboard::key::Code`: the module binds the derives
/// of the type its import resolves to only where the prepared set holds
/// that type, never another of its name. The output is `cargo run`'s.
#[test]
fn a_re_exported_type_binds_its_derives_only_where_the_prepared_set_holds_it() {
    let root = lane(Some("coded.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "[Added(1), Idle] KeyA");
}

/// A crate generic entry point run from source hands the program's
/// methods to a native generic builder, as iced's `run` hands them to its
/// `application`: `update` is taken through `UpdateFn`, which has an impl
/// for `()` beside the one for every `Fn`, so it crosses as the program's
/// function, never as `()`. `view` is taken through `ViewFn`, whose widget
/// `W` the program's frame makes of a script string at `'static`, so it
/// comes out of a region anchored on lasting pins. The output is `cargo
/// run`'s.
#[test]
fn a_from_source_entry_point_hands_the_programs_update_to_a_native_builder() {
    let (rawr, cargo) = both_printed("launched.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("last view many"), "{rawr}");
}

/// A program with nothing to update passes `()` where a crate takes `impl
/// UpdateFn<State, Message>`, as iced's `run((), view)` does: rustc picks
/// the trait's impl for `()` by the argument's type, beside the one for
/// every `Fn`, where the program calls the native builder with its
/// functions in slots and where an entry point run from source calls it
/// with a function value. The output is `cargo run`'s.
#[test]
fn a_unit_update_takes_the_crates_impl_for_unit_beside_the_programs_functions() {
    let (rawr, cargo) = both_printed("unitupdate.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr.matches("last view still").count(), 2, "{rawr}");
}

/// A program whose state is an `i64` hands `update(&mut i64, Message)` to
/// an entry point run from source: the function value fills `impl
/// UpdateFn<i64, Message>` by the trait's impl for every `Fn`, as rustc
/// picks it by the argument's type, never by the one for `()`. The output
/// is `cargo run`'s.
#[test]
fn a_function_value_over_a_numbers_place_takes_the_crates_impl_for_fn() {
    let (rawr, cargo) = both_printed("counted.rs", "Increment");
    assert_eq!(rawr, cargo);
    assert!(rawr.contains("last view many"), "{rawr}");
}

/// A crate module run from source re-exports a type through a crate only
/// its own crate depends on, `pub use self::core::Code` with `use
/// relay::core`, as iced's root does through `use iced_winit::core`: the
/// prepared set spells its modules from each crate a linked crate depends
/// on, so the type's binding maps. The output is `cargo run`'s.
#[test]
fn a_type_named_through_a_crate_only_a_linked_crate_depends_on_maps() {
    let root = lane(Some("relayed.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "[Added(1), Idle] KeyB");
}

/// A crate generic type's `Debug` at the program's message names the
/// message's type by `std::any::type_name::<T>()`, as iced_runtime's
/// `impl<T> Debug for Task<T>` does, run from source with the code that
/// formats it. The output is `cargo run`'s.
#[test]
fn a_crate_generic_types_debug_names_its_parameter_by_type_name() {
    let root = lane(Some("units.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "Units<crossing::Message> { units: 2 }");
}

/// A crate root's generic fn run from source whose argument-position
/// `impl` names a child module's trait by its path checks, as `iced::run`
/// takes `impl application::UpdateFn<State, Message> + 'static`. The
/// child has a program module of its own, and the registry's glob binds a
/// module of its forwarders by the child's name. The name is the declared
/// child, at its route, as rustc's `mod` shadows the glob, so the bound is
/// the crate's trait, where it failed E0405 `cannot find trait UpdateFn`.
/// The child's own `use crate::tint;` names the root's child the same way,
/// in a struct field's type, as iced's `Application` holds its
/// `window::Settings`, where it failed E0433 `tint`. It runs: the body's
/// `update.update(&mut folded.state, message)` calls the trait's method
/// through its blanket impl over `Fn` on the program's function, as
/// iced's `Instance::update` does, which had no runtime binding. The
/// output is `cargo run`'s.
#[test]
fn a_crate_generic_fns_impl_argument_names_a_child_modules_trait_by_its_path() {
    let root = lane(Some("reduced.rs"));
    let printed = printed_in(&root);
    assert_eq!(printed, cargo_printed(&root).trim_end());
    assert_eq!(printed, "total 7, seen [\"one\"]");
}

/// A crate's private enum that a native type holds in a field keeps its
/// wrapper, so the crate's generic code at the program's message, which
/// sends one through a native channel, is refused at check, at that use,
/// naming the native type that holds it (D1143.1, D1121.4).
#[test]
fn a_crate_private_enum_a_native_type_holds_is_refused_in_a_native_channel() {
    let root = lane(Some("latched.rs"));
    let mut rawr = crate::support::rawr_import();
    let run = rawr
        .arg("check")
        .arg(&*root)
        .current_dir(&*root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .env("RAWR_HOME", crate::support::runtime_home())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(
        stderr.contains(
            "can't run `relatched` from source: the crate's private type `Latch` is also used \
             in compiled code, in the field of `Latched`"
        ),
        "{stderr}"
    );
    // Labelled at that use in the crate's file, not at the program's start.
    assert!(stderr.contains("events/src/latched.rs:32:59"), "{stderr}");
    assert!(!stderr.contains("src/main.rs:1:1"), "{stderr}");
}

/// A crate type's generic method run from the crate's source whose bound
/// names a crate trait by the single name the module's `use` binds
/// (`use crate::framed::Shown;` then `&impl Shown`), as iced's
/// `Tree::new(widget: &impl Widget<..>)` does, takes a crate label and the
/// program's own `Shown` type. The output is `cargo run`'s.
#[test]
fn a_crate_trait_a_source_module_imports_by_name_bounds_its_generic_method() {
    let root = lane(Some("tinted_labelled.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "1:calm\n1:BRIGHT\n");
}

/// A crate generic type run from the crate's source gives its field to a
/// crate type's generic method as `std::slice::from_mut(&mut self.item)`,
/// and that method, run from source over the crate's native value, lends
/// the value's own field `&mut self.labels` to a generic function, as
/// iced's `Container::diff` calls `Tree::diff_children`, which hands
/// `&mut self.children` on. A program call lends a local array to the
/// method too. The runner holds no instance of the generic function; the
/// instance at the crate's own `Label` has fixed arguments, so it may be
/// native code's (D1121.8, D1130.1). The output is `cargo run`'s.
#[test]
fn a_crate_generic_method_takes_a_field_as_a_slice_and_lends_a_native_field() {
    let root = lane(Some("tinted_tallied.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "[\"calm\"]\n[\"BRIGHT\"]\n[\"NEW\"]\n");
    let adapters = root.join("target/rawr/runner/rawr-crates/adapters-events/src");
    let bound = adapter_sources(&adapters);
    assert!(
        !bound.contains("diff_children"),
        "diff_children is bound:\n{bound}"
    );
}

/// A call in an instance of a generic function takes a parameter its
/// impl leaves open from the function's own bound, as rustc selects the
/// where-clause: `item.label()` under `impl Diffed<Note>` at
/// `Tallied<Tallied<Note>>` diffs at `Note`, as iced's `Container` diffs
/// its content at the `Message` of its `W: Widget<Message, ..>`.
#[test]
fn a_call_in_an_instance_takes_an_open_parameter_from_the_callers_bound() {
    let root = lane(Some("tinted_noted.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "[note]\n[[note]]\n");
}

/// A program's value boxed as a crate trait's object whose method takes a
/// `&mut dyn` of another crate trait, as iced's `Widget::operate(&mut dyn
/// Operation)`, beside a crate value boxed as the same object, runs as
/// cargo runs it: the crate walks both through the trait. The output is
/// `cargo run`'s.
#[test]
fn a_program_value_boxed_as_a_crate_object_that_takes_a_mut_object_runs() {
    let (rawr, cargo) = both_printed("framed_walked.rs", "");
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "calm");
}

/// A crate's generic impl of its trait for a concrete crate type, `impl<M>
/// Diffed<M> for Label`, at the program's `Note` over native labels, runs
/// as cargo runs it. The program's `Note` meets the impl's bounds through
/// its stand-in, which forwards the program's own `Diffed` impl (D594), so
/// the instance is native at the stand-in (D1120.2): iced's `impl<Message,
/// ..> Widget<..> for Text` at the program's message is the same.
#[test]
fn a_crate_generic_impl_for_a_crate_type_runs_from_source_at_the_programs_arguments() {
    let root = lane(Some("tinted_marked.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "[\"calm\", \"deep\"]\n[\"note\"]\n[calm]\n[[deep]]\n");
}

/// A crate impl's generic body calls its parameter's bound method,
/// `self.item.width()` of `S: Diffed<M>`, and the instance's type `Label`
/// has an inherent builder `width(self, usize)` too: rustc resolves the
/// call in the generic body, through the bound, so each instance calls
/// `Diffed::width`, as iced's `Container::diff` calls `Widget::size` of a
/// `Text`. The program's own `Label(..).width(3)` is the inherent one.
#[test]
fn a_call_through_a_generic_bodys_bound_keeps_the_trait_method_at_each_instance() {
    let root = lane(Some("tinted_widths.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "6\n8\n6\n[x  ]\n");
}

/// A crate's generic code runs from source at the program's `Note` over a
/// native `Mark`, whose impl is at any `M`, as iced's `Tree::diff` runs
/// over a native `Text` at the program's `Message`. `Self::of(item)` in the
/// opened `impl Tally` is its generic `of` from source at the instance's
/// types, as iced's `Self::new(new)` is, and so is `Tally::of(item)`
/// written in a generic function. The instance of `rediff` a call of the
/// program's makes is read for its own calls. A native `Mark`'s `seen`
/// takes the program's `Note` from the generic body's bound. The output
/// is `cargo run`'s.
#[test]
fn a_crate_generic_methods_self_call_runs_from_source_at_the_programs_types() {
    let root = lane(Some("tinted_rediffed.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[\"leaf\"]\n[\"note\"]\n[\"note\"]\n\
         [\"0:tallied@0\", \"tallied\", \"[leaf!01]\"]\n"
    );
}

/// A crate's generic code run from source reads a native `Vec<Node>` it
/// borrows of a native node as the native vector it is, as iced's
/// `diff_children_custom` reads `&mut self.children` of a `Tree`: its
/// `len`, `truncate` and `extend` are the vector's own, and `iter_mut`
/// lends each node where it is. The output is `cargo run`'s.
#[test]
fn a_crate_generic_body_reads_a_lent_native_vector_as_its_own() {
    let root = lane(Some("tinted_regrown.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[\"1:a\", \"1:b\"]\n[\"1:a\", \"1:c\", \"1:b\", \"1:d\", \"1:e\", \"1:f\"]\n"
    );
}

/// Native code lends a program's impl a crate trait's object, `&mut dyn
/// Visit`, through the trait's stand-in, as iced's `UserInterface` lends
/// a widget's `operate` its `&mut dyn Operation<()>`: the program calls
/// the object's `&mut self` method, which native code dispatches by the
/// object's vtable, and its `traverse(&mut |visit| ..)` with a closure
/// that passes the object native code lends it on to the item's impl, as
/// iced's `Container::operate` does. The closure's parameter takes the
/// method's `&mut dyn Visit` (`dyn Visit<()>`, its default), as rustc
/// reads it. The object the closure was lent goes on to a crate item's
/// native `operate` as the native object it is, beside the item's own
/// `&mut self`, as a native `Text`'s `operate` takes the operation iced's
/// `Container` passes on. So does a `&mut Sink<'_>` native code lends, a
/// type that carries a lifetime, as a native `Text`'s `update` takes the
/// `&mut Shell<'_, Message>` iced's `Container` passes on. The output is
/// `cargo run`'s.
#[test]
fn a_crate_traits_object_lent_mutably_takes_the_programs_calls() {
    let root = lane(Some("tinted_visited.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[\"tallied\", \"-calm\"]\n[\"tallied\", \"-tallied\", \"--deep\"]\n\
         [\"tallied\", \"-leaf!\"]\n[\"tallied\", \"leaf!\"]\n"
    );
}

/// M1's scroll save at iced_widget's `Scrollable::operate`, which calls
/// `operation.scrollable(.., state)` on the `&mut dyn Operation` native
/// code lends it, with its own private `State`: a save first uses a crate
/// widget whose `labels` hands its private state to the native probe's
/// method as `&mut dyn Scrolled`. The widget and its state run from source
/// (D1152.5), so the running build holds the method at no instance of the
/// state; the state crosses as `Scrolled`'s stand-in instead (D1156.2),
/// lent mutably, and the native probe's moves of it are the widget's
/// (D1113). The state's private `shifted` then calls `Modifiers::shift`
/// of the `impl` beside the macro that writes `Modifiers`, as
/// `State::update` does, which the running build binds from rustc's
/// record (D1157.2). The save takes effect in place, with nothing rebuilt.
#[test]
fn a_save_that_lends_a_crate_objects_method_its_own_state_as_another_object_takes_effect() {
    let tinted = "text(\"tinted\"),";
    let text = CROSSING.read("variants/via_boxed.rs");
    assert!(text.contains(tinted), "{text}");
    let root = CROSSING.lease(&[("src/main.rs", &text)]);
    let main = root.join("src/main.rs");
    let mut run = start(
        &root,
        &[
            ("EVENTS_COUNT", PathBuf::from("3000")),
            ("EVENTS_STOP", root.join("stop")),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
            ("RAWR_VERBOSE", PathBuf::from("1")),
        ],
    );
    run.until(|line| line.starts_with("2 view "));
    let heard = run.seen.len();
    fs::write(
        &main,
        text.replace(
            tinted,
            &format!("{tinted}\n            events::probes::Probing(1u8),"),
        ),
    )
    .unwrap();
    run.until_unless(
        |line| line.contains(" view ") && line.contains("probed list@3 list@5 5 false"),
        |line| line.contains("previous build still running") || line.starts_with("2000 view "),
    );
    fs::write(root.join("stop"), "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    let rebuilt = run.seen[heard..]
        .iter()
        .filter(|line| {
            line.contains("rawr: rebuilding: ")
                || line.contains("restarting")
                || line.contains("not covered")
        })
        .collect::<Vec<_>>();
    assert!(rebuilt.is_empty(), "{}", run.seen.join("\n"));
}

/// A crate's generic impl of its trait for `&str`, which the crate
/// compiles, at the program's string: the opened `Tallied<S>` impl runs
/// from source at `S = &str` and calls the string's `label(&mut self)` and
/// `width(&self)` at the program's `Note`, which its bound gives, as
/// iced's `Container` over `container("")` calls the string's
/// `Widget::tag`. Native code's ask for what it lifts runs the provided
/// `lifted` the impl leaves to the trait from the trait's source, as
/// iced's `overlay` of a string does. The output is `cargo run`'s.
#[test]
fn a_crate_generic_impl_for_str_runs_its_borrowing_methods_at_the_programs_string() {
    let root = lane(Some("tinted_texted.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "(\"['leaf']\", 6)\n(0, [\"0:tallied\", \"0:'leaf'\"])\n"
    );
}

/// Native code lends a program's impl a node it owns, as iced's
/// `UserInterface` lends a widget's `operate` its `&mut Tree`: the impl
/// walks the node's children through the crate's `Spot::iter_mut(&mut
/// node.children)` inside a `traverse` closure, and `Spot::iter(&node.
/// children)`, whose items borrow the children, and passes each child on to
/// the item's impl. The children are lent where they are for the rest of
/// the scope, and each item's `&mut Node` and `&Node` is lent from the
/// frame's region, lazily, as rustc runs the iterator. A native item's
/// `seen` takes the `&Node` `Spot::iter` lends, as iced's native `Text`
/// takes the `&Tree` in `Container::mouse_interaction`. The output is
/// `cargo run`'s.
#[test]
fn a_crate_iterator_over_a_lent_slice_lends_each_item_to_the_program() {
    let root = lane(Some("tinted_walked.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "[\"0:tallied@0\", \"1:calm@1\", \"tallied\", \"-calm\", \"[calm11]\"]\n\
         [\"0:tallied@0\", \"1:tallied@1\", \"2:deep@2\", \"tallied\", \"-tallied\", \"--deep\", \"[[deep11]1]\"]\n\
         [\"0:tallied@0\", \"tallied\", \"[1]\"]\n\
         [\"0:tallied@0\", \"tallied\", \"[leaf!01]\"]\n"
    );
}

/// A crate trait's provided method whose signature can't cross, as
/// iced's `Widget::overlay`, runs from the trait's source where the impl
/// rustc selects leaves it to the trait: for the crate's native `Mark`,
/// the crate's `Label`, whose impl runs from source, and the program's
/// `Note`. The body's own call of `label` is each item's, natively for
/// `Mark` at the program's `Note`. The output is `cargo run`'s.
#[test]
fn a_crate_traits_provided_method_that_cant_cross_runs_from_the_traits_source() {
    let root = lane(Some("tinted_lifted.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "(0, [\"0:tallied\", \"0:calm\"])\n\
         (0, [\"0:tallied\", \"0:leaf\"])\n\
         (0, [\"0:tallied\", \"0:tallied\", \"0:note\"])\n"
    );
}

/// Native code asks a program's value for what it lifts out of a node it
/// lends, as iced's `UserInterface` asks the root widget for its
/// `overlay<'b>(&'b mut self, tree: &'b mut Tree, ..)`. The value crosses
/// as the trait's stand-in. The program's impl gives back what a native
/// item it holds lifts, borrowed from the item and the node for `'b`, as
/// `Container::overlay` gives its content's: the stand-in's call runs in a
/// lending region at `'b`, where the native call borrows both and leaves
/// its output. A program type whose impl leaves the method to the trait
/// runs the trait's body over the stand-in's defaults, which the value
/// keeps as long. The output is `cargo run`'s.
#[test]
fn a_native_output_that_borrows_its_receiver_and_a_lent_node_crosses_back_through_the_stand_in() {
    let root = lane(Some("tinted_overlaid.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(
        rawr,
        "(1, [\"0:tallied\", \"0:up^\"])\n\
         (0, [\"0:note\"])\n"
    );
}

/// Native code asks a program's value for what it hoists out of a node,
/// as iced's `UserInterface` asks a from-source `Scrollable` for its
/// `overlay`. The program's impl asks a native holder it keeps at a span
/// it made itself, which the runner's arena holds, as `Scrollable::overlay`
/// asks its content at `&(viewport + offset)`. The adapter of that call
/// lends the arena while it reaches the span, and takes it back inside,
/// so no adapter holds it across the reach (D1199.5). The output is
/// `cargo run`'s.
#[test]
fn a_native_call_inside_a_stand_ins_lending_call_reads_a_value_the_arena_holds() {
    let root = lane(Some("tinted_hoisted.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "(1, [\"0:pole^1\"])\n");
}

/// Native code lends a program's impl a `&mut Sink<'_>`, a type that
/// carries a lifetime, as iced's `UserInterface::update` lends a
/// from-source `Scrollable::update` a `&mut Shell<'_, Message>`. The impl
/// passes it on to a native child's method, as `Scrollable::update` passes
/// its shell on to its native `Column`'s `update`. The child's adapter is
/// lent the sink at the caller's lifetime: the signature names no
/// `'static` there, so no input is lent at `'static` (D1142.4). Before,
/// the impl writes through the `&mut Count` the lent sink's `count_mut()`
/// gives, as `Scrollable::update` writes through the lent shell's
/// `input_method_mut()`: each access reaches the sink through its lend.
/// The output is `cargo run`'s.
#[test]
fn a_program_impl_passes_a_lent_sink_on_to_a_native_method() {
    let root = lane(Some("tinted_forwarded.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "([\"forward\", \"leaf!\"], 2)\n");
}

/// A save that maps a crate's generic layer at the program's message runs
/// the map from source, since the runner holds no instance of it. The
/// map's impl names a crate trait in its signature through a module's
/// `use` and that module's re-export of its child's trait, as iced_core's
/// `overlay::Map` writes `&mut dyn widget::Operation` after `use
/// crate::widget;`, where `widget` says `pub use operation::Operation;`.
/// rustc resolves the path through both modules to the crate's trait. Its
/// body names a variant through `gauge`'s re-export of its private child's
/// enum, as iced_core's `Shell::new` writes `window::RedrawRequest::Wait`,
/// and the child imports its parent's private import, as iced_core's
/// `layout::flex` writes `use crate::layout::Vector;`. A block of the
/// impl's body imports a module, which an impl the block declares names
/// in its header and the body names in a call, as iced_widget's `opaque`
/// writes `use crate::core::widget::tree::{self, Tree};` and `tree::Tag`.
/// Each output is `cargo run`'s.
#[test]
fn a_crate_impl_names_a_trait_through_a_modules_reexport_of_its_child() {
    let root = lane(Some("layered.rs"));
    let saved = printed_then_saved(&root, "layered_mapped.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert_eq!(rawr, "Under\n[\"note\"]\n");
    });
    assert_eq!(saved, cargo_printed(&root));
    assert_eq!(
        saved,
        "Under\n[\"Under\", \"-map\", \"twice\", \"twice\", \"note\"]\n"
    );
}

/// A save that posts the program's message on a crate's generic bus runs
/// its `push` from source, since the runner holds no instance at the
/// program's type. The body calls its module's private constructor and
/// method of a concrete type, `Receipt::new()` and `receipt.holders()`,
/// as iced_core's `Bus::push` does, which rustc lets the module call
/// (D1120.3). Each output is `cargo run`'s.
#[test]
fn a_crate_generic_body_calls_its_modules_private_methods_from_source() {
    let root = lane(Some("posted.rs"));
    let saved = printed_then_saved(&root, "posted_message.rs", |root, rawr| {
        assert_eq!(rawr, cargo_printed(root));
        assert_eq!(rawr, "(1, 1)\n");
    });
    assert_eq!(saved, cargo_printed(&root));
    assert_eq!(saved, "(1, 1)\n(1, 1)\n(2, 1)\n");
}

/// A crate call whose trait argument the call leaves open and none of its
/// item's inputs or output names fails at check, at the call: the
/// runner's rustc couldn't infer it either, and its build once failed.
#[test]
fn a_crate_call_with_an_open_trait_argument_fails_at_check() {
    let root = lane(Some("tinted_unfixed.rs"));
    let mut rawr = crate::support::rawr_import();
    let run = rawr
        .arg("check")
        .arg(&*root)
        .current_dir(&*root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .env("RAWR_HOME", crate::support::runtime_home())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(
        stderr.contains(
            "error: cannot use `events::tinted::Diffed::label` here: type annotations needed: \
             cannot infer type of the type parameter `M` (E0282)"
        ) && stderr.contains("--> src/main.rs:14:"),
        "{stderr}"
    );
}

/// A program's own call of a native method whose output keeps its `&mut`
/// receiver and a `&mut` input, beside an input borrowed for the call
/// alone, as iced's `overlay(tree, layout, renderer, ..)`, is refused at
/// check where no stand-in's lending region can hold what it keeps.
#[test]
fn a_native_call_that_keeps_its_receiver_outside_a_lending_method_fails_at_check() {
    let root = lane(Some("tinted_unlent.rs"));
    let mut rawr = crate::support::rawr_import();
    let run = rawr
        .arg("check")
        .arg(&*root)
        .current_dir(&*root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .env("RAWR_HOME", crate::support::runtime_home())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(
        stderr.contains("events::visits::Lift::lifted_at")
            && stderr.contains("its output keeps its `&mut` receiver and a `&mut` input borrowed")
            && stderr.contains("--> src/main.rs:15:"),
        "{stderr}"
    );
}

/// A program's own call of its generic impl's method whose instance calls
/// a native method that keeps its `&mut` receiver and a `&mut` input
/// beside a call-only borrow, as a program's `Widget::overlay` asks its
/// content for its overlay, is refused at check: the body runs only where
/// native code calls it, in the region that lends what the output keeps
/// (#2698).
#[test]
fn a_programs_own_call_of_a_method_that_runs_only_where_native_code_lends_fails_at_check() {
    let root = lane(Some("tinted_raised.rs"));
    let mut rawr = crate::support::rawr_import();
    let run = rawr
        .arg("check")
        .arg(&*root)
        .current_dir(&*root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .env("RAWR_HOME", crate::support::runtime_home())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(
        stderr.contains("its body calls `events::visits::Lift::raised`")
            && stderr.contains("--> src/main.rs:23:"),
        "{stderr}"
    );
}

/// A crate trait's `&mut self` method of its impl for `&str` that makes
/// the string another one, called through a generic body's bound, gives
/// it back: the program's string is copied in and stored back after the
/// call, as a `&mut String` input is. The output is `cargo run`'s.
#[test]
fn a_crate_str_impls_mut_self_method_gives_the_program_its_new_string() {
    let root = lane(Some("tinted_trimmed.rs"));
    let output = |mut command: Command| {
        let run = command
            .current_dir(&*root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
        stdout
    };
    let mut rawr = crate::support::rawr_import();
    rawr.arg("run")
        .arg(&*root)
        .env("RAWR_HOME", crate::support::runtime_home());
    let mut cargo = Command::new("cargo");
    cargo.args(["run", "-q"]);
    let (rawr, cargo) = (output(rawr), output(cargo));
    assert_eq!(rawr, cargo);
    assert_eq!(rawr, "4 [calm]\n");
}

/// What a live session of `rawr-import run` on the project at `root`
/// prints once a save of `variant` as its `main.rs` restarts its program in
/// the same session: the restarted program's stdout. `first` looks at the
/// project as the start left it, with what the started program printed. The program stays until the
/// file `EVENTS_STOP` names exists, so the save reaches it running. The
/// save builds no runner: the store holds no runner the start didn't.
fn printed_then_saved(
    root: &std::path::Path,
    variant: &str,
    first: impl FnOnce(&std::path::Path, &str),
) -> String {
    const WAITING: &str = "waiting";
    let stop = root.join("stop");
    let _ = fs::remove_file(&stop);
    let mut run = crate::support::start(
        root,
        &[
            ("EVENTS_STOP", stop.clone()),
            ("RAWR_MCP_EVENTS", root.join("events.jsonl")),
        ],
    );
    let printed = |seen: &[String]| {
        seen.iter()
            .filter(|line| !line.starts_with("stderr: ") && *line != WAITING)
            .fold(String::new(), |text, line| text + line.as_str() + "\n")
    };
    run.until(|line| line == WAITING);
    let started = printed(&run.seen);
    let heard = run.seen.len();
    let built = runners(&root.join("target/rawr/store"));
    first(root, &started);

    fs::write(
        root.join("src/main.rs"),
        CROSSING.read(&format!("variants/{variant}")),
    )
    .unwrap();
    run.until(|line| line == WAITING);
    let saved = printed(&run.seen[heard..]);
    fs::write(&stop, "").unwrap();
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
    // The store may prune a runner an earlier test built, never add one.
    let after = runners(&root.join("target/rawr/store"));
    assert!(
        after.iter().all(|runner| built.contains(runner)),
        "{after:?} beside {built:?}:\n{}",
        run.seen.join("\n")
    );
    saved
}

/// What `cargo run` of the project at `root` prints.
fn cargo_printed(root: &std::path::Path) -> String {
    let run = Command::new("cargo")
        .args(["run", "-q"])
        .current_dir(root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
    stdout
}

/// Each runner executable under `store`, with when it was written.
fn runners(store: &std::path::Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut found = Vec::new();
    let mut pending = vec![store.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .file_name()
                .is_some_and(|name| name == "rawr-generated-runner")
            {
                found.push((path, entry.metadata().unwrap().modified().unwrap()));
            }
        }
    }
    found.sort();
    found
}
