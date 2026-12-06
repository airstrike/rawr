//! A trait object's pointer and the auto traits it names, as a crate's
//! `&'static dyn Trait`, `&'a dyn Trait` or `Box<dyn Trait + Send>` holds
//! them (D872).

use serde::{Deserialize, Serialize};

/// The pointer an object is behind.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Pointer {
    /// `&'static dyn Trait`: a static's place, or an object native code
    /// gave, which lives as long as the program.
    Lasting,
    /// `&'a dyn Trait`, lent for a call.
    Shared,
    /// `&'a mut dyn Trait`, lent for a call, as iced lends a widget's
    /// `operate` its `&mut dyn Operation`.
    Mutable,
    /// `Box<dyn Trait>`, which owns its value.
    Boxed,
    /// `Pin<Box<dyn Trait>>`: a [`Pointer::Boxed`] with a pin tag, as
    /// futures's `BoxStream` is (D1142.2). Native code makes and pins it;
    /// the runner moves only the box, never its value, and never pins a
    /// box again.
    Pinned,
    /// `Rc<dyn Trait>`, which shares its value (#1304).
    Rc,
    /// `Arc<dyn Trait>`, which shares its value across threads (#1304).
    Arc,
    /// The runner's one stand-in for the trait, a sized type that owns a
    /// program's value of any type and implements the trait by calling
    /// the value's impl: what a crate's `T: Trait` is where the program's
    /// value fills it, so no runner is built for the value's type (#2698).
    StandIn,
}

impl Pointer {
    /// Whether the object owns its value, as a `Box`, `Rc` or `Arc` does,
    /// rather than borrowing it.
    #[must_use]
    pub const fn owns(self) -> bool {
        matches!(
            self,
            Self::Boxed | Self::Pinned | Self::Rc | Self::Arc | Self::StandIn
        )
    }
}

/// An auto trait an object names beside its trait.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Auto {
    Send,
    Sync,
}

impl Auto {
    /// Its Rust path.
    #[must_use]
    pub const fn rust_path(self) -> &'static str {
        match self {
            Self::Send => "::core::marker::Send",
            Self::Sync => "::core::marker::Sync",
        }
    }
}
