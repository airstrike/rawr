//! The names rawr generates for a program's items and for the program
//! modules of a crate's source, which the runtime reads back.

use crate::ImmutableString;

/// A private function's generated name: its path, and a block item's
/// place among its module's block items of its name, which no user reads
/// (`function_display_name`).
pub fn private_function_name(key: &crate::item::Key) -> ImmutableString {
    match key.block() {
        Some(block) => format!("{PRIVATE_FUNCTION}{key}{BLOCK_ITEM}{block}").into(),
        None => format!("{PRIVATE_FUNCTION}{key}").into(),
    }
}

pub(crate) const PRIVATE_FUNCTION: &str = "\0rawr.function.";

/// What separates a block item's place from its path in its generated name.
const BLOCK_ITEM: char = '\0';

/// What a method's generated name starts with, before its path
/// (`method::Definition::symbol`).
pub const PRIVATE_METHOD: &str = "\0rawr.method.";

/// What the name of a closure passed to native code starts with, before
/// its path (`dispatch::write_closures`).
pub const PRIVATE_CLOSURE: &str = "\0rawr.closure.";

/// A function's name as a user reads it: a private function's, a
/// method's or a closure's path in its crate (`main::geometry::area`,
/// `main::Counter::bump`, `main::run{closure#0}`), and any other name as
/// it is.
pub fn function_display_name(name: &str) -> &str {
    if let Some(path) = name.strip_prefix(PRIVATE_FUNCTION) {
        return path.split(BLOCK_ITEM).next().unwrap_or(path);
    }
    if let Some(path) = name.strip_prefix(PRIVATE_CLOSURE) {
        return path;
    }
    // A block's method has its owner's place before its path.
    match name.strip_prefix(PRIVATE_METHOD) {
        Some(symbol) => symbol.rsplit(BLOCK_ITEM).next().unwrap_or(symbol),
        None => name,
    }
}

/// The generated function that drops a value: its own `drop`, then its
/// parts.
pub const GLUE: &str = "__rawr_drop_glue";

/// The name a lowering calls `narrow` by.
pub(crate) const NARROW: &str = "\0rawr.number.narrow";

/// What the names of a script type's own operations begin with, the
/// type's key, its schema's and its support's ids and the operation's
/// name following: `\0rawr.nominal.main::Size.<schema>.<support>.validate`.
pub(crate) const NOMINAL: &str = "\0rawr.nominal.";

/// What the names of a script type's own operations begin with that a
/// lowering calls by to tag a value it
/// passes to a generic parameter as unsigned or `f32`, the shape and the
/// flags following: `\0rawr.number.unsigned.shaped.u.0`.
pub(crate) const TAG_SHAPED: &str = "\0rawr.number.unsigned.shaped.";

/// The prefix of a program module that holds a crate module's generic items.
const PREFIX: &str = "__rawr_crate";

/// The prefix of the trait that holds the generic inherent methods a
/// crate-source module gives one of its crate's own concrete types: rustc
/// lets no other crate add inherent methods to a type, so the program
/// module holds them as this trait's impl, which is in scope wherever the
/// type is, as inherent methods are.
pub const INHERENT: &str = "__rawr_inherent__";

/// The prefix of the function that holds a crate trait's provided method
/// (`provided`).
const PROVIDED: &str = "__rawr_provided__";

/// The name of the function that holds the provided method `member` of
/// the crate trait `trait_name` (`provided`).
pub fn provided(trait_name: &str, member: &str) -> String {
    format!("{PROVIDED}{trait_name}__{member}")
}

/// Whether the function `name` holds a crate trait's provided method
/// (`provided`).
pub fn is_provided(name: &str) -> bool {
    name.starts_with(PROVIDED)
}

/// The prefix of the function that holds a member of a crate type's
/// inherent impl over its owner (`member`).
const MEMBER: &str = "__rawr_member__";

/// The name of the function that holds the member `member` of the crate
/// type `owner`'s inherent impl, over its owner: a method's receiver is
/// its first input.
pub fn member(owner: &str, member: &str) -> String {
    format!("{MEMBER}{owner}__{member}")
}

/// The owner and the member the function `name` holds (`member`), when it
/// holds one.
pub fn member_of(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix(MEMBER)?.split_once("__")
}

/// The path a lowering keeps for the member `member` of the impl of the
/// crate trait at `trait_path` for `self_type`, a type no path names, as
/// `<&str as iced_core::text::IntoFragment>::into_fragment`: Rust's
/// qualified path, which the reveal reads back (`impl_member_of`) to find
/// the impl by the trait's identity and its self type.
pub fn impl_member(self_type: &str, trait_path: &str, member: &str) -> String {
    format!("<{self_type} as {trait_path}>::{member}")
}

/// The self type, the trait's path and the member an [`impl_member`] path
/// names, when it is one.
pub fn impl_member_of(path: &str) -> Option<(&str, &str, &str)> {
    let (qualified, member) = path.strip_prefix('<')?.rsplit_once(">::")?;
    let (self_type, trait_path) = qualified.rsplit_once(" as ")?;
    Some((self_type, trait_path, member))
}

/// The owner a piece declares the member of a trait's impl for a type no
/// path names over (`member`): the trait's name and the impl's place
/// among its module's impls, as `IntoFragment_impl4`.
pub fn impl_owner(trait_name: &str, place: usize) -> String {
    format!("{trait_name}_impl{place}")
}

/// Whether the function `name` of the program module at `modules` binds a
/// crate-source module's concrete item (`bound`).
#[cfg(feature = "rust-import")]
pub fn is_binding(modules: &[ImmutableString], name: &str) -> bool {
    modules.first().is_some_and(|module| is_name(module)) && name.starts_with(BINDING)
}

/// Whether `trait_name` holds a crate-source module's inherent methods.
pub fn is_inherent(trait_name: &str) -> bool {
    trait_name.starts_with(INHERENT)
}

/// Whether `module` is the name of a program module that holds a crate
/// module's generic items ([`name`]).
pub fn is_name(module: &str) -> bool {
    module
        .strip_prefix(PREFIX)
        .is_some_and(|rest| rest.starts_with("__"))
}

/// The crate whose module the program module `module` holds the generic
/// items of ([`name`]): `events` of `__rawr_crate__events__tinted`, and
/// `__rawr_source_iced_core` of
/// `__rawr_crate____rawr_source_iced_core__layout`, a crate whose name
/// itself starts with `__` (the program's hidden dependency on a crate run
/// from source).
pub fn crate_of(module: &str) -> Option<&str> {
    let rest = module.strip_prefix(PREFIX)?.strip_prefix("__")?;
    let leading = rest.len() - rest.trim_start_matches('_').len();
    let end = rest[leading..]
        .find("__")
        .map_or(rest.len(), |at| leading + at);
    Some(&rest[..end]).filter(|krate| krate.len() > leading)
}

/// The path of the crate module whose generic items the program module
/// `module` holds ([`name`]): `events::tinted` of
/// `__rawr_crate__events__tinted`, its crate first ([`crate_of`]).
pub fn path_of(module: &str) -> Option<Vec<&str>> {
    let krate = crate_of(module)?;
    let rest = module.strip_prefix(PREFIX)?.strip_prefix("__")?;
    let modules = rest.get(krate.len()..)?;
    let mut path = vec![krate];
    if !modules.is_empty() {
        path.extend(modules.strip_prefix("__")?.split("__"));
    }
    Some(path)
}

/// The program module that holds the generic items of the crate module at
/// `path` (`events::tinted` is `__rawr_crate__events__tinted`).
pub fn name<S: AsRef<str>>(path: &[S]) -> ImmutableString {
    let mut name = String::from(PREFIX);
    for segment in path {
        name.push_str("__");
        name.push_str(segment.as_ref());
    }
    name.into()
}

/// The prefix of each function that binds a concrete item.
pub const BINDING: &str = "__rawr_bind_";

/// The type parameter that stands for `Self`.
pub const SELF_TYPE: &str = "__RawrSelf";
