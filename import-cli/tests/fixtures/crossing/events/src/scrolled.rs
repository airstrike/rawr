//! A widget in the shape of iced's `Scrollable`: a generic struct with
//! private fields, one of them a boxed callback rawr's floor holds no
//! value of, whose `Widget` impl keeps its scroll in private types only
//! generic code holds: `State` holds a `Segment` and an `Interact`, which
//! holds a `Content`, a name a public enum's variant shares, as iced's
//! `Source::Content` beside its private `Content`. Its `Widget` impl boxes
//! a private `Icon` into the crate's native `overlay::Element`, as iced's
//! `Scrollable::overlay` boxes its `AutoScrollIcon`, generic over the
//! class it borrows, whose `Overlay` impl is for the theme's class.

use crate::widgets::Widget;

/// A scroller of `content`, as iced's `Scrollable<'a, Message, W>`.
pub struct Scroller<'a, Message, W> {
    content: W,
    offset: u16,
    on_scroll: Option<Box<dyn Fn(u16) -> Message + 'a>>,
}

/// A scroller of `content` at its start, as iced's `scrollable(content)`.
pub fn scroller<'a, Message, W>(content: W) -> Scroller<'a, Message, W> {
    Scroller {
        content,
        offset: 0,
        on_scroll: None,
    }
}

/// Why a scroller scrolled, as iced's `scrollable::Source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Action,
    Content,
}

/// Where the content is under the cursor.
struct Content {
    cursor: u16,
}

/// What an event does to the scroller.
struct Interact {
    content: Option<Content>,
}

/// The visible part of the content.
struct Segment {
    start: u16,
    length: u16,
    axis: Axis,
}

/// The direction a segment runs, which its crate's parent module may
/// name, as iced_widget's `pub(super) enum Axis`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    Y,
}

/// The rail's parts, in a module of the scroller's own its parent may
/// name, which names the scroller's `Axis`, as iced_widget's
/// `scrollable::internals` does.
pub(super) mod internals {
    use super::Axis;

    /// A rail's bar, along its scroller's axis.
    #[derive(Clone, Copy)]
    pub struct Bar {
        pub width: u16,
        pub axis: Axis,
    }
}

/// A layer drawn above a widget, in the shape of iced's `overlay`, which
/// re-exports its `Element` from a private module, as iced_core's
/// `overlay` says `mod element; pub use element::Element;`.
pub mod overlay {
    mod element {
        use super::Overlay;

        /// A layer behind a box, as iced's `overlay::Element`, whose box
        /// may borrow for `'a`.
        pub struct Element<'a, Message, Theme, Renderer> {
            overlay: Box<dyn Overlay<Message, Theme, Renderer> + 'a>,
        }

        impl<'a, Message, Theme, Renderer> Element<'a, Message, Theme, Renderer> {
            /// The layer `overlay`, as iced's `overlay::Element::new`.
            pub fn new(overlay: Box<dyn Overlay<Message, Theme, Renderer> + 'a>) -> Self {
                Self { overlay }
            }

            /// What the layer shows.
            pub fn describe(&self) -> String {
                self.overlay.describe()
            }
        }
    }

    pub use element::Element;

    /// What a layer is, as iced's `Overlay`.
    pub trait Overlay<Message, Theme, Renderer> {
        /// What it shows.
        fn describe(&self) -> String;
    }
}

/// Text at a size, in the shape of iced_core's `Text<Content = String>`:
/// a struct generic over its content, which a default fixes.
pub mod caption {
    /// Where a caption sits on its line, as iced_core's
    /// `alignment::Vertical`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Align {
        Top,
        Center,
    }

    /// A caption of `content`, as iced_core's `Text`.
    pub struct Caption<Content = String> {
        pub content: Content,
        pub size: u16,
        pub align: Align,
        pub wide: bool,
    }
}

/// The classes a theme gives a scroller, as iced's `scrollable::Catalog`.
pub trait Catalog {
    /// A scroller's class.
    type Class<'a>;

    /// The class a scroller starts with.
    fn default<'a>() -> Self::Class<'a>;

    /// The mark `class` gives.
    fn mark(class: &Self::Class<'_>) -> char;
}

/// A class that marks by a closure, as iced's `scrollable::StyleFn`.
pub type MarkFn<'a> = Box<dyn Fn() -> char + 'a>;

impl Catalog for crate::Theme {
    type Class<'a> = MarkFn<'a>;

    fn default<'a>() -> Self::Class<'a> {
        Box::new(|| '^')
    }

    fn mark(class: &Self::Class<'_>) -> char {
        class()
    }
}

/// The scroller's icon, private, as iced's `AutoScrollIcon<'a, Class>`,
/// which borrows its scroller's class.
struct Icon<'a, Class> {
    offset: u16,
    class: &'a Class,
}

/// The icon's size at any class, as iced's `AutoScrollIcon::SIZE`.
impl<Class> Icon<'_, Class> {
    const SIZE: u16 = 40;
}

/// For the theme's class, which only the trait's `Theme` names, as iced's
/// `impl Overlay<Message, Theme, Renderer> for AutoScrollIcon<'_,
/// Theme::Class<'_>>`.
impl<Message, Theme, Renderer> overlay::Overlay<Message, Theme, Renderer>
    for Icon<'_, Theme::Class<'_>>
where
    Theme: Catalog,
{
    fn describe(&self) -> String {
        // A literal of a crate's generic struct at the instance its
        // default fixes, and one that takes the rest from it, as iced's
        // `AutoScrollIcon::draw` writes `core::Text { content, align_y,
        // ..arrow }`: `..arrow` reads `size` and `wide`, which the body
        // touches nowhere else.
        let arrow = caption::Caption {
            content: String::new(),
            size: 12,
            align: caption::Align::Center,
            wide: false,
        };
        let up = caption::Caption {
            content: "up".to_owned(),
            align: caption::Align::Top,
            ..arrow
        };
        // A native value of a type a macro writes, and its derived
        // members, as iced's scrollable `State::default` calls
        // `keyboard::Modifiers::default()`.
        let held = crate::keys::unmodified();
        format!(
            "icon {} {} of {} {}{}{}{} {} {}",
            self.offset,
            Theme::mark(self.class),
            Self::SIZE,
            mark_of::<crate::widgets::open::Renderer>(),
            shade_of::<relay::lamp::Lamp<relay::lamp::Wick>>(),
            shade_of::<relay::Torch>(),
            dot_of::<crate::widgets::open::Renderer>(),
            up.content,
            held == crate::keys::Modifiers::default()
        )
    }
}

/// What draws a scroller's icon, as iced's `text::Renderer`, whose
/// `ICON_FONT` each backend gives.
pub trait Drawer {
    /// The mark the icon draws with, as `ICON_FONT`.
    const MARK: char;
}

impl Drawer for crate::widgets::open::Wide {
    const MARK: char = '>';
}

impl Drawer for crate::widgets::open::Narrow {
    const MARK: char = '<';
}

/// A renderer over two backends draws with its first's mark, as iced's
/// fallback renderer's `ICON_FONT` is `A::ICON_FONT`.
impl<A: Drawer, B: Drawer> Drawer for crate::widgets::fallback::Renderer<A, B> {
    const MARK: char = A::MARK;
}

/// The mark `D` draws with, read through its parameter, as iced's
/// `AutoScrollIcon::draw` reads `Renderer::ICON_FONT`.
fn mark_of<D: Drawer>() -> char {
    D::MARK
}

/// What a backend paints with, as iced's `text::Renderer` lays text out
/// with its `Paragraph`.
pub trait Painter {
    /// What it paints with, as `Paragraph`.
    type Ink;
    /// Its dot, as `ICON_FONT`.
    const DOT: char;
}

/// The one ink the backends share, as iced_graphics's `text::Paragraph`.
pub struct Wash;

impl Painter for crate::widgets::open::Wide {
    type Ink = Wash;
    const DOT: char = '.';
}

impl Painter for crate::widgets::open::Narrow {
    type Ink = Wash;
    const DOT: char = ':';
}

/// A renderer over two backends that paint with one ink, as iced's
/// fallback renderer's impl of `text::Renderer` asks `B:
/// core::text::Renderer<Paragraph = A::Paragraph>`, dots with its first's.
impl<A: Painter, B: Painter<Ink = A::Ink>> Painter for crate::widgets::fallback::Renderer<A, B> {
    type Ink = A::Ink;
    const DOT: char = A::DOT;
}

/// The dot `P` gives, read through its parameter.
fn dot_of<P: Painter>() -> char {
    P::DOT
}

/// The shade `S` gives, read through its parameter at a crate type the
/// program names no path to, whose impl is in its own crate, as iced's
/// fallback renderer's `ICON_FONT` is in iced_renderer.
fn shade_of<S: parts::shade::Shaded>() -> u8 {
    S::SHADE
}

/// What a scroll asks of the scroller, as iced's public
/// `scrollable::Action<Message>`, which only private generic code of its
/// crate makes and matches, at the program's message.
pub enum Action<Message> {
    None,
    Custom(Message),
}

/// The scroller's own handling of an action, private, as iced's
/// `Action::perform`, which matches the action at whatever message the
/// scroller carries.
impl<Message> Action<Message> {
    fn idle() -> Self {
        Action::None
    }

    fn perform(self, published: &mut Vec<Message>) -> &'static str {
        match self {
            Action::None => "idle",
            Action::Custom(message) => {
                published.push(message);
                "published"
            }
        }
    }
}

/// The scroller's state.
struct State {
    segment: Segment,
    interact: Interact,
    bar: internals::Bar,
}

impl State {
    fn new(offset: u16) -> Self {
        Self {
            segment: Segment {
                start: offset,
                length: 10,
                axis: Axis::Y,
            },
            interact: Interact {
                content: Some(Content { cursor: offset + 1 }),
            },
            bar: internals::Bar {
                width: 3,
                axis: Axis::Y,
            },
        }
    }

    fn label(&self) -> String {
        let cursor = self
            .interact
            .content
            .as_ref()
            .map_or(0, |content| content.cursor);
        let axis = if self.segment.axis == Axis::Y && self.bar.axis == Axis::Y {
            "y"
        } else {
            "x"
        };
        // A dependency's macro, as iced_widget's `log::trace!`.
        let traced = parts::traced!("bar {}", self.bar.width);
        format!(
            "scroller {}+{} at {cursor} {axis} bar {} traced {traced}",
            self.segment.start, self.segment.length, self.bar.width
        )
    }
}

impl<Message, W, Theme, Renderer> Widget<Message, Theme, Renderer> for Scroller<'_, Message, W>
where
    W: Widget<Message, Theme, Renderer>,
    Theme: Catalog,
{
    fn labels(&self, labels: &mut Vec<String>) {
        labels.push(State::new(self.offset).label());
        // An action at the program's message that no native code makes or
        // matches, as iced's `Scrollable::update` performs its `on_scroll`.
        let mut published = Vec::new();
        labels.push(format!(
            "action {}",
            Action::<Message>::idle().perform(&mut published)
        ));
        let class = Theme::default();
        // The element's arguments are the collection's, as iced's
        // `Scrollable::overlay` chains its icon, an `Option`, after its
        // content's overlays into the `Vec` it gives.
        let icon = Some(overlay::Element::new(Box::new(Icon {
            offset: self.offset,
            class: &class,
        })));
        let overlays: Vec<overlay::Element<'_, Message, Theme, Renderer>> = Vec::new();
        let icons: Vec<overlay::Element<'_, Message, Theme, Renderer>> =
            overlays.into_iter().chain(icon).collect();
        for icon in &icons {
            labels.push(icon.describe());
        }
        self.content.labels(labels);
    }

    fn press(&self, label: &str) -> Option<Message> {
        match &self.on_scroll {
            Some(on_scroll) if label == "scroll" => Some(on_scroll(self.offset)),
            _ => self.content.press(label),
        }
    }
}
