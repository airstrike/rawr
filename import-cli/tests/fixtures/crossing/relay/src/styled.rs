//! A menu's styles, as iced_widget's `overlay::menu::Catalog`, in a module
//! of their own, which imports no std trait.

use std::marker::PhantomData;

/// What styles a menu, as iced_widget's `overlay::menu::Catalog`.
pub trait Catalog {
    /// A menu's class.
    type Class<'a>;
}

/// A menu's style in `class`, as `Menu::new` takes `&self.menu_class`:
/// only the class names the theme, which a later use fixes for rustc.
pub fn styled<Theme: Catalog>(class: &<Theme as Catalog>::Class<'_>) -> PhantomData<Theme> {
    let _ = class;
    PhantomData
}
