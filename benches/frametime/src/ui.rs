// rawr
//! iced's widgets for nested columns and rows of text and buttons, ported
//! from iced at be88873: iced_core's `Length`, `Limits`, `Tree`, `Layout`
//! and `flex::resolve` (its static, main-fluid and alignment passes), and
//! iced_widget's `Column`, `Row`, `Text` and `Button`, with `diff`,
//! `layout`, `update` and `draw` as iced writes them. A tree's state is an
//! enum where iced downcasts a `Box<dyn Any>`.

mod button;
mod column;
mod cursor;
mod defaults;
mod element;
mod event;
pub mod flex;
mod helpers;
mod interface;
pub mod layout;
mod length;
mod limits;
mod row;
mod shell;
pub mod style;
mod text;
mod theme;
mod tree;
mod widget;

pub use button::{Button, Press};
pub use column::Column;
pub use cursor::Cursor;
pub use defaults::Defaults;
pub use element::Element;
pub use event::Event;
pub use helpers::{button, text};
pub use interface::Interface;
pub use layout::Layout;
pub use length::Length;
pub use limits::Limits;
pub use row::Row;
pub use shell::Shell;
pub use text::Text;
pub use theme::Theme;
pub use tree::{State, Tag, Tree};
pub use widget::Widget;
