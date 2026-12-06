//! The crate index of a program's configuration (D1120.4): each package's
//! modules, definitions, impl headers, imports and visibilities, kept under
//! rawr's home per configuration, and the resolution of names over them to
//! each item's canonical identity.

pub(crate) mod package;
pub(crate) mod scope;
pub(crate) mod store;
