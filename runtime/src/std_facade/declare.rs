//! The std facade's declarations, read from std's own in the std table
//! (D711 step 6).
//!
//! The facade states only its binds: the std item each callback runs
//! (`super::Bind`), and how rawr holds each std type it represents
//! ([`Held`]). The rest is std's. A bound item's signature is its
//! declaration: a type's inherent function, then a trait's that std
//! implements for the type, or a free function. A held type's capabilities
//! are the traits std implements for it that rawr runs. A bound variant is
//! its enum's, and a served module's type aliases are std's.
//!
//! It runs when the std table or a bind changes, and writes the steps a
//! new engine installs ([`Text`]); its test checks those steps are the
//! table's.

mod reader;
mod solve;
mod text;

use std::collections::BTreeSet;

use crate::capability;
use crate::host::type_ref::Type;
use crate::host::{self, facade};
use crate::std_facade::held::{self, Held};
use crate::std_facade::step;
use crate::std_table::{self, Written};

pub(super) use text::Text;

/// Where the declarations go: a facade's builder, or the text of
/// `std_facade::declared` that a new engine installs.
pub(super) trait Sink {
    fn module(&mut self, path: &str) -> Result<(), host::Error>;

    fn held(
        &mut self,
        value: &held::Value,
        capabilities: &[capability::Kind],
    ) -> Result<(), host::Error>;

    fn variants(
        &mut self,
        path: &str,
        variants: &[Variant],
        non_exhaustive: bool,
    ) -> Result<(), host::Error>;

    fn alias(&mut self, path: &str, target: &str) -> Result<(), host::Error>;

    fn type_alias(
        &mut self,
        path: &str,
        parameters: &[&'static str],
        target: Type,
    ) -> Result<(), host::Error>;

    fn item(
        &mut self,
        path: &str,
        kind: step::Kind,
        inputs: Vec<Type>,
        output: Type,
    ) -> Result<(), host::Error>;

    fn std_alias(&mut self, path: &str, std: &str) -> Result<(), host::Error>;
}

impl Sink for facade::Builder {
    fn module(&mut self, path: &str) -> Result<(), host::Error> {
        facade::Builder::module(self, path).map(drop)
    }

    fn held(
        &mut self,
        value: &held::Value,
        capabilities: &[capability::Kind],
    ) -> Result<(), host::Error> {
        (value.register)(
            self,
            held::Value::facade(value.std),
            value.parameters,
            capabilities,
        )
    }

    fn variants(
        &mut self,
        path: &str,
        variants: &[Variant],
        non_exhaustive: bool,
    ) -> Result<(), host::Error> {
        self.linked_variants(path, variants, non_exhaustive)
            .map(drop)
    }

    fn alias(&mut self, path: &str, target: &str) -> Result<(), host::Error> {
        facade::Builder::alias(self, path, target).map(drop)
    }

    fn type_alias(
        &mut self,
        path: &str,
        parameters: &[&'static str],
        target: Type,
    ) -> Result<(), host::Error> {
        facade::Builder::type_alias(
            self,
            path,
            parameters.iter().map(|name| (*name).into()).collect(),
            Box::default(),
            target,
        )
        .map(drop)
    }

    fn item(
        &mut self,
        path: &str,
        kind: step::Kind,
        inputs: Vec<Type>,
        output: Type,
    ) -> Result<(), host::Error> {
        step::item(self, path, kind, inputs, output)
    }

    fn std_alias(&mut self, path: &str, std: &str) -> Result<(), host::Error> {
        facade::Builder::std_alias(self, path, std).map(drop)
    }
}

/// Declare in `sink` the held types and the items at the facade paths
/// `bound` (each relative to the facade's root, as `path::PathBuf::join`).
pub(super) fn declare(
    sink: &mut impl Sink,
    held: &[Held],
    bound: &[String],
) -> Result<(), host::Error> {
    let reader = reader::Reader::new(held);
    let values = held
        .iter()
        .filter_map(|held| match held {
            Held::Value(value) => Some(*value),
            Held::Text(_) => None,
        })
        .collect::<Vec<_>>();
    let forms = values
        .iter()
        .flat_map(|value| value.forms())
        .map(held::Value::facade)
        .collect::<BTreeSet<_>>();
    // Each module above a held type or a bound item, outermost first:
    // `sync` and `sync::mpsc` of `sync::mpsc::TryRecvError`. A held type's
    // member is under its type's modules.
    let mut modules = BTreeSet::new();
    for path in forms
        .iter()
        .copied()
        .chain(bound.iter().map(String::as_str))
    {
        let mut owner = path.rsplit_once("::").map(|(owner, _)| owner);
        if forms.contains(owner.unwrap_or_default()) {
            owner = owner
                .and_then(|owner| owner.rsplit_once("::"))
                .map(|(owner, _)| owner);
        }
        let mut module = owner;
        while let Some(path) = module {
            modules.insert(path.to_owned());
            module = path.rsplit_once("::").map(|(parent, _)| parent);
        }
    }
    for module in &modules {
        sink.module(module.as_str())?;
    }
    for value in &values {
        let path = held::Value::facade(value.std);
        sink.held(value, &capabilities(value))?;
        if let Some((variants, non_exhaustive)) = variants(&reader, value) {
            sink.variants(path, &variants, non_exhaustive)?;
        }
        for form in value.forms().skip(1) {
            sink.alias(held::Value::facade(form), path)?;
        }
    }
    let mut declared = BTreeSet::new();
    for module in &modules {
        declared.extend(aliases(sink, &reader, module, &forms)?);
    }
    for path in bound {
        let (owner, name) = path.rsplit_once("::").unwrap_or(("", path));
        match values
            .iter()
            .find(|value| held::Value::facade(value.std) == owner)
        {
            Some(value) => member(sink, &reader, value, path, name)?,
            None => function(sink, &reader, path)?,
        }
    }
    declared.extend(bound.iter().cloned());
    declared.extend(
        values
            .iter()
            .flat_map(|value| value.forms())
            .map(|form| held::Value::facade(form).to_owned()),
    );
    for module in &modules {
        reexports(sink, module, &declared)?;
    }
    Ok(())
}

/// Re-export at `module` each of std's items there the facade doesn't
/// declare, which Rawr resolves by its std path: after `use std::time;`,
/// `time::Duration` is rawr's own as `std::time::Duration` is.
fn reexports(
    sink: &mut impl Sink,
    module: &str,
    declared: &BTreeSet<String>,
) -> Result<(), host::Error> {
    let mut named = BTreeSet::new();
    for path in std_table::children(&format!("std::{module}")) {
        let name = path.path.rsplit("::").next().unwrap_or(path.path);
        let facade = format!("{module}::{name}");
        if path.kind == "mod" || declared.contains(&facade) || !named.insert(facade.clone()) {
            continue;
        }
        sink.std_alias(&facade, path.path)?;
    }
    Ok(())
}

/// The capabilities of `value` that std implements and rawr runs. `Send`
/// and `'static` are rawr's facts about its own value.
fn capabilities(value: &held::Value) -> Vec<capability::Kind> {
    use capability::Kind;
    let own = solve::named(value.std);
    value
        .runs
        .iter()
        .copied()
        .filter(|kind| {
            let (trait_, with_self) = match kind {
                Kind::Default => ("core::default::Default", false),
                Kind::Debug => ("core::fmt::Debug", false),
                Kind::Clone => ("core::clone::Clone", false),
                Kind::Copy => ("core::marker::Copy", false),
                Kind::PartialEq => ("core::cmp::PartialEq", true),
                Kind::Eq => ("core::cmp::Eq", false),
                Kind::PartialOrd => ("core::cmp::PartialOrd", true),
                Kind::Ord => ("core::cmp::Ord", false),
                Kind::Hash => ("core::hash::Hash", false),
                Kind::Error => ("core::error::Error", false),
                Kind::Send | Kind::Static | Kind::Iterator => return true,
            };
            let arguments = if with_self {
                vec![own.clone()]
            } else {
                Vec::new()
            };
            solve::holds(trait_, &own, &arguments)
        })
        .collect()
}

/// A held enum's variant: its name and its tuple fields' types.
type Variant = (&'static str, Vec<Type>);

/// std's variants of the held enum `value` that stable Rust names, in
/// their declaration order, each with its tuple fields' types, and whether
/// a pattern covers the enum only with a wildcard: when std's enum is
/// `#[non_exhaustive]`, or has a variant stable Rust can't name, which
/// rustc's witnesses write as `_`. `None` for a type that is no enum, and
/// for an enum a variant of which has a field a pattern of rawr's can't
/// read from std's value: a named one, one of several, or one of a type
/// rawr doesn't represent.
fn variants(reader: &reader::Reader<'_>, value: &held::Value) -> Option<(Vec<Variant>, bool)> {
    let definition = solve::named_definition(value.std);
    let enumeration = std_table::item(definition).filter(|item| item.kind == "enum")?;
    let mut variants = std_table::members(definition)
        .filter(|member| member.kind == "variant")
        .map(|member| Some((member.variant_index()?, member)))
        .collect::<Option<Vec<_>>>()?;
    variants.sort_unstable_by_key(|(index, _)| *index);
    let reader = reader.with_parameters(value.parameters);
    let mut stable = Vec::new();
    for (_, variant) in &variants {
        if variant.stability != std_table::Stability::Stable {
            continue;
        }
        stable.push((variant.name(), variant_fields(&reader, variant)?));
    }
    let unnamed = stable.len() < variants.len();
    Some((stable, enumeration.non_exhaustive() || unnamed))
}

/// The types of std's `variant`'s fields a pattern of rawr's reads: none
/// of a unit variant, the one of a tuple variant of one field. `None` for
/// a variant of named fields or of several, and for a field of a type rawr
/// doesn't represent.
fn variant_fields(reader: &reader::Reader<'_>, variant: &std_table::Item) -> Option<Vec<Type>> {
    match tuple_fields(variant)?.as_slice() {
        [] => Some(Vec::new()),
        [field] => Some(vec![reader.host(&solve::read(field))?]),
        _ => None,
    }
}

/// The types of the tuple fields std's `variant` declares, as written:
/// `u64` of `Start(u64)`, none of a unit variant. `None` for a variant of
/// named fields.
fn tuple_fields(variant: &std_table::Item) -> Option<Vec<&'static str>> {
    let rest = variant.declaration().strip_prefix(variant.name())?;
    if rest.is_empty() {
        return Some(Vec::new());
    }
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    // Split at each comma outside the field types' own brackets.
    let mut fields = Vec::new();
    let (mut depth, mut start) = (0_usize, 0);
    for (at, character) in inner.char_indices() {
        match character {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                fields.push(inner[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    fields.push(inner[start..].trim());
    Some(fields)
}

/// std's stable type aliases in `module` whose types rawr represents, as
/// `io::Result<T>`, but for those a held type is, at the facade paths
/// `held`: `sync::atomic::AtomicUsize`.
fn aliases(
    sink: &mut impl Sink,
    reader: &reader::Reader<'_>,
    module: &str,
    held: &BTreeSet<&str>,
) -> Result<Vec<String>, host::Error> {
    let mut declared = Vec::new();
    for path in std_table::children(&format!("std::{module}")) {
        if path.kind != "type"
            || path.stability != std_table::Stability::Stable
            || held.contains(held::Value::facade(path.path))
        {
            continue;
        }
        let Some(item) = std_table::item(path.definition) else {
            continue;
        };
        let parameters = item
            .generics()
            .filter(|parameter| parameter.kind == std_table::ParameterKind::Type)
            .map(|parameter| parameter.name)
            .collect::<Vec<_>>();
        let Some(target) = reader
            .with_parameters(&parameters)
            .host(&solve::read(item.declaration()))
        else {
            continue;
        };
        let name = path.path.rsplit("::").next().unwrap_or(path.path);
        declared.push(format!("{module}::{name}"));
        sink.type_alias(&format!("{module}::{name}"), &parameters, target)?;
    }
    Ok(declared)
}

/// Declare std's constant `item` at `path`, of the type its declaration
/// writes, as `kind`. A constant of a type rawr doesn't represent is left
/// out, as such a function is.
fn constant(
    sink: &mut impl Sink,
    reader: &reader::Reader<'_>,
    item: &std_table::Item,
    path: &str,
    kind: step::Kind,
) -> Result<(), host::Error> {
    let Some(ty) = item
        .constant_type()
        .and_then(|ty| reader.host(&solve::read(ty)))
    else {
        return Ok(());
    };
    sink.item(path, kind, Vec::new(), ty)
}

/// Declare the member `name` of a held type at `path`: a variant of its
/// enum, or each form of the functions its types declare.
fn member(
    sink: &mut impl Sink,
    reader: &reader::Reader<'_>,
    value: &held::Value,
    path: &str,
    name: &str,
) -> Result<(), host::Error> {
    let own = Type::registered(held::Value::facade(value.std))?;
    let item = std_table::item(&format!("{}::{name}", solve::named_definition(value.std)));
    match item {
        // A unit variant is a value of its enum. A tuple variant is its
        // constructor, beside the shared reader of the same name that gives
        // its field when the value is that variant, which a pattern reads.
        Some(item) if item.kind == "variant" => {
            let Some(fields) = variant_fields(&reader.with_parameters(value.parameters), &item)
            else {
                return Ok(());
            };
            let [field] = fields.as_slice() else {
                return sink.item(path, step::Kind::AssociatedValue, Vec::new(), own);
            };
            let read = Type::option(field.clone());
            sink.item(path, step::Kind::AssociatedFunction, fields, own)?;
            return sink.item(
                path,
                step::Kind::Method(crate::receiver::Mode::Shared),
                Vec::new(),
                read,
            );
        }
        Some(item) if item.kind == "assoc-const" => {
            return constant(sink, reader, &item, path, step::Kind::AssociatedValue);
        }
        // A public field is read by the shared reader of its name, which
        // a program writes `value.field`.
        Some(item) if item.kind == "field" => {
            let Some(ty) = item.field_type().and_then(|ty| {
                reader
                    .with_parameters(value.parameters)
                    .host(&solve::read(ty))
            }) else {
                return Ok(());
            };
            return sink.item(
                path,
                step::Kind::Method(crate::receiver::Mode::Shared),
                Vec::new(),
                ty,
            );
        }
        _ => {}
    }
    let mut forms = Vec::<reader::Form>::new();
    for (declaration, scoped) in declarations(reader, value, name) {
        for form in scoped.forms(declaration) {
            let repeated = forms.iter().any(|known| {
                known.receiver.is_some() == form.receiver.is_some()
                    && known.signature.same_inputs(&form.signature).unwrap_or(true)
            });
            if !repeated {
                forms.push(form);
            }
        }
    }
    for form in forms {
        let kind = form
            .receiver
            .map_or(step::Kind::AssociatedFunction, step::Kind::Method);
        sink.item(
            path,
            kind,
            form.signature.parameters().to_vec(),
            form.signature.output().clone(),
        )?;
    }
    Ok(())
}

/// Each declaration of `name` the types `value` stands for have, with the
/// reader of its scope, in the order rustc's method probe finds them: a
/// type's inherent function, of each impl whose self type the type is,
/// then each trait impl's.
fn declarations<'a>(
    reader: &reader::Reader<'a>,
    value: &held::Value,
    name: &str,
) -> Vec<(&'static str, reader::Reader<'a>)> {
    let functions = std_table::trait_functions(name);
    let reader = reader.with_parameters(value.parameters);
    let mut found = Vec::new();
    for form in value.forms() {
        let own = own(form, value);
        let inherent = std_table::items(&format!("{}::{name}", solve::named_definition(form)))
            .filter(|item| item.kind == "assoc-fn")
            .map(|item| (item, item.impl_self().map(solve::read)))
            .filter(|(_, this)| {
                this.as_ref()
                    .is_none_or(|this| solve::instance(&own, this, value.parameters))
            });
        for (item, this) in inherent {
            found.push((
                item.declaration(),
                reader.scoped(
                    vec![("Self", this.unwrap_or_else(|| own.clone()))],
                    Vec::new(),
                ),
            ));
        }
        for function in functions {
            let trait_ = &function.definition[..function.definition.len() - name.len() - 2];
            let parameters = std_table::item(trait_)
                .map(|item| {
                    item.generics()
                        .filter(|parameter| parameter.kind == std_table::ParameterKind::Type)
                        .map(|parameter| parameter.name)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for implementation in solve::impls(trait_, Some(&own)) {
                for binding in solve::instances(&implementation, &own, value.parameters) {
                    let arguments = implementation.arguments();
                    let mut names = vec![("Self", own.clone())];
                    for (index, parameter) in parameters.iter().enumerate() {
                        let argument = arguments.get(index).map_or_else(
                            || own.clone(),
                            |text| solve::substitute(&solve::read(text), &binding),
                        );
                        names.push((*parameter, argument));
                    }
                    let associated = implementation
                        .associated_types()
                        .map(|(bound, ty)| (bound, solve::substitute(&solve::read(ty), &binding)))
                        .collect::<Vec<(&'static str, Written)>>();
                    found.push((function.declaration(), reader.scoped(names, associated)));
                }
            }
        }
    }
    found
}

/// The type `form` of `value` is, at the held type's own parameters:
/// `std::io::Cursor<T>`, or `std::sync::atomic::Atomic<usize>` of
/// `AtomicUsize`.
fn own(form: &'static str, value: &held::Value) -> Written {
    match solve::named(form) {
        Written::Path { path, bindings, .. } if !value.parameters.is_empty() => Written::Path {
            path,
            arguments: value
                .parameters
                .iter()
                .map(|parameter| solve::read(parameter))
                .collect(),
            bindings,
        },
        own => own,
    }
}

/// Declare the free function or constant at `path`, std's `std::{path}`.
fn function(
    sink: &mut impl Sink,
    reader: &reader::Reader<'_>,
    path: &str,
) -> Result<(), host::Error> {
    let Some(found) = std_table::path(&format!("std::{path}"), std_table::Namespace::Value) else {
        return Ok(());
    };
    let Some(item) = std_table::item(found.definition) else {
        return Ok(());
    };
    if item.kind == "const" {
        return constant(sink, reader, &item, path, step::Kind::Value);
    }
    for form in reader.forms(item.declaration()) {
        sink.item(
            path,
            step::Kind::Function,
            form.signature.parameters().to_vec(),
            form.signature.output().clone(),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::capability::Kind;
    use crate::host::type_ref::Shape;
    use crate::receiver::Mode;

    fn forms(path: &str) -> Vec<crate::host::item::Definition> {
        crate::std_facade::definition()
            .overloads(&format!("rawr_std::{path}"))
            .map(<[_]>::to_vec)
            .unwrap_or_default()
    }

    #[test]
    fn std_facade_declarations_are_stds() {
        // `fs::read<P: AsRef<Path>>`: a `String`, an `OsString`, a
        // `PathBuf` and the pinned nightly's `!`, each by value or
        // borrowed.
        assert_eq!(forms("fs::read").len(), 8);
        // `PathBuf::new()`, and `Path::new<S: AsRef<OsStr> + ?Sized>(s:
        // &S)` of the `Path` a `PathBuf` stands for, `!` among its `S`.
        assert_eq!(forms("path::PathBuf::new").len(), 5);
        // `Stdin::read_line(&self, buf: &mut String)`.
        let read_line = forms("io::Stdin::read_line");
        assert_eq!(read_line.len(), 1);
        assert_eq!(read_line[0].receiver(), Some(Mode::Shared));
        assert!(matches!(
            read_line[0].signature().parameters()[0].shape(),
            Shape::Reference { mutable: true, .. }
        ));
        // `Write::flush(&mut self)` of `impl Write for Stdout`.
        assert_eq!(
            forms("io::Stdout::flush")[0].receiver(),
            Some(Mode::Mutable)
        );
        // `ToString::to_string` of `impl<T: Display> ToString for T`.
        assert_eq!(forms("io::Error::to_string").len(), 1);
    }

    #[test]
    fn std_facade_capabilities_are_the_traits_std_implements() {
        let definition = crate::std_facade::definition();
        let capabilities = |path: &str| {
            definition
                .types()
                .find(|ty| ty.path() == format!("rawr_std::{path}"))
                .map(|ty| ty.capabilities())
                .expect("a held type")
        };
        let path = capabilities("path::PathBuf");
        assert!(path.contains(Kind::Clone) && path.contains(Kind::PartialEq));
        // std's `Stdin` is no `Clone`, though rawr's value could be.
        let stdin = capabilities("io::Stdin");
        assert!(stdin.contains(Kind::Debug) && !stdin.contains(Kind::Clone));
        assert!(!capabilities("io::Error").contains(Kind::Clone));
    }

    #[test]
    fn std_facade_held_enums_have_stds_variants() {
        use crate::host::type_def::Shape as Form;
        use crate::host::type_ref::{Builtin, Type};
        let definition = crate::std_facade::definition();
        let shape = |path: &str| {
            definition
                .types()
                .find(|ty| ty.path() == format!("rawr_std::{path}"))
                .map(|ty| ty.shape().clone())
                .expect("a held type")
        };
        let variants = |path: &str| match shape(path) {
            Form::Enum {
                variants,
                non_exhaustive,
            } => (
                variants
                    .iter()
                    .map(|variant| variant.name().to_owned())
                    .collect::<Vec<_>>(),
                non_exhaustive,
            ),
            other => panic!("`{path}` is no enum: {other:?}"),
        };
        // In std's declaration order.
        assert_eq!(
            variants("fmt::Alignment"),
            (vec!["Left".into(), "Right".into(), "Center".into()], false)
        );
        assert_eq!(
            variants("sync::mpsc::TryRecvError"),
            (vec!["Empty".into(), "Disconnected".into()], false)
        );
        // `#[non_exhaustive]`, and `NotAPowerOfTwo` is unstable.
        assert_eq!(variants("num::IntErrorKind").0.len(), 5);
        assert!(variants("num::IntErrorKind").1 && variants("io::ErrorKind").1);
        // `SeekFrom`'s tuple variants, each of one field, which its
        // variant's reader gives a pattern (#2370).
        let Form::Enum { variants, .. } = shape("io::SeekFrom") else {
            panic!("`io::SeekFrom` is an enum");
        };
        let fields = variants
            .iter()
            .map(|variant| {
                let field = variant.fields().iter().map(|field| field.ty().clone());
                (variant.name().to_owned(), field.collect::<Vec<_>>())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            fields,
            [
                ("Start".to_owned(), vec![Type::builtin(Builtin::U64)]),
                ("End".to_owned(), vec![Type::builtin(Builtin::I64)]),
                ("Current".to_owned(), vec![Type::builtin(Builtin::I64)]),
            ]
        );
        let reader = forms("io::SeekFrom::End");
        assert!(reader
            .iter()
            .any(|form| form.receiver() == Some(Mode::Shared)));
        // Each variant is bound, so a program names each one it misses.
        for ty in definition.types() {
            if let Form::Enum { variants, .. } = ty.shape() {
                for variant in variants {
                    let path = format!("{}::{}", ty.path(), variant.name());
                    assert!(definition.overloads(&path).is_some(), "`{path}` is bound");
                }
            }
        }
    }
}
