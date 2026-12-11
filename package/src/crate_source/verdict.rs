//! Whether a crate use runs native, crosses as a trait's stand-in, runs
//! from source or is refused (D1186.1): one pure function of the use and
//! the frozen build, which the check and the runner both ask. It never
//! reads the records or what a compile has declared so far, so a verdict
//! never changes as code grows.
//!
//! The build is what the use is decided against: the check's native
//! generation plan, which builds each use the verdict leaves native, or a
//! running build's carrier, which holds what it was built with. A runner
//! built from a check's plan reaches the check's verdict on each use.

use rawr_import_model::runner::manifest;
use rawr_import_model::runner::manifest::coverage;
use rawr_import_vocabulary::classify::representability::convert;
use rawr_import_vocabulary::surface::instance::ScriptImpl;
use rawr_resolve::imported_use::ImportedUse;
use rawr_runtime::host;

/// Where one crate use runs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Verdict {
    /// The build holds the use's native code.
    Native,
    /// The build holds the use's item at a trait's stand-in at these
    /// positions of its types, where the use gives a crate type of its own:
    /// that type runs from source and its values cross as the stand-in
    /// (D1156.2, D1152.5).
    StandIn(Box<[usize]>),
    /// The use runs from its item's source, for this reason.
    Source(Why),
    /// The build holds no native code for the use, and its item has no
    /// source form a save may run, or names a resident type's structure
    /// (D1156.1, D1157.3).
    Refused,
}

/// Why a use runs from source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Why {
    /// It needs a program impl no stand-in carries, as a crate's `Tint:
    /// From<S>` met by the program's `From<Mood> for Tint`.
    Crosses,
    /// Its type is one the check left to rustc to infer where no input of
    /// the item names it (`ImportedUse::open`).
    Open,
    /// Its bound asks of a program type what the runner's class can't
    /// answer, as `iced::run`'s `State: Default` (D1136).
    BeyondClass,
    /// A slot takes a borrow no slot lends.
    Unlent,
    /// The build holds no native code for it.
    Unheld,
}

impl Why {
    /// What the verbose log says of it.
    pub(crate) const fn says(self) -> &'static str {
        match self {
            Self::Crosses => "crosses a program impl no stand-in carries",
            Self::Open => "open to rustc",
            Self::BeyondClass => "asks of a program type what the runner's class can't answer",
            Self::Unlent => "a slot takes a borrow no slot lends",
            Self::Unheld => "not in the runner",
        }
    }
}

/// What holds a build's native code.
#[derive(Clone, Copy)]
pub(crate) enum Coverage<'a> {
    /// The check's native generation plan, which builds each use the
    /// verdict leaves native.
    Plan,
    /// A plan held to the configuration's prepared set alone (D1121.7's
    /// test mode), sorted.
    Prepared(&'a [ImportedUse]),
    /// A running build, by the carrier it was built with.
    Carrier(&'a manifest::Carrier),
    /// A running build already known to hold none of the uses asked.
    Unheld,
}

/// The frozen build a use is decided against: what holds its native code,
/// the program impls that cross with a use's types, and which uses name a
/// type the build holds natively.
pub(crate) struct Build<'a> {
    coverage: Coverage<'a>,
    impls: &'a dyn Fn(&ImportedUse) -> Box<[ScriptImpl]>,
    resident: &'a dyn Fn(&ImportedUse) -> bool,
}

impl<'a> Build<'a> {
    pub(crate) fn new(
        coverage: Coverage<'a>,
        impls: &'a dyn Fn(&ImportedUse) -> Box<[ScriptImpl]>,
        resident: &'a dyn Fn(&ImportedUse) -> bool,
    ) -> Self {
        Self {
            coverage,
            impls,
            resident,
        }
    }

    /// Whether the build holds `using`'s native code, `impls` crossing.
    fn covers(&self, using: &ImportedUse, impls: &[ScriptImpl]) -> bool {
        match self.coverage {
            Coverage::Plan => true,
            Coverage::Prepared(prepared) => prepared.binary_search(using).is_ok(),
            Coverage::Carrier(carrier) => matched(using, impls, carrier).is_some(),
            Coverage::Unheld => false,
        }
    }

    /// Where the build holds `using`'s item at a trait's stand-in.
    fn stands_in(&self, using: &ImportedUse, impls: &[ScriptImpl]) -> Option<Box<[usize]>> {
        match self.coverage {
            Coverage::Carrier(carrier) => stands_in(using, impls, carrier),
            Coverage::Plan | Coverage::Prepared(_) | Coverage::Unheld => None,
        }
    }
}

/// Where `using` runs against `build`. `source_form` says whether its item
/// has a source form a save may run; it is asked only when the verdict
/// turns on it.
///
/// A concrete use runs native where the build holds it, and is refused
/// elsewhere, unless the closure it takes makes it generic, which runs
/// from source there. A generic one runs from source where it needs what no
/// native instance can give (`Why`), unless it names a resident type;
/// native where the build holds it; at a stand-in where the build holds
/// its item there; from source where it has a source form; and is refused
/// otherwise.
pub(crate) fn of(
    using: &ImportedUse,
    build: &Build<'_>,
    source_form: impl FnOnce() -> bool,
) -> Verdict {
    let impls = (build.impls)(using);
    if using.types.is_empty() {
        if build.covers(using, &impls) {
            return Verdict::Native;
        }
        // An item generic over the closure it takes alone, as iced's
        // `container::layout(.., impl FnOnce(..))`, is generic to rustc:
        // where the build holds it at no closure, it runs from source.
        return if using.callable && !(build.resident)(using) && source_form() {
            Verdict::Source(Why::Unheld)
        } else {
            Verdict::Refused
        };
    }
    let resident = (build.resident)(using);
    let needs = if crosses(&impls) {
        Some(Why::Crosses)
    } else if using.open {
        Some(Why::Open)
    } else if using.beyond_class {
        Some(Why::BeyondClass)
    } else if using.unlent {
        Some(Why::Unlent)
    } else {
        None
    };
    let mut source_form = Some(source_form);
    let mut form = || source_form.take().is_some_and(|form| form());
    if let Some(why) = needs
        && !resident
        && form()
    {
        return Verdict::Source(why);
    }
    if build.covers(using, &impls) {
        return Verdict::Native;
    }
    if let Some(positions) = build.stands_in(using, &impls) {
        return Verdict::StandIn(positions);
    }
    // A use whose need asked its form already has none: `form` is false.
    if !resident && form() {
        return Verdict::Source(Why::Unheld);
    }
    Verdict::Refused
}

/// Whether one of `crossing`, the program impls a crate generic use
/// crosses with, is one no runner stand-in can carry (D1120.2): an impl
/// of a std or foreign trait for a crate type at a program type, as
/// `From<Mood> for Tint`. Such a use is interpreted. An impl for a
/// program type, of a crate trait (`impl canvas::Program for Arc`, a
/// custom `Widget`) or a std one, is forwarded by the type's stand-in
/// (D594), so it leaves the use native.
pub(crate) fn crosses(crossing: &[ScriptImpl]) -> bool {
    crossing
        .iter()
        .any(|script| !matches!(script.owner(), convert::Type::Script { .. }))
}

/// The use `carrier` matches for `used`, `impls` crossing with its types,
/// or `None` when it doesn't cover it.
pub(crate) fn matched<'c>(
    used: &ImportedUse,
    impls: &[ScriptImpl],
    carrier: &'c manifest::Carrier,
) -> Option<coverage::Matched<'c>> {
    // A dependency crate's item from that crate's root, as the carrier
    // names it: `iced::__rawr_crate_iced_widget_<id>::Column` is
    // `iced_widget::Column`.
    let path = host::path::public(&used.path);
    carrier.cover(
        facts(used, &path, impls),
        functions(used),
        used.mappers.iter().map(|mapper| coverage::Mapper {
            position: mapper.position,
            seal: &mapper.seal,
        }),
    )
}

/// The positions of `used`'s types at which `carrier` holds its item at a
/// trait's stand-in where `used` gives a crate type of its own, as a save
/// that adds a `container(..)` to a `column![..]` sees `Widget::boxed` at
/// a `Container` the floor never held: the container runs from source and
/// its value crosses as `Widget`'s stand-in, which the floor holds `boxed`
/// at (D1156.2, D1156.3). `None` when `carrier` holds it at no stand-in.
pub(crate) fn stands_in(
    used: &ImportedUse,
    impls: &[ScriptImpl],
    carrier: &manifest::Carrier,
) -> Option<Box<[usize]>> {
    let path = host::path::public(&used.path);
    let held = carrier.stands_in(
        facts(used, &path, impls),
        functions(used),
        used.mappers.iter().map(|mapper| coverage::Mapper {
            position: mapper.position,
            seal: &mapper.seal,
        }),
    );
    // One line per use, under `RAWR_TRACE_USES=1` (`interpreted::of_uses`).
    if held.is_some() && std::env::var_os("RAWR_TRACE_USES").is_some_and(|trace| trace == "1") {
        eprintln!(
            "rawr: crate use {} is held at a trait's stand-in, which its value crosses as once it runs from source",
            used.path
        );
    }
    held
}

/// `used`'s facts as a carrier's inventory holds a use's, by its public
/// `path`, `impls` crossing.
pub(crate) fn facts<'u>(
    used: &'u ImportedUse,
    path: &'u str,
    impls: &'u [ScriptImpl],
) -> coverage::Use<'u> {
    coverage::Use {
        path,
        definition: used.definition.as_deref(),
        selector: &used.selector,
        endpoint: None,
        types: &used.types,
        constants: &used.constants,
        slots: &used.slots,
        impls,
    }
}

/// The static functions `used` passes, as a carrier matches them.
fn functions(used: &ImportedUse) -> impl ExactSizeIterator<Item = coverage::Function<'_>> + Clone {
    used.functions.iter().map(|function| coverage::Function {
        position: function.position,
        path: &*function.path,
        selector: &function.selector,
    })
}
