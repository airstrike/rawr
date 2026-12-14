//! Widgets in the shape of iced's checkbox, slider and tooltip examples:
//! an `Option` of a callable, a crate function where a style closure goes,
//! a widget invariant in the lifetime of the label it borrows, an opaque
//! `impl Widget` a function gives, an application an opaque `impl Program`
//! carries, a field of a type whose `Default` the crate derives, and, in
//! the shape of iced's pick_list, a choice of script values and a string
//! literal as a widget, and, in the shape of iced's events and
//! url_handler, an application's subscription to the messages the state
//! listens for.

use std::borrow::Cow;
use std::fmt::Debug;

use crate::widgets::Widget;

/// What a style function gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Its tone.
    pub tone: u8,
}

/// A control's status.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    /// It takes presses.
    Active,
    /// It takes none.
    Disabled,
}

/// The primary style, by the theme and the status.
pub fn primary(_theme: &crate::Theme, status: Status) -> Style {
    Style {
        tone: match status {
            Status::Active => 1,
            Status::Disabled => 2,
        },
    }
}

/// The secondary style, by the theme and the status, of the same
/// signature as `primary`, as iced's `button::secondary`.
pub fn secondary(_theme: &crate::Theme, status: Status) -> Style {
    Style {
        tone: match status {
            Status::Active => 3,
            Status::Disabled => 4,
        },
    }
}

/// A rounded box, by the theme.
pub fn rounded_box(_theme: &crate::Theme) -> Style {
    Style { tone: 9 }
}

/// A toggle that borrows its label and boxes its callables, so it is
/// invariant in their lifetime, as iced's `Checkbox` is.
pub struct Toggle<'a, Message, Theme = crate::Theme> {
    checked: bool,
    label: &'a str,
    on_toggle: Option<Box<dyn Fn(bool) -> Message + 'a>>,
    style: Box<dyn Fn(&Theme, Status) -> Style + 'a>,
}

/// A toggle, checked or not.
pub fn toggle<'a, Message, Theme>(checked: bool) -> Toggle<'a, Message, Theme> {
    Toggle {
        checked,
        label: "",
        on_toggle: None,
        style: Box::new(|_, _| Style { tone: 0 }),
    }
}

/// What a label borrows, as iced's `IntoFragment<'a>` is.
pub trait IntoLabel<'a> {
    /// The text.
    fn into_label(self) -> &'a str;
}

impl<'a> IntoLabel<'a> for &'a str {
    fn into_label(self) -> &'a str {
        self
    }
}

impl<'a> IntoLabel<'a> for &'a String {
    fn into_label(self) -> &'a str {
        self
    }
}

impl<'a, Message, Theme> Toggle<'a, Message, Theme> {
    /// The toggle with `label`, which it borrows.
    pub fn label(mut self, label: impl IntoLabel<'a>) -> Self {
        self.label = label.into_label();
        self
    }

    /// The message a press sends, by the state it toggles to.
    pub fn on_toggle<F>(mut self, f: F) -> Self
    where
        F: Fn(bool) -> Message + 'a,
    {
        self.on_toggle = Some(Box::new(f));
        self
    }

    /// The message a press sends, if any.
    pub fn on_toggle_maybe<F>(mut self, f: Option<F>) -> Self
    where
        F: Fn(bool) -> Message + 'a,
    {
        self.on_toggle = f.map(|f| Box::new(f) as Box<dyn Fn(bool) -> Message + 'a>);
        self
    }

    /// The toggle's style.
    pub fn style(mut self, style: impl Fn(&Theme, Status) -> Style + 'a) -> Self {
        self.style = Box::new(style);
        self
    }
}

impl<Message, Theme: Default, Renderer> Widget<Message, Theme, Renderer>
    for Toggle<'_, Message, Theme>
{
    fn labels(&self, labels: &mut Vec<String>) {
        let status = if self.on_toggle.is_some() {
            Status::Active
        } else {
            Status::Disabled
        };
        labels.push(format!(
            "<{}{}:{}>",
            if self.checked { "x " } else { "" },
            self.label,
            (self.style)(&Theme::default(), status).tone
        ));
    }

    fn press(&self, label: &str) -> Option<Message> {
        (label == self.label)
            .then(|| self.on_toggle.as_ref().map(|f| f(!self.checked)))
            .flatten()
    }
}

/// A box around a hint, at a style, as iced's `tooltip(.., "hint", ..)`
/// takes the hint as a string.
pub struct Boxed<'a, Theme = crate::Theme> {
    hint: String,
    style: Box<dyn Fn(&Theme) -> Style + 'a>,
}

/// `hint` in a box.
pub fn boxed<'a, Theme>(hint: impl ToString) -> Boxed<'a, Theme> {
    Boxed {
        hint: hint.to_string(),
        style: Box::new(|_| Style { tone: 0 }),
    }
}

impl<'a, Theme> Boxed<'a, Theme> {
    /// The box's style.
    pub fn style(mut self, style: impl Fn(&Theme) -> Style + 'a) -> Self {
        self.style = Box::new(style);
        self
    }
}

impl<Message, Theme: Default, Renderer> Widget<Message, Theme, Renderer> for Boxed<'_, Theme> {
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!(
            "[{}:{}]",
            self.hint,
            (self.style)(&Theme::default()).tone
        ));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A widget with a hint beside it, as iced's `tooltip(content, "hint",
/// position)` gives: it keeps both as the types they fill, so a button
/// keeps the lifetime it carries and a `&str` hint its borrow.
pub struct Hinted<W, H> {
    content: W,
    hint: H,
}

/// `content` with `hint` beside it.
pub fn hinted<W, H>(content: W, hint: H) -> Hinted<W, H> {
    Hinted { content, hint }
}

impl<Message, Theme, Renderer, W, H> Widget<Message, Theme, Renderer> for Hinted<W, H>
where
    W: Widget<Message, Theme, Renderer>,
    H: std::fmt::Display,
{
    fn labels(&self, labels: &mut Vec<String>) {
        self.content.labels(labels);
        labels.push(format!("hint {}", self.hint));
    }

    fn press(&self, label: &str) -> Option<Message> {
        self.content.press(label)
    }
}

/// A widget whose type no Rust code can write, as iced's `iced(..)` gives.
pub fn logo<'a, Message, Theme, Renderer>(
    size: impl Into<f32>,
) -> impl Widget<Message, Theme, Renderer> + 'a
where
    Message: 'a,
    Theme: 'a,
    Renderer: 'a,
{
    crate::widgets::text::<Theme>(format!("logo{}", size.into()))
}

/// A count behind the trait `map` is a method of, as iced's widgets give
/// `impl Widget<..>`: nothing at the call fixes its message, theme or
/// renderer, only a later use does.
pub fn badge<'a, Message, Theme, Renderer>(
    count: u8,
) -> impl crate::widgets::Framed<Message, Theme, Renderer> + 'a
where
    Theme: 'a,
{
    crate::widgets::text::<Theme>(format!("badge{count}"))
}

/// A value in a range, as iced's `slider(range, value, on_change)`.
pub struct Slider<T, Message> {
    range: std::ops::RangeInclusive<T>,
    value: T,
    default: Option<T>,
    on_change: Box<dyn Fn(T) -> Message>,
}

/// A slider over `range` at `value`.
pub fn slider<T, Message>(
    range: std::ops::RangeInclusive<T>,
    value: T,
    on_change: impl Fn(T) -> Message + 'static,
) -> Slider<T, Message>
where
    T: Copy + From<u8> + PartialOrd,
{
    Slider {
        range,
        value,
        default: None,
        on_change: Box::new(on_change),
    }
}

impl<T: Copy, Message> Slider<T, Message> {
    /// The value a reset gives.
    pub fn default(mut self, default: impl Into<T>) -> Self {
        self.default = Some(default.into());
        self
    }
}

impl<T: Copy + Debug, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for Slider<T, Message>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!(
            "{:?}..={:?}@{:?}/{:?}",
            self.range.start(),
            self.range.end(),
            self.value,
            self.default
        ));
    }

    fn press(&self, label: &str) -> Option<Message> {
        (label == "slide").then(|| (self.on_change)(*self.range.end()))
    }
}

/// A part of a turn, as iced's `Radians`, whose range is an associated
/// constant of a range of itself.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Turn(pub f32);

impl Turn {
    /// A whole turn.
    pub const RANGE: std::ops::RangeInclusive<Self> = Self(0.0)..=Self(1.0);
}

impl From<u8> for Turn {
    fn from(value: u8) -> Self {
        Self(f32::from(value))
    }
}

/// A turn in degrees, as iced's `impl From<Degrees> for f32`: the crate's
/// impl of a std trait for a std type.
impl From<Turn> for f32 {
    fn from(turn: Turn) -> f32 {
        turn.0 * 360.0
    }
}

/// The same in an `f64`, as iced's `impl From<Degrees> for f64`.
impl From<Turn> for f64 {
    fn from(turn: Turn) -> f64 {
        f64::from(turn.0) * 360.0
    }
}

/// A reading that the crate converts to `f32` and `f64`, and that its own
/// trait `Halve` gives an `into` of its own besides `Into`'s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gauge(pub f32);

impl From<Gauge> for f32 {
    fn from(gauge: Gauge) -> f32 {
        gauge.0 * 10.0
    }
}

impl From<Gauge> for f64 {
    fn from(gauge: Gauge) -> f64 {
        f64::from(gauge.0) * 100.0
    }
}

/// A crate trait whose method is named as `Into`'s: where it is in scope,
/// rustc finds both for `gauge.into()` (E0034).
pub trait Halve {
    /// Half the reading.
    fn into(self) -> f32;
}

impl Halve for Gauge {
    fn into(self) -> f32 {
        self.0 / 2.0
    }
}

/// How a picture turns, as iced's `Rotation`, whose `degrees()` gives a
/// type the crate converts to `f32`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spin {
    /// It turns and keeps its size.
    Floating(Turn),
    /// It turns and grows to fit.
    Solid(Turn),
}

impl Spin {
    /// The part of a turn.
    pub fn turn(self) -> Turn {
        match self {
            Spin::Floating(turn) | Spin::Solid(turn) => turn,
        }
    }
}

/// Where a hint goes, which the crate's `Default` puts on top.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Position {
    /// Above.
    #[default]
    Top,
    /// Below.
    Bottom,
}

/// The application logic of a program, of a state and a message.
pub trait Program {
    /// The state.
    type State;
    /// The message.
    type Message: Debug;
    /// The state the program starts from, and the work it asks for.
    fn boot(&self) -> (Self::State, crate::Task<Self::Message>);
    /// Change the state for the message, and give the message the work it
    /// asks for gives, if any.
    fn update(&self, state: &mut Self::State, message: Self::Message) -> Option<Self::Message>;
    /// The labels showing the state, and the message a press on `label`
    /// sends.
    fn view(
        &self,
        state: &Self::State,
        label: &str,
        labels: &mut Vec<String>,
    ) -> Option<Self::Message>;
    /// The messages the state listens for.
    fn subscription(&self, _state: &Self::State) -> Subscription<Self::Message> {
        Subscription::none()
    }
    /// The theme of the state, if the program sets one.
    fn theme(&self, _state: &Self::State) -> Option<Theme> {
        None
    }
    /// The scale factor of the state.
    fn scale_factor(&self, _state: &Self::State) -> f32 {
        1.0
    }
    /// The window's title for the state, if the program sets one.
    fn title(&self, _state: &Self::State) -> Option<String> {
        None
    }
}

/// The title of a program's window, as iced's `Title<State>`: a string
/// that lives for the program, or any `Fn(&State) -> String`.
pub trait Title<State> {
    /// The title for the state.
    fn title(&self, state: &State) -> String;
}

impl<State> Title<State> for &'static str {
    fn title(&self, _state: &State) -> String {
        self.to_string()
    }
}

impl<T, State> Title<State> for T
where
    T: Fn(&State) -> String,
{
    fn title(&self, state: &State) -> String {
        self(state)
    }
}

/// A font named by a string that lives for the program, as iced's
/// `Font::with_name(&'static str)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Named {
    name: &'static str,
}

impl Named {
    /// The font named `name`.
    pub fn with_name(name: &'static str) -> Self {
        Self { name }
    }

    /// Its name's length.
    pub fn len(&self) -> usize {
        self.name.len()
    }
}

/// A heading, which only a string that lives for the program is.
pub trait Heading {
    /// Its text.
    fn text(&self) -> &'static str;
}

impl Heading for &'static str {
    fn text(&self) -> &'static str {
        self
    }
}

/// The text of `heading`.
pub fn heading(heading: impl Heading) -> &'static str {
    heading.text()
}

/// `program` with the title `title` gives its state.
struct WithTitle<P, F> {
    program: P,
    title: F,
}

impl<P, F> Program for WithTitle<P, F>
where
    P: Program,
    F: Title<P::State>,
{
    type State = P::State;
    type Message = P::Message;

    fn boot(&self) -> (Self::State, crate::Task<Self::Message>) {
        self.program.boot()
    }

    fn update(&self, state: &mut Self::State, message: Self::Message) -> Option<Self::Message> {
        self.program.update(state, message)
    }

    fn view(
        &self,
        state: &Self::State,
        label: &str,
        labels: &mut Vec<String>,
    ) -> Option<Self::Message> {
        self.program.view(state, label, labels)
    }

    fn subscription(&self, state: &Self::State) -> Subscription<Self::Message> {
        self.program.subscription(state)
    }

    fn theme(&self, state: &Self::State) -> Option<Theme> {
        self.program.theme(state)
    }

    fn scale_factor(&self, state: &Self::State) -> f32 {
        self.program.scale_factor(state)
    }

    fn title(&self, state: &Self::State) -> Option<String> {
        Some(self.title.title(state))
    }
}

/// The look of a program, as iced's `Theme`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Theme {
    /// Light.
    Light,
    /// Dark.
    Dark,
}

/// The theme logic of a program, as iced's `ThemeFn`: the theme itself,
/// or any `Fn(&State)` whose output turns into an optional theme.
pub trait ThemeFn<State, Theme> {
    /// The theme of the state.
    fn theme(&self, state: &State) -> Option<Theme>;
}

impl<State> ThemeFn<State, Theme> for Theme {
    fn theme(&self, _state: &State) -> Option<Theme> {
        Some(*self)
    }
}

impl<F, T, State, Theme> ThemeFn<State, Theme> for F
where
    F: Fn(&State) -> T,
    T: Into<Option<Theme>>,
{
    fn theme(&self, state: &State) -> Option<Theme> {
        (self)(state).into()
    }
}

/// `program` with the theme `theme` gives its state.
struct WithTheme<P, F> {
    program: P,
    theme: F,
}

impl<P, F> Program for WithTheme<P, F>
where
    P: Program,
    F: ThemeFn<P::State, Theme>,
{
    type State = P::State;
    type Message = P::Message;

    fn boot(&self) -> (Self::State, crate::Task<Self::Message>) {
        self.program.boot()
    }

    fn update(&self, state: &mut Self::State, message: Self::Message) -> Option<Self::Message> {
        self.program.update(state, message)
    }

    fn view(
        &self,
        state: &Self::State,
        label: &str,
        labels: &mut Vec<String>,
    ) -> Option<Self::Message> {
        self.program.view(state, label, labels)
    }

    fn subscription(&self, state: &Self::State) -> Subscription<Self::Message> {
        self.program.subscription(state)
    }

    fn theme(&self, state: &Self::State) -> Option<Theme> {
        self.theme.theme(state)
    }

    fn title(&self, state: &Self::State) -> Option<String> {
        self.program.title(state)
    }
}

/// `program` at the scale factor `scale_factor` gives its state.
struct WithScaleFactor<P, F> {
    program: P,
    scale_factor: F,
}

impl<P, F> Program for WithScaleFactor<P, F>
where
    P: Program,
    F: Fn(&P::State) -> f32,
{
    type State = P::State;
    type Message = P::Message;

    fn boot(&self) -> (Self::State, crate::Task<Self::Message>) {
        self.program.boot()
    }

    fn update(&self, state: &mut Self::State, message: Self::Message) -> Option<Self::Message> {
        self.program.update(state, message)
    }

    fn view(
        &self,
        state: &Self::State,
        label: &str,
        labels: &mut Vec<String>,
    ) -> Option<Self::Message> {
        self.program.view(state, label, labels)
    }

    fn subscription(&self, state: &Self::State) -> Subscription<Self::Message> {
        self.program.subscription(state)
    }

    fn theme(&self, state: &Self::State) -> Option<Theme> {
        self.program.theme(state)
    }

    fn scale_factor(&self, state: &Self::State) -> f32 {
        (self.scale_factor)(state)
    }

    fn title(&self, state: &Self::State) -> Option<String> {
        self.program.title(state)
    }
}

/// The messages a program listens for, as iced's `Subscription`.
pub struct Subscription<T> {
    messages: Vec<T>,
}

impl<T> Subscription<T> {
    /// No messages.
    pub fn none() -> Self {
        Subscription {
            messages: Vec::new(),
        }
    }

    /// The subscription with each message turned into another by `f`,
    /// which `f` makes on another thread, as iced's executor runs
    /// `Subscription::map`'s function.
    pub fn map<A>(self, f: impl Fn(T) -> A + crate::MaybeSend + 'static) -> Subscription<A>
    where
        T: crate::MaybeSend + 'static,
        A: crate::MaybeSend + 'static,
    {
        Subscription {
            messages: std::thread::spawn(move || self.messages.into_iter().map(f).collect())
                .join()
                .expect("the mapping thread finishes"),
        }
    }
}

impl<T> Subscription<T> {
    /// The messages `f` keeps of these, which `f` makes on another thread,
    /// as iced's executor runs `keyboard::listen().filter_map(..)`'s
    /// closure.
    pub fn filter_map<A>(
        self,
        f: impl Fn(T) -> Option<A> + crate::MaybeSend + 'static,
    ) -> Subscription<A>
    where
        T: crate::MaybeSend + 'static,
        A: crate::MaybeSend + 'static,
    {
        Subscription {
            messages: std::thread::spawn(move || self.messages.into_iter().filter_map(f).collect())
                .join()
                .expect("the filtering thread finishes"),
        }
    }
}

/// A few events, as iced's `keyboard::listen()` hears them.
pub fn signals() -> Subscription<Signal> {
    Subscription {
        messages: vec![Signal::Moved, Signal::Rescaled(0.5), Signal::Rescaled(2.0)],
    }
}

/// The way a pane splits, as iced's `pane_grid::Axis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// An event a program may listen for, as iced's `Event`.
#[derive(Debug, Clone, Copy)]
pub enum Signal {
    /// The window's scale factor changed.
    Rescaled(f32),
    /// Something else happened.
    Moved,
}

/// The messages `f` makes of each event, as iced's
/// `event::listen_with(fn(Event, Status, window::Id) -> Option<Message>)`
/// takes a function pointer, which iced calls on another thread.
pub fn listen_with<Message>(f: fn(Signal, bool, u32) -> Option<Message>) -> Subscription<Message>
where
    Message: crate::MaybeSend + 'static,
{
    Subscription {
        messages: std::thread::spawn(move || {
            [Signal::Moved, Signal::Rescaled(2.0)]
                .into_iter()
                .filter_map(|signal| f(signal, false, 1))
                .collect()
        })
        .join()
        .expect("the listening thread finishes"),
    }
}

/// The first `count` ticks of a clock, as iced's `time::every`.
pub fn ticks(count: u32) -> Subscription<u32> {
    Subscription {
        messages: (1..=count).collect(),
    }
}

/// Time, as iced's `time`: std's `Duration` and `Instant` re-exported
/// beside functions that take and give them.
pub mod time {
    pub use std::time::{Duration, Instant};

    use super::Subscription;

    /// `millis` milliseconds, as iced's `time::milliseconds`.
    pub fn milliseconds(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// A moment of the local clock, as chrono's `DateTime<Local>`: the
    /// count of moments read before it, so each run reads the same.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Stamp(u64);

    impl Stamp {
        /// The clock's next moment, as chrono's `Local::now()`.
        pub fn now() -> Self {
            static READ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            Stamp(READ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1)
        }

        /// The moment's second, as chrono's `Timelike::second`.
        pub fn second(&self) -> u64 {
            self.0
        }
    }

    /// The first three ticks of a clock every `duration`, each the instant
    /// it ticks at, as iced's `time::every`.
    pub fn every(duration: Duration) -> Subscription<Instant> {
        let start = Instant::now();
        Subscription {
            messages: (1..=3).map(|tick| start + duration * tick).collect(),
        }
    }
}

/// `program` with the subscription `subscription` of its state.
struct WithSubscription<P, F> {
    program: P,
    subscription: F,
}

impl<P, F> Program for WithSubscription<P, F>
where
    P: Program,
    F: Fn(&P::State) -> Subscription<P::Message>,
{
    type State = P::State;
    type Message = P::Message;

    fn boot(&self) -> (Self::State, crate::Task<Self::Message>) {
        self.program.boot()
    }

    fn update(&self, state: &mut Self::State, message: Self::Message) -> Option<Self::Message> {
        self.program.update(state, message)
    }

    fn view(
        &self,
        state: &Self::State,
        label: &str,
        labels: &mut Vec<String>,
    ) -> Option<Self::Message> {
        self.program.view(state, label, labels)
    }

    fn subscription(&self, state: &Self::State) -> Subscription<Self::Message> {
        (self.subscription)(state)
    }

    fn title(&self, state: &Self::State) -> Option<String> {
        self.program.title(state)
    }
}

/// What makes a program's state and its first work, as iced's `BootFn`:
/// any `Fn()` whose output turns into them.
pub trait BootFn<State, Message> {
    /// The state, and the work it asks for.
    fn boot(&self) -> (State, crate::Task<Message>);
}

impl<T, C, State, Message> BootFn<State, Message> for T
where
    T: Fn() -> C,
    C: IntoBoot<State, Message>,
{
    fn boot(&self) -> (State, crate::Task<Message>) {
        self().into_boot()
    }
}

/// What turns into a program's state and its first work, as iced's
/// `IntoBoot`: the state alone, or the state and a task.
pub trait IntoBoot<State, Message> {
    /// The state, and the work it asks for.
    fn into_boot(self) -> (State, crate::Task<Message>);
}

impl<State, Message> IntoBoot<State, Message> for State {
    fn into_boot(self) -> (State, crate::Task<Message>) {
        (self, crate::Task::none())
    }
}

impl<State, Message> IntoBoot<State, Message> for (State, crate::Task<Message>) {
    fn into_boot(self) -> (State, crate::Task<Message>) {
        self
    }
}

/// An application, which a program the caller can't name carries.
pub struct Application<P: Program> {
    program: P,
    fonts: Vec<Cow<'static, [u8]>>,
    presets: Vec<Preset<P::State, P::Message>>,
}

/// A named way to boot a program's state, as iced's `Preset`.
pub struct Preset<State, Message> {
    name: Cow<'static, str>,
    boot: Box<dyn Fn() -> (State, crate::Task<Message>)>,
}

impl<State, Message> Preset<State, Message> {
    /// The preset `name` that boots by `boot`.
    pub fn new(
        name: impl Into<Cow<'static, str>>,
        boot: impl Fn() -> (State, crate::Task<Message>) + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            boot: Box::new(boot),
        }
    }

    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The state it boots, and the work it asks for.
    pub fn boot(&self) -> (State, crate::Task<Message>) {
        (self.boot)()
    }
}

/// The application of `boot`, `update`, `subscription` and `view` whose
/// update also takes the instant of each message, as iced's
/// `application::timed(..)`: its program's message is the pair of the
/// two.
pub fn timed<State, Message, Theme, Renderer>(
    boot: impl BootFn<State, Message>,
    update: impl Fn(&mut State, Message, time::Instant),
    subscription: impl Fn(&State) -> Subscription<Message>,
    view: impl for<'a> crate::widgets::ViewFn<'a, State, Message, Theme, Renderer>,
) -> Application<impl Program<State = State, Message = (Message, time::Instant)>>
where
    State: 'static,
    Message: Debug + 'static,
    Theme: 'static,
    Renderer: 'static,
{
    struct Timed<State, Message, Theme, Renderer, B, U, S, V> {
        boot: B,
        update: U,
        subscription: S,
        view: V,
        types: std::marker::PhantomData<(State, Message, Theme, Renderer)>,
    }

    impl<State, Message, Theme, Renderer, B, U, S, V> Program
        for Timed<State, Message, Theme, Renderer, B, U, S, V>
    where
        Message: Debug,
        B: BootFn<State, Message>,
        U: Fn(&mut State, Message, time::Instant),
        S: Fn(&State) -> Subscription<Message>,
        V: for<'a> crate::widgets::ViewFn<'a, State, Message, Theme, Renderer>,
    {
        type State = State;
        type Message = (Message, time::Instant);

        fn boot(&self) -> (State, crate::Task<Self::Message>) {
            let (state, task) = self.boot.boot();
            let task = task.0.map(|message| (message, time::Instant::now()));
            (state, crate::Task(task))
        }

        fn update(&self, state: &mut State, message: Self::Message) -> Option<Self::Message> {
            let (message, now) = message;
            (self.update)(state, message, now);
            None
        }

        fn view(
            &self,
            state: &State,
            label: &str,
            labels: &mut Vec<String>,
        ) -> Option<Self::Message> {
            let widget = self.view.view(state);
            widget.labels(labels);
            widget
                .press(label)
                .map(|message| (message, time::Instant::now()))
        }

        fn subscription(&self, state: &State) -> Subscription<Self::Message> {
            Subscription {
                messages: (self.subscription)(state)
                    .messages
                    .into_iter()
                    .map(|message| (message, time::Instant::now()))
                    .collect(),
            }
        }
    }

    Application {
        program: Timed {
            boot,
            update,
            subscription,
            view,
            types: std::marker::PhantomData,
        },
        fonts: Vec::new(),
        presets: Vec::new(),
    }
}

/// The application of `boot`, `update` and `view`, as iced's
/// `application(..)`.
pub fn application<State, Message, Theme, Renderer>(
    boot: impl BootFn<State, Message>,
    update: impl crate::UpdateFn<State, Message>,
    view: impl for<'a> crate::widgets::ViewFn<'a, State, Message, Theme, Renderer>,
) -> Application<impl Program<State = State, Message = Message>>
where
    State: 'static,
    Message: Debug + 'static,
    Theme: 'static,
    Renderer: 'static,
{
    struct Instance<State, Message, Theme, Renderer, B, U, V> {
        boot: B,
        update: U,
        view: V,
        types: std::marker::PhantomData<(State, Message, Theme, Renderer)>,
    }

    impl<State, Message, Theme, Renderer, B, U, V> Program
        for Instance<State, Message, Theme, Renderer, B, U, V>
    where
        Message: Debug,
        B: BootFn<State, Message>,
        U: crate::UpdateFn<State, Message>,
        V: for<'a> crate::widgets::ViewFn<'a, State, Message, Theme, Renderer>,
    {
        type State = State;
        type Message = Message;

        fn boot(&self) -> (State, crate::Task<Message>) {
            self.boot.boot()
        }

        fn update(&self, state: &mut State, message: Message) -> Option<Message> {
            self.update.update(state, message).0
        }

        fn view(&self, state: &State, label: &str, labels: &mut Vec<String>) -> Option<Message> {
            let widget = self.view.view(state);
            widget.labels(labels);
            widget.press(label)
        }
    }

    Application {
        program: Instance {
            boot,
            update,
            view,
            types: std::marker::PhantomData,
        },
        fonts: Vec::new(),
        presets: Vec::new(),
    }
}

/// iced's `run(update, view)`: the application of the state's default,
/// `update` and `view`, pressing `Press` till it stops. A program's call
/// runs it from source, as M1's `iced::run`, and it hands the view to the
/// native [`application`], which holds it for the whole run.
pub fn run<State, Message, Theme, Renderer>(
    update: impl crate::UpdateFn<State, Message> + 'static,
    view: impl for<'a> crate::widgets::ViewFn<'a, State, Message, Theme, Renderer> + 'static,
) where
    State: Default + 'static,
    Message: Debug + 'static,
    Theme: 'static,
    Renderer: 'static,
{
    application(State::default, update, view).run_pressing("Press")
}

impl<P: Program> Application<P> {
    /// The application with the subscription `f` of its state, as iced's
    /// `Application::subscription`: its program is another one the caller
    /// can't name, of the same state and message.
    pub fn subscription(
        self,
        f: impl Fn(&P::State) -> Subscription<P::Message>,
    ) -> Application<impl Program<State = P::State, Message = P::Message>> {
        Application {
            program: WithSubscription {
                program: self.program,
                subscription: f,
            },
            fonts: self.fonts,
            presets: self.presets,
        }
    }

    /// The application with the theme `f` gives its state, as iced's
    /// `Application::theme`: a theme, or a function of the state.
    pub fn theme(
        self,
        f: impl ThemeFn<P::State, Theme>,
    ) -> Application<impl Program<State = P::State, Message = P::Message>> {
        Application {
            program: WithTheme {
                program: self.program,
                theme: f,
            },
            fonts: self.fonts,
            presets: self.presets,
        }
    }

    /// The application at the scale factor `f` gives its state, as iced's
    /// `Application::scale_factor`.
    pub fn scale_factor(
        self,
        f: impl Fn(&P::State) -> f32,
    ) -> Application<impl Program<State = P::State, Message = P::Message>> {
        Application {
            program: WithScaleFactor {
                program: self.program,
                scale_factor: f,
            },
            fonts: self.fonts,
            presets: self.presets,
        }
    }

    /// The application with the title `title` gives its state, as iced's
    /// `Application::title`: a string that lives for the program, or a
    /// function of the state.
    pub fn title(
        self,
        title: impl Title<P::State>,
    ) -> Application<impl Program<State = P::State, Message = P::Message>> {
        Application {
            program: WithTitle {
                program: self.program,
                title,
            },
            fonts: self.fonts,
            presets: self.presets,
        }
    }

    /// The application with `fonts` loaded.
    pub fn fonts(mut self, fonts: impl IntoIterator<Item = impl Into<Cow<'static, [u8]>>>) -> Self {
        self.fonts.extend(fonts.into_iter().map(Into::into));
        self
    }

    /// The application with the boot `presets`, as iced's
    /// `Application::presets`: the item names the program's own state and
    /// message.
    pub fn presets(self, presets: impl IntoIterator<Item = Preset<P::State, P::Message>>) -> Self {
        Self {
            presets: presets.into_iter().collect(),
            ..self
        }
    }

    /// Show the view and press each label of `EVENTS_PRESS` (comma
    /// separated) in turn, then print the last view.
    pub fn run(self) {
        println!("title {}", std::any::type_name::<P::State>());
        println!(
            "fonts {}",
            self.fonts.iter().map(|font| font.len()).sum::<usize>()
        );
        // Each preset's booted state, as its view shows it.
        for preset in &self.presets {
            let (state, _) = preset.boot();
            let mut labels = Vec::new();
            let _ = self.program.view(&state, "", &mut labels);
            println!("preset {} view {}", preset.name(), labels.join(" "));
        }
        let presses = std::env::var("EVENTS_PRESS").unwrap_or_default();
        let (mut state, boot) = self.program.boot();
        // Each message the booted state listens for, before any press.
        // A message the work an update asks for gives, delivered after it.
        let deliver = |state: &mut P::State, message: P::Message| {
            let mut next = self.program.update(state, message);
            while let Some(message) = next {
                println!("task message {message:?}");
                next = self.program.update(state, message);
            }
        };
        // The message the boot's work gives, before anything else.
        if let Some(message) = boot.0 {
            println!("boot message {message:?}");
            deliver(&mut state, message);
        }
        for message in self.program.subscription(&state).messages {
            println!("heard {message:?}");
            deliver(&mut state, message);
        }
        for (event, label) in presses
            .split(',')
            .filter(|label| !label.is_empty())
            .enumerate()
        {
            let mut labels = Vec::new();
            let pressed = self.program.view(&state, label, &mut labels);
            println!("{} view {}", event + 1, labels.join(" "));
            if let Some(theme) = self.program.theme(&state) {
                println!("{} theme {theme:?}", event + 1);
            }
            let scale = self.program.scale_factor(&state);
            if scale != 1.0 {
                println!("{} scale {scale}", event + 1);
            }
            if let Some(message) = pressed {
                println!("{} message {message:?}", event + 1);
                deliver(&mut state, message);
            }
        }
        let mut labels = Vec::new();
        let _ = self.program.view(&state, "", &mut labels);
        println!("last view {}", labels.join(" "));
        if let Some(title) = self.program.title(&state) {
            println!("named {title}");
        }
    }

    /// Show the view and press `label` `EVENTS_COUNT` times (3 by
    /// default), every 250 ms when there are more than 3, till the file
    /// `EVENTS_STOP` names exists, as iced's event loop keeps the view it
    /// was given for the program's whole run.
    pub fn run_pressing(self, label: &str) {
        let stop = std::env::var_os("EVENTS_STOP");
        let events = std::env::var("EVENTS_COUNT")
            .ok()
            .and_then(|count| count.parse::<i64>().ok())
            .unwrap_or(3);
        println!("pid {}", std::process::id());
        let (mut state, _) = self.program.boot();
        for event in 1..=events {
            if stop
                .as_ref()
                .is_some_and(|path| std::path::Path::new(path).exists())
            {
                break;
            }
            let mut labels = Vec::new();
            let pressed = self.program.view(&state, label, &mut labels);
            println!("{event} view {}", labels.join(" "));
            if let Some(message) = pressed {
                println!("{event} message {message:?}");
                let _ = self.program.update(&mut state, message);
            }
            if events > 3 {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
    }
}

/// A choice among options, as iced's `pick_list(selected, options,
/// to_string)`: the options are any `Borrow<[T]>`, and the selected one any
/// `Borrow<T>`, which a script value fills.
pub struct Pick<'a, T, L, V, Message> {
    selected: Option<V>,
    options: L,
    to_string: Box<dyn Fn(&T) -> String + 'a>,
    on_select: Option<Box<dyn Fn(T) -> Message + 'a>>,
    placeholder: String,
}

/// A choice of `options`, `selected` marked, each shown by `to_string`.
pub fn pick<'a, T, L, V, Message>(
    selected: Option<V>,
    options: L,
    to_string: impl Fn(&T) -> String + 'a,
) -> Pick<'a, T, L, V, Message>
where
    T: PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
{
    Pick {
        selected,
        options,
        to_string: Box::new(to_string),
        on_select: None,
        placeholder: String::new(),
    }
}

impl<'a, T, L, V, Message> Pick<'a, T, L, V, Message>
where
    T: PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
{
    /// The message a choice sends.
    pub fn on_select(mut self, on_select: impl Fn(T) -> Message + 'a) -> Self {
        self.on_select = Some(Box::new(on_select));
        self
    }

    /// What shows while nothing is selected.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }
}

impl<'a, T, L, V, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for Pick<'a, T, L, V, Message>
where
    T: PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
{
    fn labels(&self, labels: &mut Vec<String>) {
        let selected = self.selected.as_ref().map(std::borrow::Borrow::borrow);
        let options = self
            .options
            .borrow()
            .iter()
            .map(|option| {
                let mark = if Some(option) == selected { "*" } else { "" };
                format!("{mark}{}", (self.to_string)(option))
            })
            .collect::<Vec<_>>();
        let shown = selected.map_or_else(
            || self.placeholder.clone(),
            |selected| (self.to_string)(selected),
        );
        labels.push(format!("<{shown}: {}>", options.join("|")));
    }

    fn press(&self, label: &str) -> Option<Message> {
        let on_select = self.on_select.as_ref()?;
        self.options
            .borrow()
            .iter()
            .find(|option| (self.to_string)(option) == label)
            .map(|option| on_select(option.clone()))
    }
}

/// A string literal is a widget, as iced's `impl Widget for &str` makes
/// `column!["label", ..]` write `Widget::_boxed("label")`.
impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for &str {
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("'{self}'"));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

mod caption_core {
    /// Text at a theme, which no public path names, as iced's
    /// `core::widget::Text<'a, Theme>` while `iced::advanced` is off.
    pub struct Caption<'a, Theme> {
        pub(crate) text: String,
        pub(crate) look: Option<super::Look>,
        pub(crate) theme: std::marker::PhantomData<&'a Theme>,
    }
}

/// Text at the crate's theme: an alias that passes its parameters on, and
/// the only name of its type, as iced's `widget::Text` is.
pub type Caption<'a, Theme = crate::Theme> = caption_core::Caption<'a, Theme>;

/// A caption showing `value`, as iced's `text(..)`, whose name a macro
/// and the function share.
pub fn caption<'a, Theme>(value: impl ToString) -> Caption<'a, Theme> {
    caption_core::Caption {
        text: value.to_string(),
        look: None,
        theme: std::marker::PhantomData,
    }
}

impl<Theme> caption_core::Caption<'_, Theme> {
    /// A caption showing `value`, as iced's `Text::new`.
    pub fn new(value: impl ToString) -> Self {
        caption(value)
    }

    /// The caption in `look`.
    pub fn look(mut self, look: Look) -> Self {
        self.look = Some(look);
        self
    }

    /// The caption tagged `tag`, as iced's `.id(impl Into<Id>)`, whose
    /// `&str` converts only at `'static` (`Tag`).
    pub fn tagged(mut self, tag: impl Into<Tag>) -> Self {
        self.text = format!("{} #{}", self.text, tag.into().0);
        self
    }

    /// What the caption shows.
    pub fn shown(&self) -> String {
        self.text.clone()
    }
}

/// A widget's tag, as iced's `widget::Id`: made from a string that lives
/// for the program, or from an owned one.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag(std::borrow::Cow<'static, str>);

impl From<&'static str> for Tag {
    fn from(name: &'static str) -> Self {
        Self(std::borrow::Cow::Borrowed(name))
    }
}

impl From<String> for Tag {
    fn from(name: String) -> Self {
        Self(std::borrow::Cow::Owned(name))
    }
}

/// The length of the tag `tag` converts to, as iced's `operation::
/// focus(impl Into<Id>)` takes one.
pub fn tag_length(tag: impl Into<Tag>) -> usize {
    tag.into().0.len()
}

/// A width and a height, as iced's `Size<T = f32>`: made from a pair of
/// its own numbers, or from a pair of `u32`s at its default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent<T = f32> {
    /// The width.
    pub width: T,
    /// The height.
    pub height: T,
}

impl<T> From<(T, T)> for Extent<T> {
    fn from((width, height): (T, T)) -> Self {
        Self { width, height }
    }
}

impl From<(u32, u32)> for Extent {
    fn from((width, height): (u32, u32)) -> Self {
        Self {
            width: width as f32,
            height: height as f32,
        }
    }
}

/// The area of `extent`, as iced's `window_size(impl Into<Size>)` takes
/// one.
pub fn area(extent: impl Into<Extent>) -> f32 {
    let extent = extent.into();
    extent.width * extent.height
}

/// A caption of a format string, as iced's `text!`.
#[macro_export]
macro_rules! controls_caption {
    ($($arg:tt)*) => {
        $crate::controls::Caption::new(format!($($arg)*))
    };
}

pub use crate::controls_caption as caption;

/// The caption's module, as iced's `widget::text` module: a module, a
/// macro and a function share the name `caption`, each in its namespace.
pub mod caption {
    pub use super::Caption;
}

/// Text a widget borrows, as iced's `Text<'a>` borrows what `text(impl
/// IntoFragment<'a>)` takes.
pub struct Quote<'a, Theme> {
    text: &'a str,
    size: u32,
    theme: std::marker::PhantomData<Theme>,
}

/// A quote of `text`, which it borrows.
pub fn quote<'a, Theme>(text: impl IntoLabel<'a>) -> Quote<'a, Theme> {
    Quote {
        text: text.into_label(),
        size: 16,
        theme: std::marker::PhantomData,
    }
}

impl<Theme> Quote<'_, Theme> {
    /// The quote at `size`.
    pub fn size(mut self, size: u32) -> Self {
        self.size = size;
        self
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Quote<'_, Theme> {
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("'{}'@{}", self.text, self.size));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for caption_core::Caption<'_, Theme>
{
    fn labels(&self, labels: &mut Vec<String>) {
        match &self.look {
            Some(look) => labels.push(format!("\"{}\"/{}", self.text, look.name())),
            None => labels.push(format!("\"{}\"", self.text)),
        }
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A tone and whether it is monospaced, with constants of no scalar value,
/// as iced's `Font::MONOSPACE` and `Theme::ALL`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Its tone.
    pub tone: u8,
    /// Whether it is monospaced.
    pub mono: bool,
}

impl Look {
    /// The plain look.
    pub const DEFAULT: Look = Look {
        tone: 0,
        mono: false,
    };

    /// The monospaced look.
    pub const MONOSPACE: Look = Look {
        mono: true,
        ..Self::DEFAULT
    };

    /// Every look.
    pub const ALL: &'static [Self] = &[Self::DEFAULT, Self::MONOSPACE];

    /// Its name.
    pub fn name(&self) -> String {
        format!("{}{}", if self.mono { "mono" } else { "plain" }, self.tone)
    }
}

/// A code's cells, as iced's `qr_code` module has them: data that isn't
/// `Clone` and keeps a count of its draws in a `Cell`, as iced's keeps its
/// canvas cache, so a widget borrows it and a copy would count from zero.
pub mod qr_code {
    use crate::widgets::Widget;

    /// The cells of a code, as iced's `qr_code::Data`.
    #[derive(Debug)]
    pub struct Data {
        width: usize,
        draws: std::cell::Cell<u32>,
    }

    /// Why a code can't hold some text.
    #[derive(Debug, Clone, Copy)]
    pub enum Error {
        /// There is no text.
        Empty,
    }

    impl Data {
        /// The code of `text`.
        pub fn new(text: &str) -> Result<Self, Error> {
            if text.is_empty() {
                return Err(Error::Empty);
            }
            Ok(Self {
                width: 2 * text.len() + 1,
                draws: std::cell::Cell::new(0),
            })
        }

        /// The code with a border of cells around it.
        pub fn grow(&mut self) {
            self.width += 2;
        }
    }

    /// A widget that borrows a code's data, as iced's `QRCode<'a, Theme>`:
    /// no renderer parameter, and the theme defaults to the crate's.
    pub struct QRCode<'a, Theme = crate::Theme> {
        data: &'a Data,
        cell_size: f32,
        theme: std::marker::PhantomData<Theme>,
    }

    impl<'a, Theme> QRCode<'a, Theme> {
        /// The widget of `data`, which it borrows.
        pub fn new(data: &'a Data) -> Self {
            Self {
                data,
                cell_size: 4.0,
                theme: std::marker::PhantomData,
            }
        }

        /// The size of one cell.
        pub fn cell_size(mut self, cell_size: f32) -> Self {
            self.cell_size = cell_size;
            self
        }

        /// The size of the whole code, with a quiet zone of one cell.
        pub fn total_size(mut self, total_size: f32) -> Self {
            self.cell_size = total_size / (self.data.width + 2) as f32;
            self
        }
    }

    impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for QRCode<'_, Theme> {
        fn labels(&self, labels: &mut Vec<String>) {
            let draws = self.data.draws.get() + 1;
            self.data.draws.set(draws);
            labels.push(format!(
                "qr {}@{} draw {draws}",
                self.data.width, self.cell_size
            ));
        }

        fn press(&self, _label: &str) -> Option<Message> {
            None
        }
    }
}

/// The widget of a code's `data`, which it borrows for `'a`, as iced's
/// `qr_code(data)`: the module beside it shares its name.
pub fn qr_code<'a, Theme>(data: &'a qr_code::Data) -> qr_code::QRCode<'a, Theme>
where
    Theme: 'a,
{
    qr_code::QRCode::new(data)
}

/// iced's `markdown`: parsed items a view borrows as a slice.
pub mod markdown {
    use crate::widgets::Widget;

    /// One parsed block, as iced's `markdown::Item`. It isn't `Clone`
    /// and counts its draws.
    #[derive(Debug)]
    pub struct Item {
        text: String,
        draws: std::cell::Cell<u32>,
    }

    /// The target of a link, as iced's `markdown::Uri`.
    pub type Uri = String;

    /// How items are shown.
    #[derive(Debug, Clone, Copy)]
    pub struct Settings {
        text_size: f32,
    }

    impl Default for Settings {
        fn default() -> Self {
            Self { text_size: 16.0 }
        }
    }

    impl Settings {
        /// The settings with text of `text_size`.
        pub fn with_text_size(text_size: f32) -> Self {
            Self { text_size }
        }
    }

    /// The items of each line of `markdown` that holds text. iced's
    /// gives them as an iterator.
    pub fn parse(markdown: &str) -> Vec<Item> {
        markdown
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| Item {
                text: line.trim().to_owned(),
                draws: std::cell::Cell::new(0),
            })
            .collect()
    }

    /// The widget of `items`, which it borrows for `'a`, as iced's
    /// `markdown::view`: its type is opaque, behind the trait `map` is a
    /// method of, as iced's `Widget` is. A press on an item's text sends
    /// that text as a link.
    pub fn view<'a, Theme, Renderer>(
        items: &'a [Item],
        settings: impl Into<Settings>,
        theme: Theme,
    ) -> impl crate::widgets::Framed<Uri, Theme, Renderer> + 'a
    where
        Theme: 'static,
    {
        struct View<'a, Theme> {
            items: &'a [Item],
            settings: Settings,
            theme: std::marker::PhantomData<Theme>,
        }

        impl<Theme, Renderer> Widget<Uri, Theme, Renderer> for View<'_, Theme> {
            fn labels(&self, labels: &mut Vec<String>) {
                for item in self.items {
                    let draws = item.draws.get() + 1;
                    item.draws.set(draws);
                    labels.push(format!(
                        "md {}@{} draw {draws}",
                        item.text, self.settings.text_size
                    ));
                }
            }

            fn press(&self, label: &str) -> Option<Uri> {
                self.items
                    .iter()
                    .find(|item| item.text == label)
                    .map(|item| item.text.clone())
            }
        }

        let _ = theme;
        View {
            items,
            settings: settings.into(),
            theme: std::marker::PhantomData,
        }
    }
}

/// A searchable choice, as iced's `combo_box`.
pub mod choose {
    use crate::widgets::Widget;
    use std::fmt::Display;

    /// The options to choose from, as iced's `combo_box::State`.
    pub struct State<T> {
        options: Vec<T>,
    }

    impl<T: Display + Clone> State<T> {
        /// The state of `options`.
        pub fn new(options: Vec<T>) -> Self {
            Self { options }
        }
    }

    /// A choice that borrows its state, as iced's `ComboBox`.
    pub struct Choose<'a, T, Message, Theme = crate::Theme> {
        pub(super) state: &'a State<T>,
        pub(super) placeholder: &'a str,
        pub(super) selection: Option<String>,
        pub(super) on_selected: Box<dyn Fn(T) -> Message + 'a>,
        pub(super) theme: std::marker::PhantomData<Theme>,
    }

    impl<T, Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Choose<'_, T, Message, Theme>
    where
        T: Display + Clone,
    {
        fn labels(&self, labels: &mut Vec<String>) {
            let options = self
                .state
                .options
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            let shown = self.selection.as_deref().unwrap_or(self.placeholder);
            labels.push(format!("<{shown}? {}>", options.join("|")));
        }

        fn press(&self, label: &str) -> Option<Message> {
            self.state
                .options
                .iter()
                .find(|option| option.to_string() == label)
                .map(|option| (self.on_selected)(option.clone()))
        }
    }
}

/// A choice among `state`'s options, `selection` shown, as iced's
/// `combo_box(state, placeholder, selection, on_selected)`: the selection
/// is borrowed for the call alone, at a late-bound lifetime.
pub fn choose<'a, T, Message, Theme>(
    state: &'a choose::State<T>,
    placeholder: impl IntoLabel<'a>,
    selection: Option<&T>,
    on_selected: impl Fn(T) -> Message + 'a,
) -> choose::Choose<'a, T, Message, Theme>
where
    T: std::fmt::Display + Clone,
    Theme: 'a,
{
    choose::Choose {
        state,
        placeholder: placeholder.into_label(),
        selection: selection.map(ToString::to_string),
        on_selected: Box::new(on_selected),
        theme: std::marker::PhantomData,
    }
}
