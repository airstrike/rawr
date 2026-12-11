//! Trait objects of a crate's traits where an item takes or gives one
//! (D872), as tracing-core's `Identifier(&'static dyn Callsite)` holds one.
//!
//! Native code makes every object. A program's value coerced to one
//! crosses as a `Coerced` value, tagged with the type it was coerced from
//! (`object::tag`); the adapter finds that type among the facade's impls of
//! the trait and coerces the value of it, as rustc coerces it. An object
//! native code gave crosses as itself, in its slot.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::{concrete_type, render_from_dynamic, request, TYPE_PATHS};
use rawr_identity::object::Pointer;
use rawr_import_vocabulary::classify::representability::convert;
use rawr_import_vocabulary::classify::representability::object::{
    Method, Object, Supertrait, ARGUMENTS, CALLABLE, PROGRAM,
};
use rawr_import_vocabulary::surface::instance::ImplReceiver;

/// A type the facade implements a trait for that the adapter coerces a
/// program's value of to the trait's object.
struct Implementor {
    /// The tag a value coerced from it crosses with.
    tag: String,
    /// What a program's value of it is.
    kind: Kind,
}

enum Kind {
    /// A number, `bool` or `char`: Rawr's own value, made into the Rust
    /// value of this type.
    Primitive(convert::Builtin),
    /// A crate type with no parameters, by its Rust path: a native value.
    Native(String),
    /// core's `fmt::Arguments<'_>`: the text of the program's
    /// `format_args!`, which native code formats where the call runs, in a
    /// `let` of its own, as rustc makes one (#1561).
    Arguments,
}

thread_local! {
    /// Each trait's implementors, by the trait's identity, for one
    /// generation.
    static IMPLEMENTORS: RefCell<BTreeMap<[u8; 32], Vec<Implementor>>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Read each implementor of each trait the facade's impls are of, once
/// `TYPE_PATHS` names the facade's types, and each trait's vtable its
/// header holds (`Outputs::object`).
pub(super) fn install(facade: Option<&rawr_import_model::surface::facade::Plan>) {
    VTABLES.with_borrow_mut(|vtables| {
        vtables.clear();
        let headers = facade
            .into_iter()
            .flat_map(rawr_import_model::surface::facade::Plan::facades)
            .flat_map(rawr_import_model::surface::facade::Facade::trait_headers);
        for header in headers {
            if let Some(outputs) = header
                .outputs()
                .filter(|outputs| outputs.object().is_some())
            {
                vtables
                    .entry(*header.identity())
                    .or_insert_with(|| outputs.clone());
            }
        }
    });
    IMPLEMENTORS.with_borrow_mut(|implementors| {
        implementors.clear();
        let headers = facade
            .into_iter()
            .flat_map(rawr_import_model::surface::facade::Plan::facades)
            .flat_map(rawr_import_model::surface::facade::Facade::impls)
            .filter(|header| header.parameters().len() == 0 && header.arguments().is_empty());
        for header in headers {
            let Some(implementor) = implementor(header.self_type()) else {
                continue;
            };
            let found = implementors.entry(*header.trait_identity()).or_default();
            if !found.iter().any(|known| known.tag == implementor.tag) {
                found.push(implementor);
            }
        }
    });
}

pub(super) fn clear() {
    IMPLEMENTORS.with_borrow_mut(BTreeMap::clear);
    VTABLES.with_borrow_mut(BTreeMap::clear);
    STAND_INS.with_borrow_mut(BTreeMap::clear);
}

/// The runner's one stand-in for a trait at its arguments (#2698): a
/// struct holding a program's value of any type, whose impl of the trait
/// calls the value's impl through `crossing::Object`.
struct StandIn {
    name: String,
    /// Its declaration and impl.
    text: String,
}

thread_local! {
    /// The vtable of each trait whose header has one, by the trait's
    /// identity, for one generation.
    static VTABLES: RefCell<BTreeMap<[u8; 32], rawr_import_vocabulary::classify::representability::signature::Outputs>> =
        const { RefCell::new(BTreeMap::new()) };
    /// Each stand-in an arm made, by its object's type behind a `Box`, or
    /// `None` where its trait's impl can't be written, for one generation.
    static STAND_INS: RefCell<BTreeMap<String, Option<StandIn>>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Whether `implementor`'s value is one `object` coerces: a native type's
/// impl gives no associated type the runner reads, so it is none of an
/// object that binds one, as `dyn Stream<Item = Action<M>>` takes no
/// `rawr_hot::Generations`, whose `Item` is `u64` (E0271).
fn bound(object: &Object, implementor: &Implementor) -> bool {
    object.bindings().is_empty() || !matches!(implementor.kind, Kind::Native(_))
}

/// The name of the stand-in a program's value of any type crosses as
/// where native code takes `object`, written once per object type:
/// `None` when the trait's vtable has a method the runner can't write
/// (`Object::methods`).
fn stand_in(object: &Object) -> Result<Option<String>, request::Error> {
    let Some((methods, supertraits)) = vtable(object) else {
        return Ok(None);
    };
    let Some(dynamic) = object_type(&object.behind(Pointer::Boxed)) else {
        return Ok(None);
    };
    if let Some(known) = STAND_INS.with_borrow(|stand_ins| {
        stand_ins
            .get(&dynamic)
            .map(|known| known.as_ref().map(|stand_in| stand_in.name.clone()))
    }) {
        return Ok(known);
    }
    // Named by its object's type, so another object type leaves its name
    // as it was (`super::content_name`).
    let name = format!("__RawrObject{}", super::content_name(dynamic.as_bytes()));
    let made = render_stand_in(object, (&methods, &supertraits), &name)?.map(|text| StandIn {
        name: name.clone(),
        text,
    });
    let named = made.as_ref().map(|_| name);
    STAND_INS.with_borrow_mut(|stand_ins| stand_ins.insert(dynamic, made));
    Ok(named)
}

/// The methods of `object`'s trait's vtable at the object's arguments,
/// each parameter it leaves out at its default, and its supertraits'.
fn vtable(object: &Object) -> Option<(Vec<Method>, Vec<Supertrait>)> {
    VTABLES.with_borrow(|vtables| {
        let outputs = vtables.get(object.principal().as_bytes())?;
        let given = |index: u32| {
            let index = usize::try_from(index).ok()?;
            object
                .arguments()
                .get(index)
                .cloned()
                .or_else(|| outputs.defaults().get(index).cloned().flatten())
        };
        let methods = outputs
            .object()?
            .iter()
            .map(|method| method.with_parameters(&given))
            .collect::<Option<_>>()?;
        Some((methods, outputs.supertraits().to_vec()))
    })
}

/// One trait the stand-in implements: its path at its arguments, its
/// methods, and the key of each method's member before its name.
struct Implemented<'a> {
    path: String,
    methods: &'a [Method],
    position: Option<usize>,
}

/// The declaration and impls of the stand-in `name` for `object`'s trait
/// and each of its supertraits, each method calling the program's impl's
/// (`Callee::Object`). `None` where a method's inputs or output can't
/// cross, or a supertrait has no path.
fn render_stand_in(
    object: &Object,
    (methods, supertraits): (&[Method], &[Supertrait]),
    name: &str,
) -> Result<Option<String>, request::Error> {
    let Some(principal) = trait_type(object) else {
        return Ok(None);
    };
    let dynamic = object_type(object).ok_or_else(|| request::drift("a trait object's type"))?;
    let traits = std::iter::once(Implemented {
        path: principal,
        methods,
        position: None,
    })
    .chain(
        supertraits
            .iter()
            .enumerate()
            .map(|(position, supertrait)| Implemented {
                path: TYPE_PATHS
                    .with_borrow(|paths| paths.get(supertrait.identity()).cloned())
                    .unwrap_or_else(|| supertrait.path().to_owned()),
                methods: supertrait.methods(),
                position: Some(position),
            }),
    )
    .collect::<Vec<_>>();
    // A provided method the program's impl doesn't write runs the trait's
    // body, over a second handle to the value whose impl writes only the
    // required methods. One whose output borrows its `&mut self` receiver
    // borrows that handle, which the value keeps for as long (#2698). One
    // whose output borrows a `&self` receiver can't come back from that
    // handle, and calls the impl's alone. One that takes `self` runs over
    // the moved stand-in (`Owned`).
    let defaulted = |method: &Method| {
        method.provided()
            && !moved(method)
            && (!super::carries_lifetime(method.output())
                || method.receiver() == ImplReceiver::Mutable)
    };
    let names = Names {
        stand_in: name,
        defaults: format!("{name}Defaults"),
        owned: format!("{name}Owned"),
    };
    let mut impls = String::new();
    let mut required_impls = String::new();
    let mut owned_impls = String::new();
    for implemented in &traits {
        let Some(Rendered {
            body,
            required,
            forwarded,
        }) = render_stand_in_methods(implemented, &names, defaulted)?
        else {
            return Ok(None);
        };
        let Names {
            defaults, owned, ..
        } = &names;
        let path = &implemented.path;
        write!(
            impls,
            "
#[allow(unused_mut, unused_variables, clippy::all)]
impl {path} for {name} {{
{body}}}
"
        )
        .map_err(request::unwritable)?;
        write!(
            required_impls,
            "
#[allow(unused_mut, unused_variables, clippy::all)]
impl {path} for {defaults} {{
{required}}}
"
        )
        .map_err(request::unwritable)?;
        write!(
            owned_impls,
            "
#[allow(unused_mut, unused_variables, clippy::all)]
impl {path} for {owned} {{
{forwarded}}}
"
        )
        .map_err(request::unwritable)?;
    }
    let Names {
        defaults, owned, ..
    } = &names;
    let mut text = format!(
        "/// The runner's one stand-in for `{dynamic}`: a program's value of any type, \
         whose impl each method calls (#2698).
pub struct {name}(pub __rawr_runtime::crossing::Object);
{impls}"
    );
    if traits
        .iter()
        .any(|implemented| implemented.methods.iter().any(defaulted))
    {
        write!(
            text,
            "
/// The value of a [`{name}`] where a provided method its impl doesn't
/// write runs the trait's body, which calls the impl's required methods.
pub struct {defaults}(pub __rawr_runtime::crossing::Object);
{required_impls}"
        )
        .map_err(request::unwritable)?;
    }
    if traits
        .iter()
        .any(|implemented| implemented.methods.iter().any(moved))
    {
        write!(
            text,
            "
/// A [`{name}`] moved into a provided method that takes `self`, which its
/// impl doesn't write: the trait's body runs over it, and each other
/// method is the stand-in's, so what the body makes of it, as iced's
/// `Element::new(self)`, still calls the impl's methods.
pub struct {owned}(pub {name});
{owned_impls}"
        )
        .map_err(request::unwritable)?;
    }
    Ok(Some(text))
}

/// Whether `method` is a provided one that takes `self`, as iced's
/// `Widget::_boxed<'a>(self)`. Where the program's impl doesn't write it,
/// the trait's body runs over the stand-in moved into its `Owned` value,
/// whose impl writes every other method as the stand-in's. Over the
/// defaults' value instead, what the body makes, as iced's
/// `Element::new(self)`, would run the trait's bodies of the methods the
/// impl does write, as iced's `Container::diff`, and lose its children
/// (#2698).
fn moved(method: &Method) -> bool {
    method.provided() && method.receiver() == ImplReceiver::Owned
}

/// The stand-in's name, and those of its defaults' value and its moved
/// value (`moved`).
struct Names<'a> {
    stand_in: &'a str,
    defaults: String,
    owned: String,
}

/// The methods of the impls of one trait for the stand-in, its defaults'
/// value and its moved value.
struct Rendered {
    /// The stand-in's: each calls the program's impl's.
    body: String,
    /// The defaults' value's: only the required ones.
    required: String,
    /// The moved value's: each but a [`moved`] one, as the stand-in's.
    forwarded: String,
}

/// The methods of the stand-in's impl of `implemented`, and those of the
/// impls of its defaults' and moved values. `None` where a method's inputs
/// or output can't cross.
fn render_stand_in_methods(
    implemented: &Implemented<'_>,
    names: &Names<'_>,
    defaulted: impl Fn(&Method) -> bool,
) -> Result<Option<Rendered>, request::Error> {
    let Names {
        stand_in,
        defaults,
        owned,
    } = names;
    let path = &implemented.path;
    let mut rendered_methods = Rendered {
        body: String::new(),
        required: String::new(),
        forwarded: String::new(),
    };
    let Rendered {
        body,
        required,
        forwarded,
    } = &mut rendered_methods;
    for method in implemented.methods {
        let key = implemented.position.map_or_else(
            || method.name().to_owned(),
            |position| Supertrait::key(position, method.name()),
        );
        let function = rawr_import_vocabulary::surface::instance::ScriptImplFunction::new(
            method.name().into(),
            Box::default(),
            method.receiver(),
            method.inputs().into(),
            method.output().clone(),
        )
        .with_kept(method.kept().into());
        let rendered = match request::trial(|| {
            super::render_impl_function(&function, super::Callee::Object(&key), &[], None, None)
        }) {
            Ok(rendered) => rendered,
            Err(request::Error::Unwritten(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let rendered = with_generics(&rendered, method)?;
        if !method.provided() {
            required.push_str(&rendered);
        }
        let Some((header, rest)) = rendered.split_once("{\n") else {
            return Err(request::drift("a stand-in's method"));
        };
        let inputs = |receiver: Option<&str>| {
            receiver
                .map(str::to_owned)
                .into_iter()
                .chain((0..method.inputs().len()).map(|position| format!("input_{position}")))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let name = method.name();
        if moved(method) {
            write!(
                body,
                "{header}{{\n        if !self.0.writes({key:?}) {{\n            return <{owned} as {path}>::{name}({});\n        }}\n{rest}",
                inputs(Some(&format!("{owned}(self)"))),
            )
            .map_err(request::unwritable)?;
            continue;
        }
        let receiver = match method.receiver() {
            ImplReceiver::Mutable => Some("&mut self.0"),
            ImplReceiver::Owned => Some("self.0"),
            ImplReceiver::Shared => Some("&self.0"),
            ImplReceiver::None => None,
        };
        write!(
            forwarded,
            "{header}{{\n        <{stand_in} as {path}>::{name}({})\n    }}\n",
            inputs(receiver),
        )
        .map_err(request::unwritable)?;
        if !defaulted(method) {
            body.push_str(&rendered);
            continue;
        }
        // An output that borrows the receiver borrows the defaults' value,
        // which the value keeps for as long (`Object::defaulted`).
        let borrows =
            super::carries_lifetime(method.output()) && method.receiver() == ImplReceiver::Mutable;
        let receiver = match method.receiver() {
            ImplReceiver::Mutable if borrows => "defaults",
            ImplReceiver::Mutable => "&mut defaults",
            ImplReceiver::Owned => "defaults",
            ImplReceiver::Shared | ImplReceiver::None => "&defaults",
        };
        let made = if borrows {
            format!("let shared = {defaults}(self.0.share());\n            let defaults = self.0.defaulted(shared);")
        } else {
            format!("let mut defaults = {defaults}(self.0.share());")
        };
        write!(
            body,
            "{header}{{\n        if !self.0.writes({key:?}) {{\n            {made}\n            return <{defaults} as {path}>::{name}({});\n        }}\n{rest}",
            inputs(Some(receiver)),
        )
        .map_err(request::unwritable)?;
    }
    Ok(Some(rendered_methods))
}

/// `rendered`, a stand-in's method, declaring the trait method's own
/// early-bound lifetimes and writing its `where` clauses as the trait does
/// (`Method::clauses`), as iced's `Widget::_boxed<'a>(self) where Self:
/// Sized + 'a` is: without them rustc says E0195.
fn with_generics(rendered: &str, method: &Method) -> Result<String, request::Error> {
    use rawr_import_vocabulary::classify::representability::object::Clause;
    if method.lifetimes().is_empty() && method.clauses().is_empty() {
        return Ok(rendered.to_owned());
    }
    let (header, rest) = rendered
        .split_once(" {\n")
        .ok_or_else(|| request::drift("a stand-in's method header"))?;
    let named = format!("fn {}", method.name());
    let at = header
        .find(&named)
        .map(|at| at + named.len())
        .ok_or_else(|| request::drift("a stand-in's method name"))?;
    let lifetimes = method
        .lifetimes()
        .iter()
        .map(|name| format!("'{name}"))
        .collect::<Vec<_>>()
        .join(", ");
    let (head, tail) = header.split_at(at);
    let header = match tail.strip_prefix('<') {
        Some(tail) if !lifetimes.is_empty() => format!("{head}<{lifetimes}, {tail}"),
        Some(_) | None if lifetimes.is_empty() => header.to_owned(),
        _ => format!("{head}<{lifetimes}>{tail}"),
    };
    let clauses = method
        .clauses()
        .iter()
        .map(|clause| match clause {
            Clause::SelfSized => "Self: Sized".to_owned(),
            Clause::SelfOutlives(lifetime) => format!("Self: '{lifetime}"),
            Clause::Outlives { longer, shorter } => format!("'{longer}: '{shorter}"),
        })
        .collect::<Vec<_>>();
    let clauses = if clauses.is_empty() {
        String::new()
    } else {
        format!(" where {}", clauses.join(", "))
    };
    Ok(format!("{header}{clauses} {{\n{rest}"))
}

/// Each stand-in an arm made, declared with its impl.
pub(super) fn render_stand_ins(output: &mut Vec<u8>) {
    STAND_INS.with_borrow(|stand_ins| {
        for stand_in in stand_ins.values().flatten() {
            output.extend_from_slice(stand_in.text.as_bytes());
        }
    });
}

/// `Trait<..>`, the trait `object` is of at its arguments, as an impl's
/// header names it.
fn trait_type(object: &Object) -> Option<String> {
    let mut text =
        TYPE_PATHS.with_borrow(|paths| paths.get(object.principal().as_bytes()).cloned())?;
    if !object.arguments().is_empty() {
        let arguments = object
            .arguments()
            .iter()
            .map(concrete_type)
            .collect::<Option<Vec<_>>>()?;
        write!(text, "<{}>", arguments.join(", ")).ok()?;
    }
    Some(text)
}

/// The arm of the stand-in for `object`, of the Rust type `rust`, made of
/// the program's value `inner` behind the owning pointer, or `None` when
/// the trait has no stand-in or the pointer owns nothing.
fn program_arm(object: &Object, rust: &str) -> Result<Option<String>, request::Error> {
    // A pin of a program's value waits for a program that makes one
    // (D1142.6).
    if !object.pointer().owns() || object.pointer() == Pointer::Pinned {
        return Ok(None);
    }
    let Some(name) = stand_in(object)? else {
        return Ok(None);
    };
    let owner = owner(object.pointer());
    Ok(Some(format!(
        "Ok::<{rust}, Error>({owner}({name}(__rawr_runtime::crossing::Object::new(inner))))"
    )))
}

/// The implementor an impl's self type is, when the adapter coerces a
/// program's value of it.
fn implementor(ty: &rawr_import_model::surface::facade::Type) -> Option<Implementor> {
    use rawr_import_model::surface::facade::Type;
    let builtin = match ty {
        Type::Bool => Some(convert::Builtin::Bool),
        Type::Char => Some(convert::Builtin::Char),
        Type::F64 => Some(convert::Builtin::F64),
        Type::I64 => Some(convert::Builtin::I64),
        Type::Primitive(name) => convert::Builtin::primitive(name),
        _ => None,
    };
    if let Some(builtin) = builtin {
        let converted = convert::Type::Builtin(builtin);
        return Some(Implementor {
            tag: rawr_import_vocabulary::classify::representability::object::tag(&converted)?,
            kind: Kind::Primitive(builtin),
        });
    }
    if matches!(ty, Type::Arguments) {
        return Some(Implementor {
            tag: ARGUMENTS.to_owned(),
            kind: Kind::Arguments,
        });
    }
    let Type::Nominal {
        identity,
        arguments,
    } = ty
    else {
        return None;
    };
    if !arguments.is_empty() {
        return None;
    }
    let path = TYPE_PATHS.with_borrow(|paths| paths.get(identity).cloned())?;
    let converted = convert::Type::Nominal {
        definition: rawr_identity::Definition::authenticated(*identity),
        arguments: Box::default(),
    };
    Some(Implementor {
        tag: rawr_import_vocabulary::classify::representability::object::tag(&converted)?,
        kind: Kind::Native(path),
    })
}

/// `(dyn Trait<..> + auto)`, as the object names its trait where a type
/// path names it, as `<(dyn Shape) as Shape>::area` does.
pub(super) fn dyn_type(object: &Object) -> Option<String> {
    object_type(object).map(|dynamic| format!("({dynamic})"))
}

/// Whether `ty` is a crate's `Box<dyn Any>`, which crosses as rawr's own
/// `dyn Any` (`std_value::any`, #2761).
pub(super) fn is_any(ty: &convert::Type) -> bool {
    matches!(ty, convert::Type::Object(object) if boxed_any(object))
}

/// Whether `object` is a `Box<dyn Any>` ([`is_any`]).
fn boxed_any(object: &Object) -> bool {
    *object.principal() == rawr_import_vocabulary::surface::identity::any()
        && object.pointer() == Pointer::Boxed
}

/// `dyn Trait<..> + auto`, as the object names its trait.
fn object_type(object: &Object) -> Option<String> {
    let mut text = String::from("dyn ");
    if *object.principal() == rawr_import_vocabulary::surface::identity::any() {
        text.push_str("::core::any::Any");
        for auto in object.auto() {
            write!(text, " + {}", auto.rust_path()).ok()?;
        }
        return Some(text);
    }
    text.push_str(
        &TYPE_PATHS.with_borrow(|paths| paths.get(object.principal().as_bytes()).cloned())?,
    );
    let mut arguments = object
        .arguments()
        .iter()
        .map(concrete_type)
        .collect::<Option<Vec<_>>>()?;
    for binding in object.bindings() {
        arguments.push(format!(
            "{} = {}",
            binding.name(),
            concrete_type(binding.ty())?
        ));
    }
    if !arguments.is_empty() {
        write!(text, "<{}>", arguments.join(", ")).ok()?;
    }
    for auto in object.auto() {
        write!(text, " + {}", auto.rust_path()).ok()?;
    }
    Some(text)
}

/// The function that puts a value behind the owning pointer `pointer`, as
/// `Box::new` does. A native value moved out of its slot is pinned where
/// it is boxed, once (D1142.2).
fn owner(pointer: Pointer) -> &'static str {
    match pointer {
        Pointer::Rc => "std::rc::Rc::new",
        Pointer::Arc => "std::sync::Arc::new",
        Pointer::Pinned => "Box::pin",
        Pointer::Boxed
        | Pointer::Lasting
        | Pointer::Shared
        | Pointer::Mutable
        | Pointer::StandIn => "Box::new",
    }
}

/// The Rust type of `object` behind its pointer: the trait's stand-in
/// itself for [`Pointer::StandIn`], when the runner can write one.
pub(super) fn rust_type(object: &Object) -> Option<String> {
    if object.pointer() == Pointer::StandIn {
        return stand_in(object).ok().flatten();
    }
    let dynamic = object_type(object)?;
    Some(match object.pointer() {
        Pointer::Lasting => format!("&'static ({dynamic})"),
        Pointer::Shared => format!("&({dynamic})"),
        Pointer::Mutable => format!("&mut ({dynamic})"),
        Pointer::Boxed => format!("Box<{dynamic}>"),
        Pointer::Pinned => format!("::core::pin::Pin<Box<{dynamic}>>"),
        Pointer::Rc => format!("std::rc::Rc<{dynamic}>"),
        Pointer::Arc => format!("std::sync::Arc<{dynamic}>"),
        Pointer::StandIn => return None,
    })
}

/// The Rust type of a `&dyn Trait` or `&mut dyn Trait` native code lends a
/// script closure for the call (#28), and the scope family of it at each
/// lifetime `'x`, which the object's own lifetime is too. `None` for an
/// object behind another pointer.
pub(super) fn lent_family(object: &Object) -> Option<(String, String)> {
    let dynamic = object_type(object)?;
    match object.pointer() {
        Pointer::Shared => Some((format!("&({dynamic})"), format!("&'x ({dynamic} + 'x)"))),
        Pointer::Mutable => Some((
            format!("&mut ({dynamic})"),
            format!("&'x mut ({dynamic} + 'x)"),
        )),
        _ => None,
    }
}

/// A generated `Result<T, Error>` expression making the object `object`, a
/// `&'static dyn` or a `Box<dyn>`, from the owned `Dynamic` named `value`:
/// an object native code gave, moved out of its slot, or a program's value
/// coerced from one of the trait's implementors.
pub(super) fn render_owned(
    object: &Object,
    value: &str,
    depth: usize,
    output: &mut String,
) -> Result<(), request::Error> {
    let rust = rust_type(object).ok_or_else(|| request::drift("a trait object's type"))?;
    // A program's `dyn Any`, boxed as the handle native code keeps.
    if boxed_any(object) {
        return write!(
            output,
            "Ok::<{rust}, Error>(__rawr_runtime::std_value::any::boxed({value}))"
        )
        .map_err(request::unwritable);
    }
    // The stand-in holds a program's value, which only the program makes.
    if object.pointer() == Pointer::StandIn {
        return write!(
            output,
            "{{ let value = {value}; match __rawr_runtime::object::Coerced::of(&value) {{ Some((inner, tag)) if tag.as_str() == {PROGRAM:?} => Ok::<{rust}, Error>({rust}(__rawr_runtime::crossing::Object::new(inner))), _ => Err(Error::TypeMismatch) }} }}"
        )
        .map_err(request::unwritable);
    }
    let mut arms = String::new();
    let implementors = IMPLEMENTORS.with_borrow(|implementors| {
        implementors
            .get(object.principal().as_bytes())
            .map(|found| {
                found
                    .iter()
                    .filter(|implementor| bound(object, implementor))
                    .map(|implementor| {
                        (
                            implementor.tag.clone(),
                            arm(object, implementor, &rust, depth),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    for (tag, made) in implementors {
        write!(arms, "{tag:?} => {}, ", made?).map_err(request::unwritable)?;
    }
    if let Some(made) = callable_arm(object, &rust)? {
        write!(arms, "{CALLABLE:?} => {made}, ").map_err(request::unwritable)?;
    }
    if let Some(made) = program_arm(object, &rust)? {
        write!(arms, "{PROGRAM:?} => {made}, ").map_err(request::unwritable)?;
    }
    // An object native code gave, or a counted one made of the box a
    // program's own type is a native trait's object as (#1264, #1304).
    let given = match object.pointer() {
        Pointer::Rc | Pointer::Arc => {
            let boxed = rust_type(&object.behind(Pointer::Boxed))
                .ok_or_else(|| request::drift("a trait object's type"))?;
            format!(
                "if arguments.arena.index::<{boxed}>(&handle).is_ok() {{ arguments.arena.take::<{boxed}>(handle).map(<{rust}>::from) }} else {{ arguments.arena.take::<{rust}>(handle) }}"
            )
        }
        Pointer::Lasting
        | Pointer::Shared
        | Pointer::Mutable
        | Pointer::Boxed
        | Pointer::Pinned
        | Pointer::StandIn => {
            format!("arguments.arena.take::<{rust}>(handle)")
        }
    };
    write!(
        output,
        "{{ let value = {value}; match __rawr_runtime::object::Coerced::of(&value) {{ Some((inner, tag)) => match tag.as_str() {{ {arms}_ => Err(Error::TypeMismatch) }}, None => value.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch).and_then(|handle| {given}) }} }}"
    )
    .map_err(request::unwritable)
}

/// The arm of [`render_owned`] that makes `object` from a value of
/// `implementor`, named `inner`.
fn arm(
    object: &Object,
    implementor: &Implementor,
    rust: &str,
    depth: usize,
) -> Result<String, request::Error> {
    Ok(match (&implementor.kind, object.pointer()) {
        // A program's number lives in no static, and `format_args!`'s
        // `fmt::Arguments` borrows what it formats.
        (Kind::Primitive(_), Pointer::Lasting) | (Kind::Arguments, _) => {
            "Err(Error::Value(\"borrowed value does not live long enough (E0597)\".to_owned()))"
                .to_owned()
        }
        (Kind::Primitive(builtin), _) => {
            let mut converted = String::new();
            render_from_dynamic(
                &convert::Type::Builtin(*builtin),
                "inner",
                depth + 1,
                &mut converted,
            )?;
            let owner = owner(object.pointer());
            format!("({converted}).map(|made| -> {rust} {{ {owner}(made) }})")
        }
        // A static's place, of a body or of native code (D862).
        (Kind::Native(path), Pointer::Lasting) => format!(
            "__rawr_runtime::place::statics::lasting::<{path}>(&inner).map(|lasting| -> {rust} {{ lasting }}).ok_or_else(|| Error::Value(\"borrowed value does not live long enough (E0597)\".to_owned()))"
        ),
        // The value the pointer holds, moved out of its slot.
        (Kind::Native(path), pointer) => {
            let owner = owner(pointer);
            format!(
                "inner.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch).and_then(|handle| arguments.arena.take::<{path}>(handle)).map(|made| -> {rust} {{ {owner}(made) }})"
            )
        }
    })
}

/// The Rust closure that calls a program's callable, which fills an object
/// through its trait's impl for every callable (#1981).
struct Closure {
    /// The block that makes it.
    block: String,
    /// The `Box<dyn Fn(..) -> ..>` it can be held as.
    boxed: String,
}

/// The closure calling the program's callable `source` gives, which fills
/// `object`, its inputs attested by the witness of the coerced value the
/// `Dynamic` named `coerced` is. `None` for an object no callable fills.
fn closure(
    object: &Object,
    source: &str,
    coerced: &str,
) -> Result<Option<Closure>, request::Error> {
    use rawr_import_vocabulary::classify::representability::{callable, signature};
    let Some(call) = object.call() else {
        return Ok(None);
    };
    let unwritten = || request::drift("a trait object's callable");
    let inputs = call
        .inputs()
        .iter()
        .map(concrete_type)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(unwritten)?;
    let output = concrete_type(call.output()).ok_or_else(unwritten)?;
    let made = callable::Call::new(0, call.inputs().into(), call.output().clone());
    let signature =
        signature::Signature::new(Box::default(), call.inputs().into(), call.output().clone());
    Ok(Some(Closure {
        block: super::render_callable_closure(
            super::Witnesses::Coerced(coerced),
            source,
            &made,
            &signature,
            &[],
            None,
        )?,
        boxed: format!("Box<dyn Fn({}) -> {output}>", inputs.join(", ")),
    }))
}

/// The arm of [`render_owned`] that makes `object`, of the Rust type
/// `rust`, from the program's callable `inner`: the closure that calls it,
/// behind an owning pointer, or kept for the runner's life behind a
/// `&'static`, one per function, as rustc promotes `&Code::highlight` to a
/// static. A closure that captures lives in no static (E0597).
fn callable_arm(object: &Object, rust: &str) -> Result<Option<String>, request::Error> {
    // A pin of a program's callable waits for a program that makes one
    // (D1142.6).
    if object.pointer() == Pointer::Pinned {
        return Ok(None);
    }
    let Some(Closure { block: closure, .. }) = closure(object, "inner.clone()", "value")? else {
        return Ok(None);
    };
    let dynamic = object_type(object).ok_or_else(|| request::drift("a trait object's type"))?;
    Ok(Some(match object.pointer() {
        Pointer::Lasting | Pointer::Shared => format!(
            "match __rawr_runtime::object::lasting::<{dynamic}, Error>(&inner, || -> Result<Box<{dynamic}>, Error> {{ let made = {closure}; Ok(Box::new(made)) }}) {{ Some(made) => made.map(|lasting| -> {rust} {{ lasting }}), None => Err(Error::Value(\"borrowed value does not live long enough (E0597)\".to_owned())) }}"
        ),
        pointer => {
            let owner = owner(pointer);
            format!("(|| -> Result<{rust}, Error> {{ let made = {closure}; Ok({owner}(made)) }})()")
        }
    }))
}

/// The statements that make `argument_{local}`, the `&dyn Trait` input
/// `object` of the call's argument `index`: an object native code gave (a
/// `&'static dyn`, or a `Box<dyn>` lent from its slot for the call), a
/// static's place, a crate value lent from its slot, a program's number
/// made into its Rust value for the call, or an object native code lent a
/// script closure, which the adapter reached around its body (#28).
pub(super) fn render_lent_input(
    local: usize,
    index: usize,
    object: &Object,
    output: &mut Vec<u8>,
) -> Result<(), request::Error> {
    use std::io::Write as _;
    if object.pointer() == Pointer::Mutable {
        return render_lent_mutable(local, index, object, output);
    }
    let unwritten = || request::drift("a trait object's type");
    let rust = rust_type(object).ok_or_else(unwritten)?;
    let lasting = rust_type(&object.behind(Pointer::Lasting)).ok_or_else(unwritten)?;
    let boxed = rust_type(&object.behind(Pointer::Boxed)).ok_or_else(unwritten)?;
    let mut arms = String::new();
    // Each native implementor's value, shared out of its slot for as long
    // as the call borrows it.
    let mut kept = String::new();
    IMPLEMENTORS.with_borrow(|implementors| -> Result<(), request::Error> {
        let found = implementors.get(object.principal().as_bytes());
        for (position, implementor) in found
            .into_iter()
            .flatten()
            .filter(|implementor| bound(object, implementor))
            .enumerate()
        {
            let made = match &implementor.kind {
                // The text of the program's `format_args!`, formatted in a
                // `let` of its own before the object is made.
                Kind::Arguments => {
                    writeln!(
                        kept,
                        "    let argument_{local}_text = __rawr_runtime::object::Coerced::of(&argument_{local}_value).filter(|(_, tag)| tag.as_str() == {ARGUMENTS:?}).and_then(|(inner, _)| inner.try_cast_result::<ImmutableString>().ok());
    let argument_{local}_str: &str = argument_{local}_text.as_ref().map_or(\"\", |text| text.as_str());
    let argument_{local}_arguments = ::core::format_args!(\"{{}}\", argument_{local}_str);"
                    )
                    .map_err(request::unwritable)?;
                    format!("&argument_{local}_arguments")
                }
                Kind::Primitive(builtin) => {
                    let mut converted = String::new();
                    render_from_dynamic(
                        &convert::Type::Builtin(*builtin),
                        "inner",
                        1,
                        &mut converted,
                    )?;
                    format!(
                        "{{ argument_{local}_made = Box::new(({converted})?); &*argument_{local}_made }}"
                    )
                }
                Kind::Native(path) => {
                    writeln!(
                        kept,
                        "    let argument_{local}_shared_{position}: std::rc::Rc<{path}>;"
                    )
                    .map_err(request::unwritable)?;
                    format!(
                        "match __rawr_runtime::place::statics::lasting::<{path}>(&inner) {{ Some(lasting) => lasting, None => {{ argument_{local}_shared_{position} = inner.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch).and_then(|handle| arguments.arena.share::<{path}>(handle))?; &*argument_{local}_shared_{position} }} }}"
                    )
                }
            };
            write!(arms, "{:?} => {made}, ", implementor.tag).map_err(request::unwritable)?;
        }
        Ok(())
    })?;
    // The program's callable, a closure that calls it boxed for the call.
    if let Some(Closure {
        block: closure,
        boxed,
    }) = closure(object, "inner", &format!("argument_{local}_value"))?
    {
        writeln!(
            kept,
            "    #[allow(unused_variables)]\n    let argument_{local}_callable: {boxed};"
        )
        .map_err(request::unwritable)?;
        write!(
            arms,
            "{CALLABLE:?} => {{ argument_{local}_callable = Box::new({closure}); &argument_{local}_callable }}, "
        )
        .map_err(request::unwritable)?;
    }
    // A program's value of any type, its trait's stand-in boxed for the
    // call (#2698).
    if let Some(name) = stand_in(object)? {
        write!(
            arms,
            "{PROGRAM:?} => {{ argument_{local}_made = Box::new({name}(__rawr_runtime::crossing::Object::new(inner))); &*argument_{local}_made }}, "
        )
        .map_err(request::unwritable)?;
    }
    // An object native code lent the script closure that makes the call,
    // which the adapter reached around its body (#28).
    let lent = if super::lent_object_at(index) {
        format!("object_{index}")
    } else {
        "None".to_owned()
    };
    writeln!(
        output,
        "    let argument_{local}_value = (**arguments.values.get_mut({index}).ok_or(Error::MissingArgument)?).take();
    #[allow(unused_variables)]
    let argument_{local}_made: {boxed};
{kept}    let argument_{local}_lasting: {lasting};
    #[allow(unused_variables, unused_mut)]
    let mut argument_{local}_held: PlaceHeld<{boxed}>;
    let argument_{local}: {rust} = match (__rawr_runtime::object::Coerced::of(&argument_{local}_value), {lent}) {{
        (Some((inner, tag)), _) => match tag.as_str() {{ {arms}_ => return Err(Error::TypeMismatch) }},
        (None, Some(object)) => object,
        (None, None) => {{
            let handle = argument_{local}_value.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch)?;
            if arguments.arena.index::<{boxed}>(&handle).is_ok() {{
                argument_{local}_held = arguments.arena.lease_place::<{boxed}>(handle)?;
                &**argument_{local}_held.get_mut()
            }} else {{
                argument_{local}_lasting = arguments.arena.take::<{lasting}>(handle)?;
                argument_{local}_lasting
            }}
        }}
    }};"
    )
    .map_err(request::unwritable)
}

/// The statements that make `argument_{local}`, the `&mut dyn Trait`
/// input `object` of the call's argument `index`: the object native code
/// lent the script closure that makes the call, reached around the
/// adapter's body (#28), a `Box<dyn>` native code gave, borrowed from its
/// slot for the call, or a program's value in the trait's stand-in, boxed
/// for the call (#2698).
fn render_lent_mutable(
    local: usize,
    index: usize,
    object: &Object,
    output: &mut Vec<u8>,
) -> Result<(), request::Error> {
    use std::io::Write as _;
    let unwritten = || request::drift("a trait object's type");
    let rust = rust_type(object).ok_or_else(unwritten)?;
    let boxed = rust_type(&object.behind(Pointer::Boxed)).ok_or_else(unwritten)?;
    let arms = match stand_in(object)? {
        Some(name) => format!(
            "{PROGRAM:?} => {{ argument_{local}_made = Box::new({name}(__rawr_runtime::crossing::Object::new(inner))); &mut *argument_{local}_made }}, "
        ),
        None => String::new(),
    };
    let lent = if super::lent_object_at(index) {
        format!("object_{index}")
    } else {
        "None".to_owned()
    };
    writeln!(
        output,
        "    let argument_{local}_value = (**arguments.values.get_mut({index}).ok_or(Error::MissingArgument)?).take();
    #[allow(unused_variables, unused_mut)]
    let mut argument_{local}_made: {boxed};
    #[allow(unused_variables, unused_mut)]
    let mut argument_{local}_held: PlaceHeld<{boxed}>;
    let argument_{local}: {rust} = match (__rawr_runtime::object::Coerced::of(&argument_{local}_value), {lent}) {{
        (Some((inner, tag)), _) => match tag.as_str() {{ {arms}_ => return Err(Error::TypeMismatch) }},
        (None, Some(object)) => object,
        (None, None) => {{
            let handle = argument_{local}_value.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch)?;
            argument_{local}_held = arguments.arena.lease_place::<{boxed}>(handle)?;
            &mut **argument_{local}_held.get_mut()
        }}
    }};"
    )
    .map_err(request::unwritable)
}

/// The element type of a `&[E]` input whose elements lend a crate trait's
/// objects, `E` a `&dyn Trait` or an `Option` of one, as tracing-core's
/// `value_set_all(&[Option<&dyn Value>])` takes (#1591). `None` for another
/// type.
pub(super) fn lent_slice_element(ty: &convert::Type) -> Option<&convert::Type> {
    let convert::Type::Borrowed { mutable: false, ty } = ty else {
        return None;
    };
    let convert::Type::Sequence { element, .. } = &**ty else {
        return None;
    };
    lends_objects(element).then_some(&**element)
}

/// Whether `element` is a `&dyn Trait` of a crate's trait, or an `Option`
/// of one.
pub(super) fn lends_objects(element: &convert::Type) -> bool {
    match element {
        convert::Type::Object(object) => object.pointer() == Pointer::Shared,
        convert::Type::Option(inner) => lends_objects(inner),
        _ => false,
    }
}

/// The statement that makes `argument_{local}_made`, each element of the
/// call's argument `index`, a program's array, with its objects held
/// (`HeldObject`): what a slice of `element`s lends, which a scope frame
/// keeps while its output borrows them. [`lent_slice`] lends it.
pub(super) fn render_held_slice(
    local: usize,
    index: usize,
    element: &convert::Type,
    output: &mut Vec<u8>,
) -> Result<(), request::Error> {
    use std::io::Write as _;
    let mut made = String::new();
    held_element(element, "value", &mut made)?;
    writeln!(
        output,
        "    let argument_{local}_made = (**arguments.values.get_mut({index}).ok_or(Error::MissingArgument)?).take().flatten().into_array().map_err(|_| Error::TypeMismatch)?.into_iter().map(|value| -> Result<_, Error> {{ {made} }}).collect::<Result<Vec<_>, Error>>()?;"
    )
    .map_err(request::unwritable)
}

/// The statements that lend a slice of objects, and what closes them.
pub(super) struct Lent {
    pub(super) open: String,
    pub(super) close: String,
}

/// The statements that lend `argument_{local}_made` (`render_held_slice`)
/// as `argument_{local}`, the `&[E]` of `element`s the call takes. Inside
/// a scope `frame`, each held text of the program's `format_args!` is
/// formatted in a `let` of its own as `with_arguments` nests them, and the
/// rest of the frame runs innermost, before what `close`s them: rustc's
/// `fmt::Arguments` lives only in the statement that makes it (#1561).
/// Outside a frame a held text is refused where it is lent.
pub(super) fn lent_slice(
    local: usize,
    element: &convert::Type,
    frame: bool,
) -> Result<Lent, request::Error> {
    let unwritten = || request::drift("a trait object's type");
    let mut lent = String::new();
    lent_element(local, element, "held", &mut lent)?;
    let rust = concrete_type(element).ok_or_else(unwritten)?;
    let object = element_object(element).ok_or_else(unwritten)?;
    let dynamic = object_type(object).ok_or_else(unwritten)?;
    let lend = format!(
        "let argument_{local}_lent: Vec<{rust}> = argument_{local}_made.iter().map(|held| -> Result<_, Error> {{ Ok({lent}) }}).collect::<Result<_, Error>>()"
    );
    let formats = IMPLEMENTORS.with_borrow(|implementors| {
        implementors
            .get(object.principal().as_bytes())
            .is_some_and(|found| {
                found
                    .iter()
                    .any(|implementor| matches!(implementor.kind, Kind::Arguments))
            })
    });
    if !frame {
        return Ok(Lent {
            open: format!(
                "let mut argument_{local}_next = std::iter::empty::<&({dynamic})>();
    {lend}?;
    let argument_{local}: &[{rust}] = &argument_{local}_lent;"
            ),
            close: String::new(),
        });
    }
    if !formats {
        return Ok(Lent {
            open: format!(
                "\n        let mut argument_{local}_next = std::iter::empty::<&({dynamic})>();
        {lend}.map_err(runtime_error)?;
        let argument_{local}: &[{rust}] = &argument_{local}_lent;"
            ),
            close: String::new(),
        });
    }
    let mut text = String::new();
    held_text(element, "held", &mut text)?;
    Ok(Lent {
        open: format!(
            "\n        let argument_{local}_texts: Vec<&str> = argument_{local}_made.iter().filter_map(|held| {text}).collect();
        with_arguments(&argument_{local}_texts, Vec::new(), |argument_{local}_arguments| -> Result<Dynamic, Box<__rawr_runtime::EvalAltResult>> {{
        let argument_{local}_objects: Vec<&({dynamic})> = argument_{local}_arguments.iter().map(|arguments| *arguments as &({dynamic})).collect();
        let mut argument_{local}_next = argument_{local}_objects.iter().copied();
        {lend}.map_err(runtime_error)?;
        let argument_{local}: &[{rust}] = &argument_{local}_lent;"
        ),
        close: "\n        })".to_owned(),
    })
}

/// The object an element of a lent slice is, or holds in its `Option`s.
fn element_object(element: &convert::Type) -> Option<&Object> {
    match element {
        convert::Type::Option(inner) => element_object(inner),
        convert::Type::Object(object) => Some(object),
        _ => None,
    }
}

/// The `Option<&str>` of the held text of the program's `format_args!`
/// that `held`, a reference to what `held_element` made, holds.
fn held_text(
    element: &convert::Type,
    held: &str,
    output: &mut String,
) -> Result<(), request::Error> {
    match element {
        convert::Type::Option(inner) => {
            let mut text = String::new();
            held_text(inner, "held", &mut text)?;
            write!(output, "{held}.as_ref().and_then(|held| {text})").map_err(request::unwritable)
        }
        convert::Type::Object(_) => write!(output, "{held}.text()").map_err(request::unwritable),
        _ => Err(request::drift("a lent trait object's element")),
    }
}

/// A generated `Result<_, Error>` expression holding `element` of the
/// owned `Dynamic` named `value`: an `Option` of it as an `Option`, and an
/// object as its `HeldObject`.
fn held_element(
    element: &convert::Type,
    value: &str,
    output: &mut String,
) -> Result<(), request::Error> {
    match element {
        convert::Type::Option(inner) => {
            let mut held = String::new();
            held_element(inner, "inner", &mut held)?;
            write!(
                output,
                "{{ let mut value = {value}; match __rawr_runtime::option::take(&mut value).ok_or(Error::TypeMismatch)? {{ None => Ok(None), Some(inner) => ({held}).map(Some) }} }}"
            )
            .map_err(request::unwritable)
        }
        convert::Type::Object(object) => held_object(object, value, output),
        _ => Err(request::drift("a lent trait object's element")),
    }
}

/// The `&dyn Trait`, or the `Option` of one, that `held`, a reference to
/// what `held_element` made, lends: a held text lends the next of
/// `argument_{local}_next`, the objects of the `fmt::Arguments` made of the
/// texts in order.
fn lent_element(
    local: usize,
    element: &convert::Type,
    held: &str,
    output: &mut String,
) -> Result<(), request::Error> {
    match element {
        convert::Type::Option(inner) => {
            let mut lent = String::new();
            lent_element(local, inner, "held", &mut lent)?;
            write!(
                output,
                "match {held}.as_ref() {{ None => None, Some(held) => Some({lent}) }}"
            )
            .map_err(request::unwritable)
        }
        convert::Type::Object(_) => write!(
            output,
            "match {held}.get() {{ Some(object) => object, None => argument_{local}_next.next().ok_or_else(|| Error::Value(\"`format_args!` lent in a slice to a call that doesn't keep it is not supported in Rawr yet\".to_owned()))? }}"
        )
        .map_err(request::unwritable),
        _ => Err(request::drift("a lent trait object's element")),
    }
}

/// A generated `Result<HeldObject<dyn Trait>, Error>` expression holding
/// `object` of the owned `Dynamic` named `value`: an object native code
/// gave, a static's place, a crate value its slot shares, or a program's
/// number made into its Rust value.
fn held_object(object: &Object, value: &str, output: &mut String) -> Result<(), request::Error> {
    let unwritten = || request::drift("a trait object's type");
    let dynamic = object_type(object).ok_or_else(unwritten)?;
    let lasting = rust_type(&object.behind(Pointer::Lasting)).ok_or_else(unwritten)?;
    let held = format!("HeldObject::<{dynamic}>");
    let mut arms = String::new();
    IMPLEMENTORS.with_borrow(|implementors| -> Result<(), request::Error> {
        let found = implementors.get(object.principal().as_bytes());
        for implementor in found.into_iter().flatten() {
            let made = match &implementor.kind {
                Kind::Primitive(builtin) => {
                    let mut converted = String::new();
                    render_from_dynamic(
                        &convert::Type::Builtin(*builtin),
                        "inner",
                        1,
                        &mut converted,
                    )?;
                    format!("({converted}).map(|made| {held}::Made(Box::new(made)))")
                }
                Kind::Native(path) => format!(
                    "match __rawr_runtime::place::statics::lasting::<{path}>(&inner) {{ Some(lasting) => Ok({held}::Lasting(lasting)), None => inner.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch).and_then(|handle| arguments.arena.share::<{path}>(handle)).map(|shared| {held}::Shared(shared)) }}"
                ),
                Kind::Arguments => format!(
                    "inner.try_cast_result::<ImmutableString>().map_err(|_| Error::TypeMismatch).map({held}::Text)"
                ),
            };
            write!(arms, "{:?} => {made}, ", implementor.tag).map_err(request::unwritable)?;
        }
        Ok(())
    })?;
    if let Some(Closure { block, .. }) = closure(object, "inner", "value")? {
        write!(
            arms,
            "{CALLABLE:?} => (|| -> Result<_, Error> {{ Ok({held}::Made(Box::new({block}))) }})(), "
        )
        .map_err(request::unwritable)?;
    }
    if let Some(name) = stand_in(object)? {
        write!(
            arms,
            "{PROGRAM:?} => Ok({held}::Made(Box::new({name}(__rawr_runtime::crossing::Object::new(inner))))), "
        )
        .map_err(request::unwritable)?;
    }
    write!(
        output,
        "{{ let value = {value}; match __rawr_runtime::object::Coerced::of(&value) {{ Some((inner, tag)) => match tag.as_str() {{ {arms}_ => Err(Error::TypeMismatch) }}, None => value.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch).and_then(|handle| arguments.arena.take::<{lasting}>(handle)).map({held}::Lasting) }} }}"
    )
    .map_err(request::unwritable)
}

#[cfg(test)]
mod tests {
    use rawr_import_vocabulary::classify::representability::convert;
    use rawr_import_vocabulary::classify::representability::object::{Clause, Method};
    use rawr_import_vocabulary::surface::instance::ImplReceiver;

    /// A stand-in's method of a trait method with an early-bound lifetime
    /// declares it and writes its `where` clauses, as rustc asks (E0195).
    #[test]
    fn a_stand_in_method_declares_the_trait_methods_lifetimes_and_clauses() {
        let method = Method::new(
            "boxed".into(),
            ImplReceiver::Owned,
            Box::default(),
            convert::Type::Unit,
            true,
        )
        .with_generics(
            Box::from([Box::from("a")]),
            Box::from([Clause::SelfSized, Clause::SelfOutlives("a".into())]),
        );
        let rendered = "    fn boxed(self) -> Boxed<'static> {\n        body\n    }\n";
        assert_eq!(
            super::with_generics(rendered, &method).unwrap(),
            "    fn boxed<'a>(self) -> Boxed<'static> where Self: Sized, Self: 'a {\n        body\n    }\n"
        );
        let rendered = "    fn boxed<'rawr>(self) -> Boxed<'rawr> {\n        body\n    }\n";
        assert!(super::with_generics(rendered, &method)
            .unwrap()
            .starts_with("    fn boxed<'a, 'rawr>(self)"));
    }
}
