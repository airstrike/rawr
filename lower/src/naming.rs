//! The names of generated functions, dispatchers and placeholders in the
//! lowered text, and how a generated name reads in a diagnostic.

use rawr_resolve::method;
use rawr_runtime::ast::NOMINAL_MATCH_SENTINEL;
use rawr_runtime::naming::private_function_name;
use rawr_runtime::resolved;
use rawr_runtime::ImmutableString;

/// The shadow crate's module that holds a marked `async fn main`'s entry
/// (`package::entry`).
pub const ENTRY_MODULE: &str = "__rawr_entry";

#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const LITERAL: &str = "__rawr_new__";
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
const UPDATED: &str = "__rawr_with__";
#[cfg(feature = "rust-import")]
const TYPE_ID: &str = "__rawr_type_id__";
/// The prefixes of the accessors of a struct's private fields, which no
/// name a crate writes starts with.
#[cfg(feature = "rust-import")]
const FIELD: &str = "__rawr_field__";
#[cfg(feature = "rust-import")]
const FIELD_MUT: &str = "__rawr_field_mut__";
#[cfg(feature = "rust-import")]
const SETTER: &str = "__rawr_set__";
#[cfg(feature = "rust-import")]
const COPIER: &str = "__rawr_get__";

/// The forwarder that builds the struct `owner` from each of its `fields`,
/// in declared order, which its name spells: a literal that names a
/// private field, as the struct's module may write.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub fn literal(owner: &str, fields: &[&str]) -> String {
    let mut name = format!("{LITERAL}{owner}");
    for field in fields {
        name.push_str("__");
        name.push_str(field);
    }
    name
}

/// The forwarder that builds the struct `owner` from a base and a new value
/// of its field `field`, `Owner { field: value, ..base }`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub fn updated(owner: &str, field: &str) -> String {
    format!("{UPDATED}{owner}__{field}")
}

/// The accessor of the private field `field` of a struct in its crate's
/// canonical copy, `fn(&Owner) -> &Field`, or with `mutable` its `&mut`
/// (D1120.3): a concrete struct's method, of the field's name alone, and a
/// generic struct's function over its parameters, of the field's name
/// after the struct's (`Shell__event_status`).
#[cfg(feature = "rust-import")]
pub fn accessor(field: &str, mutable: bool) -> String {
    let prefix = if mutable { FIELD_MUT } else { FIELD };
    format!("{prefix}{field}")
}

/// The store of the private field `field` of a generic struct in its
/// crate's canonical copy, `fn(&mut Owner, Field)`, by the field's name
/// after the struct's, as [`accessor`] names the struct's accessors.
#[cfg(feature = "rust-import")]
pub fn setter(field: &str) -> String {
    format!("{SETTER}{field}")
}

/// The copy of the `Copy` private field `field` of a generic struct in its
/// crate's canonical copy, `fn(&Owner) -> Field`, named as [`setter`]
/// names its store.
#[cfg(feature = "rust-import")]
pub fn copier(field: &str) -> String {
    format!("{COPIER}{field}")
}

/// The forwarder that gives the concrete type `owner`'s real `TypeId`, as
/// the build that compiled it has it (D1191.2).
#[cfg(feature = "rust-import")]
pub fn type_id_of(owner: &str) -> String {
    format!("{TYPE_ID}{owner}")
}

pub(super) const SENTINEL: &str = "__rawr_nominal_op_";
pub(super) const METHOD_SENTINEL: &str = "__rawr_nominal_method_";
pub(super) const FUNCTION_SENTINEL: &str = "__rawr_nominal_function_";
/// What a template's call is written with until its instance is known
/// (D1115): as long as `FUNCTION_SENTINEL`, so the instance's name is
/// written over it in place.
pub(super) const INSTANCE_SENTINEL: &str = "__rawr_nominal_instance_";
const _: () = assert!(INSTANCE_SENTINEL.len() == FUNCTION_SENTINEL.len());
/// What a template method's call is written with until its instance is
/// known, two shorter than `INSTANCE_SENTINEL` as `METHOD_SENTINEL` is
/// than `FUNCTION_SENTINEL`.
pub(super) const METHOD_INSTANCE_SENTINEL: &str = "__rawr_nominal_template_";
const _: () =
    assert!(METHOD_INSTANCE_SENTINEL.len() + DIGITS - 2 == METHOD_SENTINEL.len() + DIGITS);
/// A rewrite's target for a script function's own name where the lowered
/// text calls something else by it: the call reaches only the runtime's
/// functions (`rewrite_call`).
pub(super) const NATIVE_ONLY: &str = "\0rawr.native-only";
pub(super) const DISPATCH_SENTINEL: &str = "__rawr_nominal_dispatch_";
/// The program's dispatcher of `Debug::fmt`, present when it has a
/// hand-written `Debug` impl; it falls back to [`DEBUG_GENERIC`].
#[cfg(any(test, feature = "debugging"))]
pub const DEBUG_DISPATCHER: &str = "__rawr_nominal_dispatch_Debug__fmt";
/// The `Debug` text of any value: a derive's, a builtin's or a crate
/// type's. Present when the program formats with `Debug` or a debugger is
/// registered while it compiles.
pub const DEBUG_GENERIC: &str = "\0rawr.generic.debug";
/// The `Debug` text of a local by its declared type, as a debugger reads
/// it (`format::register_declared_debug`). Present while a debugger is
/// registered.
#[cfg(any(test, feature = "test-fixtures", feature = "debugging"))]
pub const DEBUG_DECLARED: &str = "\0rawr.declared.debug";
/// The generated function from a type witness to that type's default.
pub(super) const DEFAULT_DISPATCHER: &str = "__rawr_nominal_default";
/// The generated function from an opaque output (D1109) to the witness of
/// its hidden type.
pub(super) const HIDDEN_DISPATCHER: &str = "__rawr_nominal_hidden";
pub(super) const CLOSURE_SENTINEL: &str = "__rawr_nominal_closure_";
pub(super) const PRIVATE_PREFIX: &str = "\0rawr.nominal.";

/// A method's generated name, by its symbol: a lowering that calls it
/// names it the same in every generation of the program, however the
/// program's methods are numbered (#1718).
pub(super) fn method_name(definition: &method::Definition) -> String {
    stable(METHOD_SENTINEL, &definition.symbol())
}

/// A method's generated name, by its key, as `method_name` names its
/// definition's.
pub(super) fn method_key_name(key: &rawr_runtime::item::Key) -> String {
    stable(METHOD_SENTINEL, &method::symbol(key))
}

/// A function's generated name, by its key, as `method_name`.
pub(super) fn function_name(key: &rawr_runtime::item::Key) -> String {
    stable(FUNCTION_SENTINEL, &private_function_name(key))
}

/// What the names of the ops and patterns of the body of `key`, a
/// function, method or instance, say before their numbers in a part
/// numbered `part` (`Parser::numbering`): the digest of the part's
/// numbering and the body's identity, so a body's names never depend on
/// the bodies before it (D1167.4).
pub(super) fn body_numbering(part: &str, key: &rawr_runtime::item::Key) -> ImmutableString {
    // One digest of both, as short as a function's name, so an op's name
    // fits the placeholder a call is written over (`call_placeholder`).
    format!("{}_", stable("", &format!("{part}|{key:?}"))).into()
}

/// The name of each of `program`'s sources, at its id's index: its path
/// and the module it holds, so the inline modules of one file are each
/// their own, and never its place in the program (D1167.4).
pub(super) fn source_names(program: &rawr_resolve::Program) -> Box<[Box<str>]> {
    let source = program.source();
    let mut names = (0..source.texts().count())
        .map(|index| {
            Box::from(source.identity_at(rawr_runtime::program::source::Id::from_index(index)))
        })
        .collect::<Box<[Box<str>]>>();
    for script in program.scripts() {
        if let Some(name) = names.get_mut(script.source().index()) {
            let namespace = script.namespace();
            *name = format!(
                "{name}#{}::{}",
                namespace.package(),
                namespace
                    .modules()
                    .iter()
                    .map(ImmutableString::as_str)
                    .collect::<Vec<_>>()
                    .join("::")
            )
            .into();
        }
    }
    names
}

/// What the names of the ops, patterns and closures of a part of the
/// source named `identity` (`source_names`) say first: the digest of the source's identity, then
/// `role`, the part's, never the source's place in the program, so a
/// module opened before it keeps its names and its kept lowering
/// (D1167.4, #2698).
pub(super) fn part_numbering(identity: &str, role: char) -> ImmutableString {
    format!("{}{role}", stable("", identity)).into()
}

/// How many base-62 digits of its symbol's digest a generated name ends
/// with (`stable`).
const DIGITS: usize = 12;

/// The length of the longest generated function or method name, which a
/// placeholder that becomes a call of one has room for (`call_placeholder`).
const LONGEST_NAME: usize = if FUNCTION_SENTINEL.len() > METHOD_SENTINEL.len() {
    FUNCTION_SENTINEL.len() + DIGITS
} else {
    METHOD_SENTINEL.len() + DIGITS
};

/// A placeholder named `head` that a call's `helper(` is written over once
/// the helper is known: one longer than `head` and than any generated
/// function or method name, for the `(`.
pub(super) fn call_placeholder(head: &str) -> String {
    let width = head.len().max(LONGEST_NAME) + 1;
    format!("{head:_<width$}")
}

/// `sentinel`, then the first `DIGITS` digits of `symbol`'s digest in
/// base 62: an identifier no other symbol's reaches but by a 71-bit
/// collision.
fn stable(sentinel: &str, symbol: &str) -> String {
    use sha2::Digest as _;
    const ALPHABET: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let digest = sha2::Sha256::digest(symbol.as_bytes());
    let mut name = String::with_capacity(sentinel.len() + DIGITS);
    name.push_str(sentinel);
    name.extend(
        digest[..DIGITS]
            .iter()
            .map(|byte| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()])),
    );
    name
}

pub(super) fn private_method_name(definition: &method::Definition) -> String {
    definition.symbol().into()
}

/// The placeholder of the pattern numbered `index` after `numbering`, its
/// source's part (`Parser::numbering`).
pub(super) fn pattern_name(numbering: &str, index: usize) -> String {
    format!("{NOMINAL_MATCH_SENTINEL}{numbering}{index}")
}

/// The placeholder of the `text.into()` numbered `index`.
pub(super) fn text_into_placeholder(index: usize) -> String {
    call_placeholder(&format!("__rawr_nominal_text_into_{index:010}"))
}

/// The placeholder of the `parse` numbered `index` whose target isn't
/// known yet (`settle_parses`), with room for the head of a parse into
/// any of the body's `generics` (`generic_parse_head`).
pub(super) fn parse_placeholder<'a>(
    index: usize,
    generics: impl IntoIterator<Item = &'a str>,
) -> String {
    let placeholder = call_placeholder(&format!("__rawr_nominal_parse_{index:010}"));
    let width = generics
        .into_iter()
        .map(|name| generic_parse_head(name).len())
        .fold(placeholder.len(), usize::max);
    format!("{placeholder:_<width$}")
}

/// The head of `s.parse()` into the generic `T: FromStr` named `param`, up
/// to the parsed text: its `from_str` dispatcher, given `T`'s witness.
pub(super) fn generic_parse_head(param: &str) -> String {
    format!(
        "{}({}, ",
        static_dispatcher_name("FromStr", "from_str"),
        witness_variable(param)
    )
}

/// A trait's name as a generated name holds it: a trait known by its path,
/// `home::IntoView`, as `home__IntoView`, and each other character no
/// identifier holds as `_`, as `<S as Clone>::clone::Shape` of a block's
/// trait has them.
fn identifier(trait_name: &str) -> std::borrow::Cow<'_, str> {
    if trait_name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return trait_name.into();
    }
    trait_name
        .replace("::", "__")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .into()
}

/// The text of a generic trait's argument list: `i64, String`.
pub(super) fn instance_text(arguments: &[resolved::Type]) -> String {
    arguments
        .iter()
        .map(rawr_runtime::resolved::full_type_name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The dispatcher of `trait_name::method` for the trait's instance
/// `index` of a generic trait; `FALLBACK_INSTANCE` dispatches by the
/// receiver's type alone. Same length as `instance_placeholder`.
pub(super) fn instance_dispatcher_name(trait_name: &str, method: &str, index: usize) -> String {
    format!(
        "{DISPATCH_SENTINEL}{}__{method}__{index:08}",
        identifier(trait_name)
    )
}

/// A call's dispatcher before inference fixes its trait arguments.
pub(super) fn instance_placeholder(trait_name: &str, method: &str, pending: usize) -> String {
    format!(
        "{DISPATCH_SENTINEL}{}__{method}__p{pending:07}",
        identifier(trait_name)
    )
}

pub(super) const FALLBACK_INSTANCE: usize = 99_999_999;

/// The generated function that runs `trait_name::function`, a function
/// without `self`, for the type a witness names.
pub(super) fn static_dispatcher_name(trait_name: &str, function: &str) -> String {
    format!(
        "{DISPATCH_SENTINEL}static_{}__{function}",
        identifier(trait_name)
    )
}

/// The static dispatcher of a generic trait's function without `self` for
/// the trait's instance `index`, as `instance_dispatcher_name`.
pub(super) fn static_instance_dispatcher_name(
    trait_name: &str,
    function: &str,
    index: usize,
) -> String {
    format!(
        "{DISPATCH_SENTINEL}static_{}__{function}__{index:08}",
        identifier(trait_name)
    )
}

/// A static call's dispatcher before inference fixes its trait arguments.
pub(super) fn static_instance_placeholder(
    trait_name: &str,
    function: &str,
    pending: usize,
) -> String {
    format!(
        "{DISPATCH_SENTINEL}static_{}__{function}__p{pending:07}",
        identifier(trait_name)
    )
}

/// The hidden parameter carrying the witness of the generic `name`.
pub(super) fn witness_variable(name: &str) -> String {
    format!("__rawr_witness_{name}")
}

/// A placeholder long enough for any witness it becomes: an opaque
/// output's (D1109) names its place and a script type argument's id.
pub(super) fn witness_placeholder(index: usize) -> String {
    format!("__rawr_nominal_witness_{index:048}")
}

/// The generated function that runs `trait_name::method` for a value by its
/// runtime type.
pub(super) fn trait_dispatcher_name(trait_name: &str, method: &str) -> String {
    format!("{DISPATCH_SENTINEL}{}__{method}", identifier(trait_name))
}

/// A placeholder before the text of a pending `text.into()`, long enough
/// for the helper that marks the text lent at `'static`, which it becomes
/// where the impl the use selects borrows the text, and blank elsewhere.
pub(super) fn lent_text_placeholder(index: usize) -> String {
    format!("__rawr_nominal_lent_text_{index:010}")
}

/// A placeholder long enough for any method helper name it becomes.
pub(super) fn conversion_placeholder(index: usize) -> String {
    format!("__rawr_nominal_conversion_{index:010}")
}

/// The placeholder after the value of the pending `try_into()` at
/// `index`, which the integer `try_from`'s operands are written over.
pub(super) fn try_operands_placeholder(index: usize) -> String {
    format!("__rawr_nominal_try_operands_{index:010}")
}

#[cfg(test)]
mod tests {
    use super::{body_numbering, trait_dispatcher_name, DEBUG_DISPATCHER, DEBUG_GENERIC};
    use crate::op::PreludeOp;
    use rawr_runtime::item::{Key, Kind};

    /// The `Debug` names a debugger looks up are the names the compiler
    /// registers the generic `Debug` op and the `Debug::fmt` dispatcher by.
    #[test]
    fn the_debug_names_are_the_registered_ones() {
        assert_eq!(
            format!("\0rawr.{}", PreludeOp::GenericDebug.name()),
            DEBUG_GENERIC
        );
        assert_eq!(trait_dispatcher_name("Debug", "fmt"), DEBUG_DISPATCHER);
    }

    /// A body's ops and patterns are numbered by its identity in its part,
    /// never by how many the bodies before it lowered to, so a body a save
    /// doesn't change keeps its names, and its kept lowering, when one
    /// before it gains an op or a new instance sorts before it (D1167.4,
    /// #2698).
    #[test]
    fn a_body_is_numbered_by_its_identity() {
        let key = |name: &str| Key::new("app".into(), Box::default(), name.into(), Kind::Function);
        let view = body_numbering("3_", &key("view"));
        assert_eq!(view, body_numbering("3_", &key("view")));
        assert_ne!(view, body_numbering("3_", &key("update")));
        assert_ne!(view, body_numbering("4_", &key("view")));
        assert!(view.ends_with('_'));
    }
}
