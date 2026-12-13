//! Pixels in the shape of the image crate's: a tuple struct with a public
//! array field, and a buffer whose methods, inherent and of a trait, lend
//! one of its pixels `&mut`, as `GenericImage::get_pixel_mut` does.

/// A pixel's four channels, as image's `Rgba<T>(pub [T; 4])`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pixel(pub [u8; 4]);

/// Pixels in a row, as image's `ImageBuffer`.
#[derive(Debug, Default)]
pub struct Buffer {
    pixels: Vec<Pixel>,
    /// How often a pixel was lent mutably.
    lent: usize,
}

impl Buffer {
    /// `count` transparent pixels.
    pub fn new(count: usize) -> Self {
        Self {
            pixels: vec![Pixel([0; 4]); count],
            lent: 0,
        }
    }

    /// The pixel at `index`, lent mutably.
    pub fn get_mut(&mut self, index: usize) -> &mut Pixel {
        self.lent += 1;
        &mut self.pixels[index]
    }

    /// The pixel at `index`, lent mutably, if there is one, as pane_grid's
    /// `State::get_mut`.
    pub fn pixel(&mut self, index: usize) -> Option<&mut Pixel> {
        self.lent += 1;
        self.pixels.get_mut(index)
    }

    /// How often `get_mut`, `pixel` and `pixel_mut` were called.
    pub fn lent(&self) -> usize {
        self.lent
    }

    /// The pixel at `index`.
    pub fn get(&self, index: usize) -> Pixel {
        self.pixels[index]
    }

    /// Every pixel's channels, as the crate reads them.
    pub fn describe(&self) -> String {
        format!("{:?}", self.pixels)
    }
}

/// An image whose pixels can be changed in place, as image's
/// `GenericImage`.
pub trait Image {
    /// The pixel at `index`, lent mutably.
    fn pixel_mut(&mut self, index: usize) -> &mut Pixel;
}

impl Image for Buffer {
    fn pixel_mut(&mut self, index: usize) -> &mut Pixel {
        self.lent += 1;
        &mut self.pixels[index]
    }
}

/// Pixels under a name they borrow, as quick-xml's `Reader<&[u8]>` borrows
/// its input: a value of a scope frame's region.
#[derive(Debug)]
pub struct Strip<'a> {
    name: &'a str,
    buffer: Buffer,
}

impl<'a> Strip<'a> {
    /// `count` transparent pixels named `name`.
    pub fn new(name: &'a str, count: usize) -> Self {
        Self {
            name,
            buffer: Buffer::new(count),
        }
    }

    /// The pixel at `index`, lent mutably.
    pub fn get_mut(&mut self, index: usize) -> &mut Pixel {
        self.buffer.get_mut(index)
    }

    /// The pixel at `index`, lent mutably, if there is one.
    pub fn pixel(&mut self, index: usize) -> Option<&mut Pixel> {
        self.buffer.pixel(index)
    }

    /// The strip's name and every pixel's channels, as the crate reads
    /// them, and how often a pixel was lent.
    pub fn describe(&self) -> String {
        format!(
            "{} {} lent {}",
            self.name,
            self.buffer.describe(),
            self.buffer.lent()
        )
    }
}

/// Sets every channel of `pixel` to `value`.
pub fn fill(pixel: &mut Pixel, value: u8) {
    pixel.0 = [value; 4];
}

/// Where a pen is, as iced's `InputMethod`: a variant with named fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Up,
    Down { at: i32, width: i32 },
}

/// A pen whose mode is lent mutably, as iced_core's
/// `Shell::input_method_mut` lends its input method.
#[derive(Debug)]
pub struct Pen {
    mode: Mode,
}

impl Pen {
    /// A pen down at `at`.
    pub fn down(at: i32) -> Self {
        Self {
            mode: Mode::Down { at, width: 1 },
        }
    }

    /// The pen's mode, lent mutably.
    pub fn mode_mut(&mut self) -> &mut Mode {
        &mut self.mode
    }

    /// The pen's mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }
}
