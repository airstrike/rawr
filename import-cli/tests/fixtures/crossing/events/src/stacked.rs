//! A crate trait whose provided method boxes its implementor as the
//! trait's object, in the shape of iced's `Widget::_boxed`, which
//! `column![..]` calls through `$crate::core::Widget::_boxed($x)`, and a
//! crate generic type that implements it, as iced's `Container`.

/// `$cell` boxed by the trait's provided method and labelled, as iced's
/// `column![..]` boxes each widget.
#[macro_export]
macro_rules! stacked {
    ($cell:expr) => {
        $crate::stacked::Stacked::stacked($cell).label()
    };
}

/// `$cell` labelled through the trait, with nothing boxed.
#[macro_export]
macro_rules! labelled {
    ($cell:expr) => {
        $crate::stacked::Stacked::label(&$cell)
    };
}

/// What a cell labels itself, which the crate's concrete code calls
/// through a trait object.
pub trait Stacked {
    /// The cell's label.
    fn label(&self) -> String;

    /// The cell boxed as its trait object, as iced's `Widget::_boxed`.
    fn stacked<'a>(self) -> Stack<'a>
    where
        Self: Sized + 'a,
    {
        Stack::new(self)
    }
}

/// A cell held as its trait object, as iced's `Element`.
pub struct Stack<'a>(Box<dyn Stacked + 'a>);

impl<'a> Stack<'a> {
    /// `item`, held as its trait object.
    pub fn new(item: impl Stacked + 'a) -> Self {
        Self(Box::new(item))
    }

    /// The held cell's label, in brackets, by the crate's concrete code.
    #[must_use]
    pub fn label(&self) -> String {
        format!("[{}]", self.0.label())
    }
}

/// A word the crate labels as it is.
pub struct Word(pub String);

impl Stacked for Word {
    fn label(&self) -> String {
        self.0.clone()
    }
}

/// `item` on a plate, a crate generic type, as iced's `Container`.
pub struct Plate<S>(S);

/// `item` on a plate.
pub fn plate<S: Stacked>(item: S) -> Plate<S> {
    Plate(item)
}

impl<S: Stacked> Stacked for Plate<S> {
    fn label(&self) -> String {
        format!("_{}_", self.0.label())
    }
}
