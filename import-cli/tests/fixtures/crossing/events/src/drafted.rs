//! A draft in the shape of iced_core's `text::Input<R>`: a generic struct
//! whose private fields only its own methods touch. A crate body holds a
//! draft at one renderer and calls some of its methods, as iced_widget's
//! text input holds `Input<Renderer>` and calls `new` and `layout`, so the
//! running build holds the draft there natively. No program code names
//! the draft's fields.

use std::borrow::Cow;
use std::fmt::Display;
use std::marker::PhantomData;

/// What draws a draft, as iced_core's `text::Renderer`.
pub trait Renderer {
    /// The mark the renderer draws before a note.
    fn mark() -> char;
}

/// A renderer, as iced_wgpu's.
pub struct Shaped;

impl Renderer for Shaped {
    fn mark() -> char {
        '#'
    }
}

/// Text with a note kept beside it, as iced_core's `Input` keeps a second
/// editor for secure text.
pub struct Draft<R: Renderer> {
    text: String,
    note: Option<String>,
    renderer: PhantomData<R>,
}

impl<R: Renderer> Draft<R> {
    /// A draft of `text` with the note `note`.
    pub fn new(text: &str, note: &str) -> Self {
        Self {
            text: text.to_owned(),
            note: Some(note.to_owned()),
            renderer: PhantomData,
        }
    }

    /// Its text.
    pub fn text(&self) -> String {
        self.text.clone()
    }

    /// `label`, the renderer's mark and its note, or its text where it
    /// keeps none, as iced_core's `Input::update` borrows
    /// `self.secure.as_ref().unwrap_or(&self.editor)`: a body generic over
    /// `T` runs from source and borrows a private field no body the build
    /// compiled touched.
    pub fn noted<T: Display>(&self, label: T) -> String {
        let note = self.note.as_ref().unwrap_or(&self.text);
        format!("{label} {}{note}", R::mark())
    }

    /// `label` and its note, or its text where it keeps none: a body
    /// generic over `T` that borrows a private field and nothing of `R`.
    pub fn kept<T: Display>(&self, label: T) -> String {
        let note = self.note.as_ref().unwrap_or(&self.text);
        format!("{label} {note}")
    }
}

/// A span of borrowed text with a link, as iced_core's `text::Span<'a,
/// Link = ()>`: a type with a lifetime parameter whose methods touch its
/// public fields, which the runner's adapters reach by name.
pub struct Linked<'a, Link = ()> {
    /// Its text.
    pub text: &'a str,
    /// Its link, if any.
    pub link: Option<Link>,
}

impl<'a, Link> Linked<'a, Link> {
    /// A span of `text` with no link.
    pub fn new(text: &'a str) -> Self {
        Self { text, link: None }
    }

    /// Its text, and whether it links.
    pub fn text(&self) -> String {
        format!(
            "{}{}",
            self.text,
            if self.link.is_some() { "@" } else { "" }
        )
    }
}

/// `label`, the text of a draft the crate holds at `Shaped` and of a span
/// at no link: a body generic over `T` that calls the draft's `new` and
/// `text` there, and the span's, so the running build holds both there.
pub fn shown<T: Display>(label: T) -> String {
    let draft = Draft::<Shaped>::new("draft", "kept");
    let span = Linked::<()>::new("span");
    format!("{label} {} {}", draft.text(), span.text())
}

/// `label` and the note of a draft at `Shaped`, as iced_widget's
/// `ComboBox` calls `Input::new` and then `Input::update`: a body generic
/// over `T` that makes the draft through the `new` the build holds and
/// calls `noted`, which no compiled body calls.
pub fn noted<T: Display>(label: T) -> String {
    Draft::<Shaped>::new("draft", "kept").noted(label)
}

/// The crate's renderer drafts too, marking notes with `%`.
impl Renderer for crate::widgets::Renderer {
    fn mark() -> char {
        '%'
    }
}

/// A widget that shows a draft at the renderer that draws it, as
/// iced_widget's `TextInput` holds `Input<Renderer>` and calls its `new`
/// and `layout` in its `Widget` impl: the program's adapters hold those
/// calls at each renderer the start holds a widget at (D1159.1), and so
/// the draft there.
pub struct Drafting;

impl<Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R> for Drafting {
    fn labels(&self, labels: &mut Vec<String>) {
        let draft = Draft::<R>::new("drafting", "kept");
        // The change a press makes, at the program's message, as
        // iced_widget's `TextEditor` calls `editor::State::update`: the
        // program's adapters hold the call, so the build makes the
        // change natively.
        if let Change::Sequence(_) = draft.change::<Message>() {
            labels.push(draft.text());
        }
        // A line of the draft, as iced_widget's `TextInput` reaches
        // `Editor::line`: the program's adapters hold the call, so the
        // build makes the line natively.
        if draft.line().ends {
            labels.push("ended".to_owned());
        }
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A widget that shows a draft's note at the renderer that draws it,
/// labelled by `T`, as iced_widget's `ComboBox<T, ..>` reaches
/// `Input::update` through its private state: a first use at the
/// program's types runs from source, and so does the helper it calls,
/// which makes a draft by the `new` the build holds and borrows a private
/// field no compiled body touched.
pub struct Noting<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Noting<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(noted_at::<R>(self.0.to_string()));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// The note of a draft at `R`, labelled `label`.
fn noted_at<R: Renderer>(label: String) -> String {
    Draft::<R>::new("draft", "kept").kept(label)
}

/// What an edit asks of a draft, as iced_core's
/// `text::editor::Update<Message>`: a crate's public generic enum that
/// only generic bodies of its crate make and match, at whatever message
/// their caller carries.
pub enum Change<Message> {
    Keep,
    Custom(Message),
    Sequence(Vec<Change<Message>>),
}

impl<R: Renderer> Draft<R> {
    /// The change a press makes, as iced_core's
    /// `editor::State::update<Message>` gives the update an event makes.
    pub fn change<Message>(&self) -> Change<Message> {
        Change::Sequence(vec![Change::Keep, Change::Keep])
    }

    /// Its text and how many changes the change a press makes applies, as
    /// iced_core's `Input::update<Message>` matches the update its state
    /// gives in its own body and in a nested `fn apply<Message>`: each
    /// matches the enum at a parameter of its own that nothing bounds.
    pub fn changed<Message>(&self) -> String {
        fn apply<Message>(change: Change<Message>) -> usize {
            match change {
                Change::Keep => 1,
                Change::Custom(_) => 2,
                Change::Sequence(changes) => {
                    let mut applied = 0;
                    for change in changes {
                        applied += apply(change);
                    }
                    applied
                }
            }
        }

        let sequence = matches!(self.change::<Message>(), Change::Sequence(_));
        let applied = apply(self.change::<Message>());
        if sequence {
            format!("{} changed {applied}", self.text)
        } else {
            format!("{} unchanged", self.text)
        }
    }
}

/// A widget that shows how a draft at the renderer that draws it takes a
/// change at the program's message, as iced_widget's `ComboBox` reaches
/// `Input::update` at the program's message: a first use runs from
/// source, and so does the draft's `changed`, which no compiled body
/// calls, and which matches the change the build makes natively. It is
/// labelled by `T`, so a first use at the program's types runs from
/// source.
pub struct Changing<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Changing<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("{} {}", self.0, changed_at::<R, Message>()));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// How a draft at `R` takes the change a press makes at `Message`, as
/// iced_widget's `ComboBox` reaches `Input::update` through its private
/// state: no trait impl's body calls `changed`, so the program's adapters
/// hold no call of it.
fn changed_at<R: Renderer, Message>() -> String {
    Draft::<R>::new("draft", "kept").changed::<Message>()
}

/// Where a draft copies its text to, as iced_core's `clipboard::Kind`: a
/// crate's concrete enum marked `#[non_exhaustive]`, whose derives the
/// floor binds, so the running build holds it natively. Its own crate
/// builds and matches its variants freely; other crates build them too and
/// match them with a wildcard arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Copied {
    Standard,
    Primary,
}

impl<R: Renderer> Draft<R> {
    /// Its text and where a copy of it goes, as iced_core's
    /// `Input::update` builds `clipboard::Kind::Standard` to read the
    /// clipboard: a body of the enum's crate builds a variant and matches
    /// it with no wildcard arm.
    pub fn copied(&self, primary: bool) -> String {
        let kind = if primary {
            Copied::Primary
        } else {
            Copied::Standard
        };
        let to = match kind {
            Copied::Standard => "standard",
            Copied::Primary => "primary",
        };
        format!("{} copied to {to}", self.text)
    }
}

/// A widget that shows where a draft at the renderer that draws it copies
/// to, labelled by `T`, as iced_widget's `ComboBox` reaches
/// `Input::update` through its private state: a first use at the
/// program's types runs from source, and so does the draft's `copied`,
/// which no compiled body calls.
pub struct Copying<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Copying<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("{} {}", self.0, copied_at::<R>()));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// Where a draft at `R` copies to: no trait impl's body calls `copied`,
/// so the program's adapters hold no call of it.
fn copied_at<R: Renderer>() -> String {
    Draft::<R>::new("draft", "kept").copied(true)
}

/// A line of a draft, as iced_core's `text::editor::Line<'a>`: a crate's
/// concrete struct whose one parameter is a lifetime, with public fields.
pub struct Lined<'a> {
    /// Its text.
    pub text: Cow<'a, str>,
    /// Whether a line ending follows it.
    pub ends: bool,
    /// Its marks, a slice of crate values it borrows, as swash's
    /// `GlyphCluster<'a>::components`.
    pub marks: &'a [Mark],
    /// Its ending, a crate value with no `Clone` that borrows at the
    /// line's lifetime, as tiny_skia's `Paint<'a>::shader`.
    pub ending: Ending<'a>,
}

/// A mark on a line.
#[derive(Clone, Copy)]
pub struct Mark(pub u8);

/// How a line ends: a crate value with no `Clone`.
pub struct Ending<'a>(pub &'a str);

impl<R: Renderer> Draft<R> {
    /// Its line, as iced_core's `Editor::line` gives a `Line<'_>`.
    pub fn line(&self) -> Lined<'_> {
        Lined {
            text: Cow::Borrowed(&self.text),
            ends: false,
            marks: &[],
            ending: Ending("\n"),
        }
    }

    /// Its text and how many characters its line holds, as iced_core's
    /// `Input::update` reads `line.text` of the line its editor gives: a
    /// body that reads a field of a line the build makes natively.
    pub fn lined(&self) -> String {
        let line = self.line();
        format!("{} lined {}", self.text, line.text.chars().count())
    }
}

/// A widget that shows a draft's line at the renderer that draws it,
/// labelled by `T`, as iced_widget's `ComboBox` reaches `Input::update`
/// through its private state: a first use at the program's types runs
/// from source, and so does the draft's `lined`, which no compiled body
/// calls.
pub struct Lining<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Lining<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("{} {}", self.0, lined_at::<R>()));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A draft's line at `R`: no trait impl's body calls `lined`, so the
/// program's adapters hold no call of it.
fn lined_at<R: Renderer>() -> String {
    Draft::<R>::new("draft", "kept").lined()
}

/// A widget that shows a menu of its label, as iced_widget's `ComboBox`
/// builds its `Menu` in `overlay`: a first use at the program's types runs
/// from source, and so does the menu's `new`, whose literal the build
/// can't make natively.
pub struct Listing<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Listing<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("{} {}", self.0, listed_at(&self.0)));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A menu of `option`, as `ComboBox::overlay` builds its menu at its own
/// `T`: no trait impl's body builds the menu, and no body builds it at a
/// written type, so the program's adapters hold no call of it. The call
/// names `new` by its full path into another crate's module.
/// The menu's style is of the program's theme, which only its class names
/// at the call, as `Menu::new(.., &self.menu_class)` in `ComboBox::overlay`,
/// and its pick borrows two fields of a state a `&mut` local names, as
/// `Menu::new(&mut internal.menu, .., &mut internal.hovered_option, ..)`.
fn listed_at<T: Display>(option: &T) -> String {
    let format = |option: &T| format!("#{option}");
    let class: Box<dyn Fn(&crate::Theme) -> u8> = Box::new(|_| 2);
    let styled = relay::styled::styled(&class);
    let _: PhantomData<crate::Theme> = styled;
    let mut picking = Picking {
        menu: 0,
        hovered: None,
        chosen: Vec::new(),
    };
    let internal = picking.inner();
    relay::listed::picked(&mut internal.menu, &mut internal.hovered, |choice| {
        internal.chosen.push(choice)
    });
    if picking.chosen != [1] || picking.hovered != Some(0) {
        return String::new();
    }
    relay::listed::Listed::new(option, &format).shown()
}

/// A combo box's state, as iced_widget's `combo_box::Internal`: its
/// menu's, the option hovered, and what was chosen.
struct Picking {
    menu: u8,
    hovered: Option<usize>,
    chosen: Vec<u8>,
}

impl Picking {
    /// Itself, as `ComboBox::overlay` reaches its `Internal` through
    /// `tree.state.downcast_mut()`.
    fn inner(&mut self) -> &mut Self {
        self
    }
}

/// The program's theme styles a menu, as iced's `Theme` implements
/// iced_widget's `overlay::menu::Catalog`.
impl relay::styled::Catalog for crate::Theme {
    type Class<'a> = Box<dyn Fn(&crate::Theme) -> u8 + 'a>;
}

/// A widget that shows a menu's roll of its label, as iced_widget's
/// `ComboBox` builds its `Menu` and the menu its `Overlay` in `overlay`: a
/// first use at the program's types runs from source, and so do the menu,
/// its layer, the roll's `new` and its `height`, at a content no native
/// code holds a roll of.
pub struct Rolling<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Rolling<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(format!("{} {}", self.0, rolled_at(&self.0)));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A menu's roll of `option`, as `ComboBox::overlay` builds its menu and
/// `Menu::overlay` its layer: no trait impl's body builds the menu.
fn rolled_at<T: Display>(option: &T) -> String {
    let format = |option: &T| format!("#{option}");
    relay::listed::Listed::new(option, &format).rolled::<relay::rolled::Plain>()
}

/// A widget that shows what a menu's roll lays over it, as iced_widget's
/// `Scrollable::overlay` calls its `List`'s `overlay`, which `List`'s impl
/// of `Widget` leaves to the trait: a first use at the program's types
/// runs from source, and so does the trait's provided method at the
/// menu's private content.
pub struct Overlaid<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Overlaid<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        let format = |option: &T| format!("#{option}");
        let overlaid =
            relay::listed::Listed::new(&self.0, &format).overlaid::<relay::rolled::Plain>();
        labels.push(format!("{} {overlaid}", self.0));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// A widget that shows what a menu's roll lays over it through another
/// crate's trait, as iced_widget's `Scrollable::overlay` calls iced_core's
/// `Widget::overlay` on `List`, whose impl leaves it to the trait.
pub struct Laying<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Laying<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        let format = |option: &T| format!("#{option}");
        let laid = relay::listed::Listed::new(&self.0, &format).laid::<relay::rolled::Plain>();
        labels.push(format!("{} {laid}", self.0));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}

/// What takes focus, as iced_core's `operation::Focusable`.
pub trait Focusable {
    /// Whether it has focus.
    fn is_focused(&self) -> bool;

    /// Gives it focus.
    fn focus(&mut self);
}

/// A draft with focus ends in `!`, so a body reads what native code did
/// through the object.
impl<R: Renderer> Focusable for Draft<R> {
    fn is_focused(&self) -> bool {
        self.text.ends_with('!')
    }

    fn focus(&mut self) {
        self.text.push('!');
    }
}

/// Text takes focus as a draft does, as iced_core's `impl Text for
/// String`: a crate's impl of its trait for a std type.
impl Focusable for String {
    fn is_focused(&self) -> bool {
        self.ends_with('!')
    }

    fn focus(&mut self) {
        self.push('!');
    }
}

/// So does a number, which is focused when it is odd.
impl Focusable for u8 {
    fn is_focused(&self) -> bool {
        self % 2 == 1
    }

    fn focus(&mut self) {
        *self += 1;
    }
}

/// What operates on a widget's parts, as iced_core's `widget::Operation`.
pub trait Operated {
    /// Operates on the part `label` that takes focus, as iced's
    /// `Operation::focusable`.
    fn focusable(&mut self, _label: &str, _state: &mut dyn Focusable) {}

    /// Notes whether the part `label` has focus.
    fn seen(&mut self, _label: &str, _state: &dyn Focusable) {}
}

/// An operation that gives each part focus and notes what it met.
#[derive(Debug, Default)]
struct Focus {
    notes: Vec<String>,
}

impl Operated for Focus {
    fn focusable(&mut self, label: &str, state: &mut dyn Focusable) {
        let before = state.is_focused();
        state.focus();
        self.notes.push(format!("{label} {before}"));
    }

    fn seen(&mut self, label: &str, state: &dyn Focusable) {
        self.notes.push(format!("{label} {}", state.is_focused()));
    }
}

/// What an operation notes of the parts `each` shows it, as iced's
/// `UserInterface::operate` lends a widget its operation. The crate
/// compiles it.
pub fn operated_with(each: &mut dyn FnMut(&mut dyn Operated)) -> Vec<String> {
    let mut focus = Focus::default();
    each(&mut focus);
    focus.notes
}

/// A widget that shows an operation its draft at the renderer that draws
/// it, labelled by `T`, as iced_widget's `ComboBox::operate` passes its
/// native `text::Input<Renderer>` to `Operation::focusable` as a `&mut dyn
/// Focusable`: a first use at the program's types runs from source, and
/// only native code makes the draft's vtable.
pub struct Focusing<T>(pub T);

impl<T: Display, Message, Theme, R: Renderer> crate::widgets::Widget<Message, Theme, R>
    for Focusing<T>
{
    fn labels(&self, labels: &mut Vec<String>) {
        let mut draft = Draft::<R>::new("draft", "kept");
        let mut text = self.0.to_string();
        let number = 3_u8;
        let notes = operated_with(&mut |operation: &mut dyn Operated| {
            operation.focusable("lent", &mut draft);
            operation.seen("shared", &draft);
            operation.focusable("text", &mut text);
            operation.seen("number", &number);
        });
        labels.push(format!("{} {} {text}", notes.join(" "), draft.text()));
    }

    fn press(&self, _label: &str) -> Option<Message> {
        None
    }
}
