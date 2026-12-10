//! The field tokens each struct's module child mints (D1194.2): one
//! `const fn` per sized field of a struct that isn't packed, generic over
//! the struct's type and const parameters, that gives the field's token
//! from `rawr_field::field!` or `rawr_field::member!` written inside the
//! owning module, so privacy, layout and the projection stay rustc's and
//! nothing a caller passes reaches the macro's unsafe block (D1163.1). A
//! private-typed field's token is minted the same way; only its type's
//! name stays private (D1194.3).
//!
//! A struct that carries no lifetime has its token over `Fixed` families,
//! a `Field<S, F>`. A struct that carries one has one family, declared
//! beside it in the child, `__RawrFamily__S<..>`, its lifetimes one `'x`,
//! and each field's family is the one whose type at `'x` is the field's:
//! `Fixed<F>` where it names no lifetime of the struct, `Mut<..>`,
//! `Ref<..>` or `Boxed<..>` of its referent's family where it is a
//! reference or `Box` of a sized type, so the runtime reaches the referent
//! (D1193.4), and else a family of its own declared beside the struct's.
//!
//! The child names the crate `__rawr_field`, which every canonical copy's
//! manifest adds (`canonical::fielded`).

use std::fmt::Write as _;

/// The path the child names rawr's field crate by.
const CRATE: &str = "::__rawr_field";
/// The lifetime a family is indexed by, which no crate writes.
const INDEX: &str = "'__rawr_x";

/// A struct whose fields a module's child mints tokens of, its texts
/// written from the child.
pub(super) struct Minted<'s> {
    /// The struct's name, as its module names it.
    pub(super) name: &'s str,
    /// Each parameter as declared, `'a`, `M: Clone` or `const N: usize`.
    pub(super) declared: Vec<String>,
    /// The `where` clause's predicates, when it has one.
    pub(super) predicates: Option<String>,
    /// Each parameter's name, a lifetime's with its quote.
    pub(super) names: Vec<&'s str>,
    /// Its `cfg`s, each on a line of its own.
    pub(super) cfgs: String,
    /// The struct's type over its parameters, as the child names it:
    /// `super::Shell<'a, M>`. A family and a token hold only where it is
    /// sized, which a parameter or an alias in its last field may leave it
    /// not.
    pub(super) own: String,
    /// Whether it is `pub`, so its family is: another crate's runner lends
    /// its values under that family (D1193.3). Any other struct's family,
    /// and every field's own, is no more visible than the struct's module,
    /// as a family's type may be private there (E0446).
    pub(super) public: bool,
}

impl Minted<'_> {
    /// The struct's lifetimes, each with its quote.
    fn lifetimes(&self) -> Vec<&str> {
        self.names
            .iter()
            .copied()
            .filter(|name| name.starts_with('\''))
            .collect()
    }

    /// Whether it carries a lifetime, and so has a family of its own.
    fn carries(&self) -> bool {
        self.names.iter().any(|name| name.starts_with('\''))
    }

    /// Its type and const parameters as a function or an impl over its
    /// family declares them, each type `'static` as a family's is, and the
    /// `where` clause they hold under: a bound that names one of its
    /// lifetimes holds at every `'x` (`for<'x>`), and a lifetime's own
    /// bounds go, since every lifetime of it is `'x`.
    fn generics(&self) -> (String, String) {
        let lifetimes = self.lifetimes();
        let mut parameters = Vec::new();
        let mut predicates = Vec::new();
        for declared in &self.declared {
            if declared.starts_with('\'') {
                continue;
            }
            if declared.starts_with("const ") {
                parameters.push(declared.clone());
                continue;
            }
            let name = top_split(declared, ':')[0];
            let bounds = declared
                .get(name.len() + 1..)
                .map_or_else(Vec::new, |bounds| top_split(bounds, '+'));
            let name = name.trim();
            let mut kept = Vec::new();
            for bound in bounds {
                let bound = bound.trim();
                if bound.starts_with('\'') {
                    continue;
                }
                if mentions(bound, &lifetimes) {
                    predicates.push(format!(
                        "for<{INDEX}> {name}: {}",
                        indexed(bound, &lifetimes)
                    ));
                } else {
                    kept.push(bound.to_owned());
                }
            }
            kept.push("'static".to_owned());
            parameters.push(format!("{name}: {}", kept.join(" + ")));
        }
        if let Some(written) = &self.predicates {
            for predicate in top_split(written, ',') {
                let predicate = predicate.trim();
                if predicate.is_empty() || predicate.starts_with('\'') {
                    continue;
                }
                if !mentions(predicate, &lifetimes) {
                    predicates.push(predicate.to_owned());
                } else if let Some(rest) = predicate.strip_prefix("for<") {
                    predicates.push(format!("for<{INDEX}, {}", indexed(rest, &lifetimes)));
                } else {
                    predicates.push(format!("for<{INDEX}> {}", indexed(predicate, &lifetimes)));
                }
            }
        }
        // A token and a family hold only where the struct is sized: the
        // bound's binder keeps rustc from proving it where it is written,
        // so a struct that never is has tokens no call can make, as its
        // last field's offset is. It names the struct, never its last
        // field's type, which only a `cfg` may import.
        predicates.push(format!(
            "for<'__rawr_sized> {}: ::core::marker::Sized",
            renamed(&self.own, &lifetimes, "'__rawr_sized")
        ));
        let parameters = if parameters.is_empty() {
            String::new()
        } else {
            format!("<{}>", parameters.join(", "))
        };
        (parameters, predicates.join(", "))
    }

    /// Whether its family can be written: no bound of it binds an
    /// associated type to a type that names one of its lifetimes, as
    /// rangemap's `L: Iterator<Item = &'a T>` does, which no `for<'x>`
    /// bound may (E0582).
    ///
    /// Nor where a bound that names one of its lifetimes, which holds of a
    /// family at every `'x`, is the only one a field's type `C::State`
    /// projects through, as iced_widget's `Overlay<'a, 'b, C, ..>` where
    /// `C: Component<'a, ..>` holds `&'b RefCell<Internal<C::State, ..>>`:
    /// rustc can't pick that bound's `'x` (E0212). `fields` are its fields'
    /// types.
    pub(super) fn expressible(&self, fields: &[String]) -> bool {
        let lifetimes = self.lifetimes();
        let bounds = || self.declared.iter().chain(&self.predicates);
        if bounds().any(|written| written.contains('=') && mentions(written, &lifetimes)) {
            return false;
        }
        let bounded = bounds().any(|written| mentions(written, &lifetimes));
        let projects = fields.iter().any(|ty| {
            self.names
                .iter()
                .filter(|name| !name.starts_with('\''))
                .any(|name| projected(ty, name))
        });
        !(bounded && projects)
    }

    /// Whether the type parameter `name` may be unsized (`?Sized`), so no
    /// pointer family of rawr's, whose referent is sized, holds a pointer
    /// to it.
    fn maybe_unsized(&self, name: &str) -> bool {
        let bounded = |written: &str, name: &str| {
            let parts = top_split(written, ':');
            parts.len() > 1
                && parts[0].trim() == name
                && parts[1..].iter().any(|bounds| bounds.contains("?Sized"))
        };
        self.declared.iter().any(|declared| bounded(declared, name))
            || self.predicates.as_deref().is_some_and(|predicates| {
                top_split(predicates, ',')
                    .into_iter()
                    .any(|predicate| bounded(predicate, name))
            })
    }

    /// Whether `ty` names a type parameter that may be unsized, which may
    /// leave it unsized, as futures-util's `Mutex<T: ?Sized>` is: a
    /// pointer to it takes a family of its own.
    fn names_maybe_unsized(&self, ty: &str) -> bool {
        ty.split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| !word.is_empty() && self.names.contains(&word) && self.maybe_unsized(word))
    }

    /// Its type and const parameters' names, as its family's arguments.
    fn arguments(&self) -> String {
        let named = self
            .names
            .iter()
            .filter(|name| !name.starts_with('\''))
            .copied()
            .collect::<Vec<_>>();
        if named.is_empty() {
            String::new()
        } else {
            format!("<{}>", named.join(", "))
        }
    }

    /// The family of the struct, or of its field `field`: the name the
    /// child declares it under.
    fn family(&self, field: Option<&str>) -> String {
        match field {
            Some(field) => format!("__RawrFamily__{}__{field}", self.name),
            None => format!("__RawrFamily__{}", self.name),
        }
    }

    /// The declaration of the family `family` beside the struct, which
    /// gives `of` with each of the struct's lifetimes `'x`: a type over the
    /// struct's type and const parameters, each held as a pointer so none
    /// needs be sized, and its `Family` impl.
    fn declare(&self, written: &mut String, family: &str, of: &str, cfgs: &str, public: bool) {
        let lifetimes = self.lifetimes();
        let held = self
            .declared
            .iter()
            .filter(|declared| !declared.starts_with('\''))
            .map(|declared| {
                if declared.starts_with("const ") {
                    declared.clone()
                } else {
                    let name = top_split(declared, ':')
                        .first()
                        .map_or("", |name| name.trim())
                        .to_owned();
                    format!("{name}: ?::core::marker::Sized")
                }
            })
            .collect::<Vec<_>>();
        let types = self
            .names
            .iter()
            .zip(&self.declared)
            .filter(|(name, declared)| !name.starts_with('\'') && !declared.starts_with("const "))
            .map(|(name, _)| format!("*const {name}"))
            .collect::<Vec<_>>();
        let held = if held.is_empty() {
            String::new()
        } else {
            format!("<{}>", held.join(", "))
        };
        let (parameters, predicates) = self.generics();
        let clause = if predicates.is_empty() {
            String::new()
        } else {
            format!(" where {predicates}")
        };
        let arguments = self.arguments();
        let visibility = if public { "pub" } else { "pub(super)" };
        let _ = writeln!(
            written,
            "{cfgs}#[allow(non_camel_case_types)]\n{visibility} struct {family}{held}(::core::marker::PhantomData<fn() -> ({})>);",
            types.iter().map(|ty| format!("{ty},")).collect::<String>(),
        );
        let _ = writeln!(
            written,
            "{cfgs}impl{parameters} {CRATE}::Family for {family}{arguments}{clause} {{ type Of<{INDEX}> = {}; }}",
            indexed(of, &lifetimes),
        );
    }

    /// The struct's own family, declared once beside it, where it carries
    /// a lifetime.
    pub(super) fn families(&self, written: &mut String, own: &str) {
        if self.carries() {
            self.declare(written, &self.family(None), own, &self.cfgs, self.public);
        }
    }

    /// The token of the field `path`, spelled `spelled` in item names, of
    /// the type `ty`, under `cfgs` (the struct's and its own). The `last`
    /// field's holds only where its own type is sized too, which the field
    /// alone names, under its own `cfg`s.
    pub(super) fn token(
        &self,
        written: &mut String,
        own: &str,
        field: (&str, &str, &str),
        cfgs: &str,
        last: bool,
    ) {
        let (path, spelled, ty) = field;
        let lifetimes = self.lifetimes();
        let (parameters, mut predicates) = self.generics();
        if last {
            if !predicates.is_empty() {
                predicates.push_str(", ");
            }
            predicates.push_str(&format!(
                "for<'__rawr_sized> {}: ::core::marker::Sized",
                renamed(ty, &lifetimes, "'__rawr_sized")
            ));
        }
        let clause = if predicates.is_empty() {
            String::new()
        } else {
            format!(" where {predicates}")
        };
        let name = format!("\"{}.{spelled}\"", self.name);
        let token = crate::crate_source::token(self.name, spelled);
        // The token keyed by its families' `TypeId`s, whose signature names
        // no type, so code outside the crate holds a private-typed field's
        // frame by it (D1194.3).
        let _ = writeln!(
            written,
            "{cfgs}pub fn {}{parameters}() -> {CRATE}::Keyed{clause} {{ {token}{}().keyed() }}",
            crate::crate_source::keyed(self.name, spelled),
            turbofish(&self.arguments()),
        );
        if !self.carries() {
            let _ = writeln!(
                written,
                "{cfgs}pub const fn {token}{parameters}() -> {CRATE}::Field<{own}, {ty}>{clause} {{ {CRATE}::field!({own}, {path}, {name}) }}",
            );
            return;
        }
        let parent = format!("{}{}", self.family(None), self.arguments());
        // Each type no family of rawr's gives takes one declared beside
        // the struct's, named after the field.
        let mut declared = 0_usize;
        let mut declare = |of: &str| {
            let family = match declared {
                0 => self.family(Some(spelled)),
                more => format!("{}__{more}", self.family(Some(spelled))),
            };
            declared += 1;
            self.declare(written, &family, of, cfgs, false);
            format!("{family}{}", self.arguments())
        };
        let family = match self.family_of(ty, &lifetimes, &mut declare) {
            Some(family) => family,
            None => declare(ty),
        };
        let _ = writeln!(
            written,
            "{cfgs}pub const fn {token}{parameters}() -> {CRATE}::Member<{parent}, {family}>{clause} {{ {CRATE}::member!({parent}, {path}: ({family}), {name}) }}",
        );
    }

    /// The family whose type at `'x` is `ty` with each of `lifetimes` `'x`:
    /// rawr's own where it gives one, a pointer's of its referent's, and
    /// else the one `declare` declares beside the struct. `None` for a
    /// pointer to an unsized referent, which has no family of its own.
    fn family_of(
        &self,
        ty: &str,
        lifetimes: &[&str],
        declare: &mut dyn FnMut(&str) -> String,
    ) -> Option<String> {
        let ty = ty.trim();
        if !mentions(ty, lifetimes) {
            return Some(format!("{CRATE}::Fixed<{ty}>"));
        }
        let mut pointer = |kind: &str, target: &str| {
            if super::dynamically_sized(target) || self.names_maybe_unsized(target) {
                return None;
            }
            let target = self.family_of(target, lifetimes, declare)?;
            Some(format!("{CRATE}::{kind}<{target}>"))
        };
        if let Some(rest) = ty.strip_prefix('&') {
            let target = referent(rest, lifetimes)?;
            return match target.strip_prefix("mut ") {
                Some(target) => pointer("Mut", target),
                None => pointer("Ref", target),
            };
        }
        let boxed = [
            "Box<",
            "std::boxed::Box<",
            "::std::boxed::Box<",
            "alloc::boxed::Box<",
        ]
        .iter()
        .find_map(|prefix| ty.strip_prefix(prefix))
        .and_then(|rest| rest.strip_suffix('>'))
        .filter(|inner| top_split(inner, ',').len() == 1);
        if let Some(inner) = boxed {
            return pointer("Boxed", inner);
        }
        Some(declare(ty))
    }
}

/// Whether `ty` names an associated type of the parameter `name` by its
/// shorthand, `name::Item`.
fn projected(ty: &str, name: &str) -> bool {
    ty.match_indices(&format!("{name}::")).any(|(at, _)| {
        !ty[..at].chars().next_back().is_some_and(|character| {
            character.is_alphanumeric() || character == '_' || character == ':'
        })
    })
}

/// `arguments`, a list `<A, B>` or none, as a path's turbofish names them.
fn turbofish(arguments: &str) -> String {
    if arguments.is_empty() {
        String::new()
    } else {
        format!("::{arguments}")
    }
}

/// The referent's type of a reference whose text after its `&` is `rest`,
/// `'a mut T` or `'a T`, `mut` kept: `None` when its lifetime is none of
/// `lifetimes`.
fn referent<'t>(rest: &'t str, lifetimes: &[&str]) -> Option<&'t str> {
    let rest = rest.trim_start();
    let end = rest.find(char::is_whitespace)?;
    lifetimes
        .contains(&&rest[..end])
        .then(|| rest[end..].trim())
}

/// `written` split at each `separator` outside its brackets, a bound's
/// `->` aside.
fn top_split(written: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let bytes = written.as_bytes();
    for (at, character) in written.char_indices() {
        match character {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' if at > 0 && bytes[at - 1] == b'-' => {}
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if character == separator && depth == 0 => {
                // `::` is a path, never a bound's colon.
                if separator == ':'
                    && (bytes.get(at + 1) == Some(&b':') || (at > 0 && bytes[at - 1] == b':'))
                {
                    continue;
                }
                parts.push(&written[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&written[start..]);
    parts
}

/// Each lifetime in `written`, with its quote, and where it starts.
fn lifetimes_in(written: &str) -> impl Iterator<Item = (usize, &str)> {
    written.char_indices().filter_map(move |(at, character)| {
        if character != '\'' {
            return None;
        }
        let rest = &written[at + 1..];
        let end = rest
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(rest.len());
        (end > 0).then(|| (at, &written[at..=at + end]))
    })
}

/// Whether `written` names one of `lifetimes`.
fn mentions(written: &str, lifetimes: &[&str]) -> bool {
    lifetimes_in(written).any(|(_, lifetime)| lifetimes.contains(&lifetime))
}

/// `written` with each of `lifetimes` named `to`.
pub(super) fn renamed(written: &str, lifetimes: &[&str], to: &str) -> String {
    let mut renamed = String::with_capacity(written.len());
    let mut from = 0;
    for (at, lifetime) in lifetimes_in(written) {
        if lifetimes.contains(&lifetime) {
            renamed.push_str(&written[from..at]);
            renamed.push_str(to);
            from = at + lifetime.len();
        }
    }
    renamed.push_str(&written[from..]);
    renamed
}

/// `written` with each of `lifetimes` the family's index.
fn indexed(written: &str, lifetimes: &[&str]) -> String {
    renamed(written, lifetimes, INDEX)
}

#[cfg(test)]
mod tests {
    use super::{indexed, mentions, top_split};

    /// A lifetime is found where it is a whole name, and renamed alone.
    #[test]
    fn a_structs_lifetimes_are_its_familys_index() {
        let lifetimes = ["'a", "'b"];
        assert!(mentions("&'a mut Bus<M>", &lifetimes));
        assert!(!mentions("&'ab u8", &lifetimes));
        assert!(!mentions("&'static u8", &lifetimes));
        assert_eq!(
            indexed("&'a Holder<'b, 'static>", &lifetimes),
            "&'__rawr_x Holder<'__rawr_x, 'static>"
        );
        assert_eq!(
            top_split("T: Fn(u8) -> u8 + Iterator<Item = (u8, u8)>", ':'),
            ["T", " Fn(u8) -> u8 + Iterator<Item = (u8, u8)>"]
        );
        assert_eq!(top_split("a::b: C", ':'), ["a::b", " C"]);
    }
}
