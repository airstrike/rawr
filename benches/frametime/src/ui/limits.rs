// rawr
//! The space a widget may take.

use super::Length;
use crate::renderer::{Padding, Size};

/// The space a widget may take, as iced_core's `layout::Limits`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub min: Size<f32>,
    pub max: Size<f32>,
    pub compression: Size<bool>,
}

impl Limits {
    pub fn new(min: Size<f32>, max: Size<f32>) -> Limits {
        Limits::with_compression(min, max, Size::new(false, false))
    }

    pub fn with_compression(min: Size<f32>, max: Size<f32>, compression: Size<bool>) -> Limits {
        Limits {
            min,
            max,
            compression,
        }
    }

    pub fn bounds(&self) -> Size<f32> {
        self.max
    }

    pub fn width(mut self, width: Length) -> Limits {
        match width {
            Length::Shrink => self.compression.width = true,
            Length::Fit => self.compression.width = false,
            Length::Fixed(amount) => {
                let width = amount.min(self.max.width).max(self.min.width);
                self.min.width = width;
                self.max.width = width;
                self.compression.width = false;
            }
            Length::Fill | Length::FillPortion(_) => {}
        }
        self
    }

    pub fn height(mut self, height: Length) -> Limits {
        match height {
            Length::Shrink => self.compression.height = true,
            Length::Fit => self.compression.height = false,
            Length::Fixed(amount) => {
                let height = amount.min(self.max.height).max(self.min.height);
                self.min.height = height;
                self.max.height = height;
                self.compression.height = false;
            }
            Length::Fill | Length::FillPortion(_) => {}
        }
        self
    }

    pub fn shrink(&self, padding: Padding) -> Limits {
        let min = Size::new(
            (self.min.width - padding.horizontal()).max(0.0),
            (self.min.height - padding.vertical()).max(0.0),
        );
        let max = Size::new(
            (self.max.width - padding.horizontal()).max(0.0),
            (self.max.height - padding.vertical()).max(0.0),
        );
        Limits {
            min,
            max,
            compression: self.compression,
        }
    }

    pub fn resolve(&self, width: Length, height: Length, intrinsic: Size<f32>) -> Size<f32> {
        Size::new(
            self.resolve_width(width, intrinsic.width),
            self.resolve_height(height, intrinsic.height),
        )
    }

    pub fn resolve_width(&self, width: Length, intrinsic: f32) -> f32 {
        resolve(
            self.min.width,
            self.max.width,
            self.compression.width,
            width,
            intrinsic,
        )
    }

    pub fn resolve_height(&self, height: Length, intrinsic: f32) -> f32 {
        resolve(
            self.min.height,
            self.max.height,
            self.compression.height,
            height,
            intrinsic,
        )
    }
}

fn resolve(min: f32, max: f32, compression: bool, length: Length, intrinsic: f32) -> f32 {
    match length {
        Length::Fill | Length::FillPortion(_) if !compression => max.max(min),
        Length::Fixed(amount) => amount.min(max).max(min),
        _ => intrinsic.min(max).max(min),
    }
}
