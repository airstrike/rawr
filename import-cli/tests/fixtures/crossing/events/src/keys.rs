//! A key whose character type has a default, as iced's `keyboard::Key<C =
//! SmolStr>`, inside an event that names it without arguments.

/// A key's text, as smol_str's `SmolStr`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text(String);

impl Text {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    Tab,
    Escape,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key<C = Text> {
    Named(Named),
    Character(C),
    Unidentified,
}

#[derive(Clone, Debug)]
pub enum Event {
    KeyPressed { key: Key, shift: bool },
    Other,
}

pub fn press(key: Key, shift: bool) -> Event {
    Event::KeyPressed { key, shift }
}

pub fn typed(text: &str) -> Event {
    press(Key::Character(Text(text.to_owned())), false)
}

pub fn name(key: &Key) -> String {
    format!("{key:?}")
}

/// A key press as iced's `keyboard::Event::KeyPressed` gives it: its keys
/// beside the text it types, an `Option` of the defaulted parameter's type.
#[derive(Clone, Debug)]
pub enum Typed {
    KeyPressed {
        key: Key,
        modified_key: Key,
        text: Option<Text>,
        repeat: bool,
    },
    KeyReleased {
        key: Key,
    },
}

/// What `filter` keeps of a few presses, as iced's
/// `keyboard::listen().filter_map(..)` hands its closure each event.
pub fn listen<T>(filter: impl Fn(Typed) -> Option<T>) -> Vec<T> {
    let character = |text: &str| Key::Character(Text(text.to_owned()));
    [
        Typed::KeyPressed {
            key: character("a"),
            modified_key: character("A"),
            text: Some(Text("A".to_owned())),
            repeat: false,
        },
        Typed::KeyPressed {
            key: Key::Named(Named::Tab),
            modified_key: Key::Named(Named::Tab),
            text: None,
            repeat: true,
        },
        Typed::KeyReleased {
            key: character("a"),
        },
        Typed::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            text: None,
            repeat: false,
        },
    ]
    .into_iter()
    .filter_map(filter)
    .collect()
}

/// The modifiers held, which a macro writes in a private module this one
/// re-exports, as iced_core's `bitflags!` writes `keyboard::Modifiers` in
/// `keyboard::modifiers`: no item of either module's text declares it.
mod modifiers {
    /// Writes a set of flags named `$name`, with the attributes given.
    macro_rules! flags {
        ($(#[$meta:meta])* $name:ident) => {
            $(#[$meta])*
            pub struct $name {
                bits: u8,
            }
        };
    }

    flags! {
        /// The modifier keys held, as iced's `Modifiers`.
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
        Modifiers
    }

    impl Modifiers {
        /// Whether the shift key is held, written beside the macro's
        /// output, as iced_core's `Modifiers::shift` is beside its
        /// `bitflags!`.
        pub fn shift(self) -> bool {
            self.bits & 1 != 0
        }
    }
}

pub use modifiers::Modifiers;

/// The modifiers no key holds, whose signature names `Modifiers`, so the
/// running build holds the type, as iced's keyboard events hold theirs.
pub fn unmodified() -> Modifiers {
    Modifiers::default()
}
