// rawr
//! How a widget fills its space.

/// How a widget fills its space, as iced_core's `Length`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Fill,
    FillPortion(u16),
    Shrink,
    Fit,
    Fixed(f32),
}

impl Length {
    pub fn fill_factor(&self) -> u16 {
        match self {
            Length::Fill => 1,
            Length::FillPortion(factor) => *factor,
            Length::Shrink | Length::Fit | Length::Fixed(_) => 0,
        }
    }

    pub fn is_fit(&self) -> bool {
        matches!(self, Length::Fit)
    }

    /// The length of a container that stacks `other` in its main axis.
    pub fn stack(self, other: Length) -> Length {
        self.merge(other)
    }

    /// The length of a container that holds `other` in its cross axis.
    pub fn cross(self, other: Length) -> Length {
        self.merge(other)
    }

    fn merge(self, other: Length) -> Length {
        match (self, other) {
            (Length::Shrink | Length::Fixed(_) | Length::Fill | Length::FillPortion(_), _) => self,
            (_, Length::Fill | Length::FillPortion(_)) => Length::Fill,
            _ => Length::Fit,
        }
    }
}

impl From<f32> for Length {
    fn from(amount: f32) -> Self {
        Length::Fixed(amount)
    }
}
