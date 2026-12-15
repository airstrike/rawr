//! A menu of options, as iced_widget's `overlay::menu`: a module of a crate
//! the program reaches only through another, whose `Listed::new` a
//! from-source body of that other crate calls by its full path. Its text
//! types are `parts`' through the crate's re-export of it, as `overlay::menu`
//! writes `use crate::core::text;`. Its module imports std's `Hash`, which
//! nothing else the program compiles names, and a variant of std's
//! `Ordering`, which a compile's models take only by reading the program
//! again, as they read it again for `overlay::menu`'s `Catalog`. Its
//! `picked`, which hashes nothing, joins before `Listed` does, so an earlier
//! piece of the module imports `Hash` and resolves nothing through it.

use std::cmp::Ordering::Equal;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::core::widget::text;
use crate::rolled::{self, Rolled};

/// A menu of an option, as iced_widget's `overlay::menu::Menu`: a crate's
/// public generic struct whose fields are private, among them a borrowed
/// closure, and whose `new` writes its literal. No body the running build
/// compiled makes one, so the build holds it nowhere.
pub struct Listed<'a, T> {
    option: &'a T,
    format: &'a dyn Fn(&T) -> String,
    width: usize,
    /// How it trims, as `Menu`'s `ellipsis: text::Ellipsis`.
    trimming: text::Trimming,
}

impl<'a, T> Listed<'a, T> {
    /// A menu of `option`, shown by `format`, as iced_widget's
    /// `Menu::new`.
    pub fn new(option: &'a T, format: &'a dyn Fn(&T) -> String) -> Self {
        Listed {
            option,
            format,
            width: 2,
            trimming: text::Trimming::default(),
        }
    }

    /// Its option, shown at its width, marked where it trims. Nothing
    /// shows where its width hashes apart from the width `new` gives.
    pub fn shown(&self) -> String {
        if hashed(self.width).cmp(&hashed(2)) != Equal {
            return String::new();
        }
        let shown = format!("{:>1$}", (self.format)(self.option), self.width);
        if self.trimming == text::Trimming::Marked {
            format!("{shown}~")
        } else {
            shown
        }
    }
}

impl<T> Listed<'_, T> {
    /// Its option in a roll at `Theme`, as iced_widget's `Menu::overlay`
    /// builds its `Overlay` over a `Scrollable` of its `List`.
    pub fn rolled<Theme: rolled::Rolls>(&self) -> String {
        let layer = Unrolled::<T, Theme>::new(self.option);
        format!(
            "{} {}",
            (self.format)(layer.rolled.content().option),
            layer.rolled.shown()
        )
    }
}

impl<T> Listed<'_, T> {
    /// What its option's roll lays over it at `Theme`, as iced_widget's
    /// `Overlay` calls its `Scrollable`'s `overlay`, which calls its
    /// `List`'s.
    pub fn overlaid<Theme: rolled::Rolls>(&self) -> String {
        Unrolled::<T, Theme>::new(self.option).rolled.overlaid()
    }

    /// What its option's roll lays over it at `Theme`, through a trait of
    /// another crate.
    pub fn laid<Theme: rolled::Rolls>(&self) -> String {
        let mut layer = Unrolled::<T, Theme>::new(self.option);
        layer.rolled.laid()
    }
}

/// A menu's option, private, as iced_widget's `overlay::menu::List`.
struct Choice<'a, T> {
    option: &'a T,
}

/// A menu's option lays nothing over its roll: its impl leaves `overlay`
/// to the trait, as `List`'s impl of `Widget` does.
impl<T> rolled::Overlays for Choice<'_, T> {}

/// A menu's option lays nothing either: its impl of another crate's trait
/// leaves `laid` to the trait, as `List`'s impl of iced_core's `Widget`
/// leaves `overlay`.
impl<T> crate::core::laid::Laid for Choice<'_, T> {}

/// A menu's layer over a roll of its option, private, as iced_widget's
/// `overlay::menu::Overlay`, whose field holds a `Scrollable` of the
/// module's private `List`, which `Overlay::new` builds.
struct Unrolled<'a, T, Theme: rolled::Rolls> {
    rolled: Rolled<'a, T, Choice<'a, T>, Theme>,
}

impl<'a, T, Theme: rolled::Rolls> Unrolled<'a, T, Theme> {
    /// A layer over a roll of `option`, as `Overlay::new` writes
    /// `Scrollable::new(List { .. }).height(height)`.
    fn new(option: &'a T) -> Self {
        let rolled = Rolled::new(Choice { option }).height(3u16);
        Unrolled { rolled }
    }
}

/// A pick of a menu, as `Menu::new` takes `&mut` borrows of a combo box's
/// `menu` and `hovered_option` and a closure that changes its `editor`:
/// the menu is picked once, at its first option.
pub fn picked(menu: &mut u8, hovered: &mut Option<usize>, mut chosen: impl FnMut(u8)) {
    *menu += 1;
    *hovered = Some(0);
    chosen(*menu);
}

/// `width`'s hash, as std's `Hash` for `usize` writes it.
fn hashed(width: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    width.hash(&mut hasher);
    hasher.finish()
}
