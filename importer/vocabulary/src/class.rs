//! The runner's class (D1125.1): a program value of any type where native
//! generic code takes a Rust type.

/// The std traits the runner's class implements, each through the
/// program's impl for the value's own type, or as its derive does
/// (D1125.5): the one list the generator writes the class's impls from and
/// the check reads, so a bound on a program type held as the class asks
/// only these of it (`beyond_class`, D1137.4). It has no `Default` and no
/// `Copy`, so a use that needs one runs from source (D1125.2(a), D1124.3).
pub const CLASS_TRAITS: [&str; 7] = [
    "Clone",
    "Debug",
    "Display",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
];
