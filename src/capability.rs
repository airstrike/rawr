//! Compile-time capabilities promised by resolved nominal types.

/// A capability that can be derived by a Rawr nominal type.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    /// A value can be produced without arguments.
    Default,
    /// A value has a deterministic debug representation.
    Debug,
    /// A value can be cloned under Rawr value semantics.
    Clone,
    /// A value can be copied under Rawr value semantics.
    Copy,
    /// A value supports partial equality.
    PartialEq,
    /// A value supports total equality.
    Eq,
    /// A value supports partial ordering (`#[derive(PartialOrd)]`).
    PartialOrd,
    /// A value supports total ordering (`#[derive(Ord)]`).
    Ord,
    /// A value can key a hashed collection (`#[derive(Hash)]`).
    Hash,
    /// A value may cross the framework's thread boundary.
    Send,
    /// A value contains no non-static borrowed data.
    Static,
    /// An imported type the crate implements `Iterator` for: a `for` loop
    /// walks it by its `next` (D558 slice 2). Never derived.
    Iterator,
    /// An imported type the crate implements `std::error::Error` for: a
    /// value of it boxes as a `Box<dyn Error>` (#1451). Never derived.
    Error,
}

impl Kind {
    pub(crate) const ALL: [Self; 13] = [
        Self::Default,
        Self::Debug,
        Self::Clone,
        Self::Copy,
        Self::PartialEq,
        Self::Eq,
        Self::PartialOrd,
        Self::Ord,
        Self::Hash,
        Self::Send,
        Self::Static,
        Self::Iterator,
        Self::Error,
    ];

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "Default" => Some(Self::Default),
            "Debug" => Some(Self::Debug),
            "Clone" => Some(Self::Clone),
            "Copy" => Some(Self::Copy),
            "PartialEq" => Some(Self::PartialEq),
            "Eq" => Some(Self::Eq),
            "Hash" => Some(Self::Hash),
            _ => None,
        }
    }

    /// A derivable std trait: the capabilities `from_name` reads in bounds,
    /// and `PartialOrd` and `Ord`, whose bounds are traits.
    pub(crate) fn from_derive(name: &str) -> Option<Self> {
        match name {
            "PartialOrd" => Some(Self::PartialOrd),
            "Ord" => Some(Self::Ord),
            name => Self::from_name(name),
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Debug => "Debug",
            Self::Clone => "Clone",
            Self::Copy => "Copy",
            Self::PartialEq => "PartialEq",
            Self::Eq => "Eq",
            Self::PartialOrd => "PartialOrd",
            Self::Ord => "Ord",
            Self::Hash => "Hash",
            Self::Send => "Send",
            Self::Static => "Static",
            Self::Iterator => "Iterator",
            Self::Error => "Error",
        }
    }

    /// The std trait the capability is, by definition: `core::fmt::Debug`
    /// for `Debug`. `None` for `Send` and `Static`, which no impl states,
    /// and `Iterator`, which is never derived.
    pub(crate) const fn std_trait(self) -> Option<&'static str> {
        match self {
            Self::Default => Some("core::default::Default"),
            Self::Debug => Some("core::fmt::Debug"),
            Self::Clone => Some("core::clone::Clone"),
            Self::Copy => Some("core::marker::Copy"),
            Self::PartialEq => Some("core::cmp::PartialEq"),
            Self::Eq => Some("core::cmp::Eq"),
            Self::PartialOrd => Some("core::cmp::PartialOrd"),
            Self::Ord => Some("core::cmp::Ord"),
            Self::Hash => Some("core::hash::Hash"),
            Self::Send | Self::Static | Self::Iterator | Self::Error => None,
        }
    }

    const fn bit(self) -> u16 {
        match self {
            Self::Default => 1 << 0,
            Self::Debug => 1 << 1,
            Self::Clone => 1 << 2,
            Self::Copy => 1 << 3,
            Self::PartialEq => 1 << 4,
            Self::Eq => 1 << 5,
            Self::Send => 1 << 6,
            Self::Static => 1 << 7,
            Self::PartialOrd => 1 << 8,
            Self::Ord => 1 << 9,
            Self::Hash => 1 << 10,
            Self::Iterator => 1 << 11,
            Self::Error => 1 << 12,
        }
    }
}

/// An opaque set proving the capabilities validated for one type definition.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Set(u16);

/// An exact canonical set of capabilities attached to a symbolic item.
///
/// The representation is compared directly and is not a serialized digest or
/// a cross-version compatibility promise.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Fingerprint(Box<[Name]>);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Name {
    Default,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Send,
    Static,
    Iterator,
    Error,
}

impl Set {
    /// Create an empty capability set.
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    /// Create a canonical set from explicit capability declarations.
    #[must_use]
    pub fn from_explicit(capabilities: impl IntoIterator<Item = Kind>) -> Self {
        let mut set = Self::new();
        for capability in capabilities {
            set.insert(capability);
        }
        set
    }

    /// Return whether this set contains a capability.
    #[must_use]
    pub const fn contains(self, capability: Kind) -> bool {
        self.0 & capability.bit() != 0
    }

    pub(crate) fn insert(&mut self, capability: Kind) {
        self.0 |= capability.bit();
    }

    pub(crate) fn remove(&mut self, capability: Kind) {
        self.0 &= !capability.bit();
    }

    pub(crate) fn fingerprint(self) -> Fingerprint {
        let capabilities = Kind::ALL
            .into_iter()
            .filter(|capability| self.contains(*capability))
            .map(Name::from)
            .collect();
        Fingerprint(capabilities)
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = Kind> {
        Kind::ALL
            .into_iter()
            .filter(move |capability| self.contains(*capability))
    }
}

impl std::ops::BitOrAssign for Set {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitAnd for Set {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

impl Default for Fingerprint {
    fn default() -> Self {
        Set::default().fingerprint()
    }
}

impl From<Kind> for Name {
    fn from(value: Kind) -> Self {
        match value {
            Kind::Default => Self::Default,
            Kind::Debug => Self::Debug,
            Kind::Clone => Self::Clone,
            Kind::Copy => Self::Copy,
            Kind::PartialEq => Self::PartialEq,
            Kind::Eq => Self::Eq,
            Kind::PartialOrd => Self::PartialOrd,
            Kind::Ord => Self::Ord,
            Kind::Hash => Self::Hash,
            Kind::Send => Self::Send,
            Kind::Static => Self::Static,
            Kind::Iterator => Self::Iterator,
            Kind::Error => Self::Error,
        }
    }
}

impl crate::digest::Write for Set {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2200);
        writer.count(self.iter().count());
        for capability in self.iter() {
            write_kind(writer, capability);
        }
        Ok(())
    }
}

impl crate::digest::Write for Fingerprint {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2210);
        writer.count(self.0.len());
        for capability in &self.0 {
            writer.tag(match capability {
                Name::Default => 0x2221,
                Name::Debug => 0x2222,
                Name::Clone => 0x2223,
                Name::Copy => 0x2224,
                Name::PartialEq => 0x2225,
                Name::Eq => 0x2226,
                Name::Send => 0x2227,
                Name::Static => 0x2228,
                Name::PartialOrd => 0x2229,
                Name::Ord => 0x222a,
                Name::Hash => 0x222b,
                Name::Iterator => 0x222c,
                Name::Error => 0x222d,
            });
        }
        Ok(())
    }
}

// Only the imported event mapper digests, a rust-import build's.
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
fn write_kind(writer: &mut crate::digest::Writer, capability: Kind) {
    writer.tag(match capability {
        Kind::Default => 0x2231,
        Kind::Debug => 0x2232,
        Kind::Clone => 0x2233,
        Kind::Copy => 0x2234,
        Kind::PartialEq => 0x2235,
        Kind::Eq => 0x2236,
        Kind::Send => 0x2237,
        Kind::Static => 0x2238,
        Kind::PartialOrd => 0x2239,
        Kind::Ord => 0x223a,
        Kind::Hash => 0x223b,
        Kind::Iterator => 0x223c,
        Kind::Error => 0x223d,
    });
}
