//! The looks of a picker, in the shape of iced_widget's `text_input`
//! module, whose `Catalog` another widget's module names by a `use` of the
//! module, as `combo_box` writes `<Theme as text_input::Catalog>::Class`.

/// The classes a theme gives a picker, as iced's `text_input::Catalog`.
pub trait Catalog {
    /// A picker's class.
    type Class<'a>;

    /// The class a picker starts with.
    fn default<'a>() -> Self::Class<'a>;

    /// The shade `class` gives.
    fn shade(class: &Self::Class<'_>) -> u16;
}

impl Catalog for crate::Theme {
    type Class<'a> = u16;

    fn default<'a>() -> Self::Class<'a> {
        4
    }

    fn shade(class: &Self::Class<'_>) -> u16 {
        *class * 2
    }
}
