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
    ROWS.with_borrow_mut(BTreeMap::clear);
}

/// Read the rows the runner holds (`object::rows`, D1200.2) from the
/// instances it holds, each an item's selector and its type arguments,
/// once `TYPE_PATHS` names the facade's types.
pub(super) fn install_rows<'a>(
    instances: impl IntoIterator<Item = (&'a [u8; 32], &'a [convert::Type])>,
) {
    let rows = rawr_import_vocabulary::classify::representability::object::rows(instances);
    ROWS.with_borrow_mut(|held| {
        held.clear();
        for row in rows {
            let Some(dynamic) = object_type(&row.stand_in().behind(Pointer::Boxed)) else {
                continue;
            };
            let Some(rust) =
                concrete_type(row.hidden()).filter(|rust| !super::names_inferred(rust))
            else {
                continue;
            };
            let found = held.entry(dynamic).or_default();
            if !found.iter().any(|known| known.tag == row.tag()) {
                found.push(Held {
                    tag: row.tag().to_owned(),
                    rust,
                    hidden: row.hidden().clone(),
                });
            }
        }
    });
}

/// A native type the runner's stand-in holds as its trait's object, by a
/// row of its own (D1200.2).
struct Held {
    /// The tag a value of it crosses with (`object::tag`).
    tag: String,
    /// Its Rust type, as the arena holds it.
    rust: String,
    /// Its type, whose family a region holds a value of it by where it
    /// carries a lifetime.
    hidden: convert::Type,
}

/// The runner's one stand-in for a trait at its arguments (#2698): an enum
/// holding a program's value of any type, whose impl of the trait calls
/// the value's impl through `crossing::Object`, or a native value as the
/// trait's object, which its impl calls natively (D1200.2).
struct StandIn {
    name: String,
    /// Its declaration and impls.
    text: String,
    /// Whether it holds native values, by the rows its `coerced` makes.
    rows: bool,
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
    /// The native types each stand-in holds by a row, by its object's type
    /// behind a `Box`, for one generation (`install_rows`).
    static ROWS: RefCell<BTreeMap<String, Vec<Held>>> =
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
    let made = ROWS
        .with_borrow(|rows| {
            let held = rows.get(&dynamic).map_or(&[][..], Vec::as_slice);
            render_stand_in(object, (&methods, &supertraits), &name, held)
        })?
        .map(|(text, rows)| StandIn {
            name: name.clone(),
            text,
            rows,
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
/// and each of its supertraits: its program form's, each method calling
/// the program's impl's (`Callee::Object`), and its native form's for the
/// native types `held`, and whether it holds them. `None` where a method's
/// inputs or output can't cross, or a supertrait has no path.
fn render_stand_in(
    object: &Object,
    (methods, supertraits): (&[Method], &[Supertrait]),
    name: &str,
    held: &[Held],
) -> Result<Option<(String, bool)>, request::Error> {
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
    let program = format!("{name}Program");
    let names = Names {
        stand_in: &program,
        defaults: format!("{name}Defaults"),
        owned: format!("{name}Owned"),
    };
    let mut impls = String::new();
    let mut required_impls = String::new();
    let mut owned_impls = String::new();
    let mut native = Vec::new();
    for implemented in &traits {
        let Some(Rendered {
            body,
            required,
            forwarded,
            forwards,
        }) = render_stand_in_methods(implemented, &names, defaulted)?
        else {
            return Ok(None);
        };
        native.push((implemented.path.as_str(), forwards));
        let Names {
            defaults, owned, ..
        } = &names;
        let path = &implemented.path;
        write!(
            impls,
            "
#[allow(unused_mut, unused_variables, dead_code, clippy::all)]
impl {program} {{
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
    // The native form only where the runner holds a native type in it,
    // and each method forwards to the native value's.
    let rows = !held.is_empty()
        && native
            .iter()
            .all(|(_, forwards)| forwards.iter().all(|forward| forward.native));
    let mut text = format!(
        "/// A program's value in the runner's one stand-in for `{dynamic}`, of any \
         type, whose impl each method calls (#2698).
pub struct {program}(pub __rawr_runtime::crossing::Object);
{impls}"
    );
    let principal = &traits[0].path;
    text.push_str(&render_native(name, principal, &native, held, rows)?);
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
/// A [`{program}`] moved into a provided method that takes `self`, which its
/// impl doesn't write: the trait's body runs over it, and each other
/// method is the stand-in's, so what the body makes of it, as iced's
/// `Element::new(self)`, still calls the impl's methods.
pub struct {owned}(pub {program});
{owned_impls}"
        )
        .map_err(request::unwritable)?;
    }
    Ok(Some((text, rows)))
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

/// The methods of the impls of one trait for the stand-in's program form,
/// its defaults' value and its moved value, and how its native form
/// forwards each.
struct Rendered {
    /// The program form's: each calls the program's impl's.
    body: String,
    /// The defaults' value's: only the required ones.
    required: String,
    /// The moved value's: each but a [`moved`] one, as the stand-in's.
    forwarded: String,
    /// Each method, as the stand-in's native form forwards it.
    forwards: Vec<Forward>,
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
        forwards: Vec::new(),
    };
    let Rendered {
        body,
        required,
        forwarded,
        forwards,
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
        let forward = Forward::of(&rendered, method, implemented.position)?;
        let rendered = with_generics(&rendered, method)?;
        if !method.provided() {
            required.push_str(&rendered);
        }
        // The program form's own method, which the stand-in's calls by the
        // signature it writes, where a call through the trait would take
        // the trait's (`Forward::dispatch`).
        let hidden = forward.hidden.clone();
        let named = format!("fn {}", method.name());
        let at = rendered
            .find(&named)
            .ok_or_else(|| request::drift("a stand-in's method name"))?;
        let inherent = format!(
            "{}pub fn {hidden}{}",
            &rendered[..at],
            &rendered[at + named.len()..]
        );
        forwards.push(forward);
        let Some((header, _)) = rendered.split_once("{\n") else {
            return Err(request::drift("a stand-in's method"));
        };
        let Some((own, rest)) = inherent.split_once("{\n") else {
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
                "{own}{{\n        if !self.0.writes({key:?}) {{\n            return <{owned} as {path}>::{name}({});\n        }}\n{rest}",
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
            "{header}{{\n        {stand_in}::{hidden}({})\n    }}\n",
            inputs(receiver),
        )
        .map_err(request::unwritable)?;
        if !defaulted(method) {
            body.push_str(&inherent);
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
            "{own}{{\n        if !self.0.writes({key:?}) {{\n            {made}\n            return <{defaults} as {path}>::{name}({});\n        }}\n{rest}",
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
    with_clauses(rendered, method, method.clauses())
}

/// `rendered` declaring `method`'s own early-bound lifetimes and writing
/// `clauses` of its `where` clauses ([`with_generics`]).
fn with_clauses(
    rendered: &str,
    method: &Method,
    clauses: &[rawr_import_vocabulary::classify::representability::object::Clause],
) -> Result<String, request::Error> {
    use rawr_import_vocabulary::classify::representability::object::Clause;
    if method.lifetimes().is_empty() && clauses.is_empty() {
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
    let clauses = clauses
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

/// One method of the stand-in's traits, as its enum calls it in the form
/// that holds the value and its native form forwards it to the native
/// value's (D1200.2).
struct Forward {
    /// The trait method's name.
    name: String,
    /// The hidden trait's name for it, apart from every other method of
    /// the traits: a supertrait's by its position.
    hidden: String,
    /// The stand-in's method's header, up to its body, as the program form
    /// writes it.
    header: String,
    /// The hidden trait's method's header, up to its body: its own name,
    /// a `self` taken as `Box<Self>`, and no `Self: Sized`, so a boxed
    /// native value calls it.
    hidden_header: String,
    receiver: ImplReceiver,
    inputs: usize,
    /// Its output is the text of a value that implements `Display`, which
    /// the header gives as an owned `Cow`.
    text: bool,
    /// Whether the native value's method gives what the header gives: an
    /// output the program form gives at `'static`, which the program's
    /// value always can, a borrow of a native value can't.
    native: bool,
}

impl Forward {
    /// How the stand-in forwards `method`, of the trait the supertrait at
    /// `position` is, or the principal, from its program form's method
    /// `rendered`, before `with_generics`.
    fn of(
        rendered: &str,
        method: &Method,
        position: Option<usize>,
    ) -> Result<Self, request::Error> {
        use rawr_import_vocabulary::classify::representability::object::Clause;
        let header = |text: &str| {
            text.split_once("{\n")
                .map(|(header, _)| header.to_owned())
                .ok_or_else(|| request::drift("a stand-in's method"))
        };
        let name = method.name().to_owned();
        let hidden = match position {
            Some(position) => format!("__rawr_{position}_{name}"),
            None => format!("__rawr_{name}"),
        };
        let clauses = method
            .clauses()
            .iter()
            .filter(|clause| !matches!(clause, Clause::SelfSized))
            .cloned()
            .collect::<Vec<_>>();
        let mut hidden_header = header(&with_clauses(rendered, method, &clauses)?)?;
        let named = format!("fn {name}");
        let at = hidden_header
            .find(&named)
            .ok_or_else(|| request::drift("a stand-in's method name"))?;
        hidden_header.replace_range(at + 3..at + named.len(), &hidden);
        if method.receiver() == ImplReceiver::Owned {
            let at = hidden_header
                .find("(self")
                .ok_or_else(|| request::drift("a stand-in's receiver"))?;
            hidden_header.insert_str(at + "(self".len(), ": Box<Self>");
        }
        let header = header(&with_generics(rendered, method)?)?;
        let text = matches!(
            method.output(),
            convert::Type::Builtin(convert::Builtin::Text)
        );
        let native = match method.receiver() {
            ImplReceiver::None => false,
            ImplReceiver::Owned => true,
            ImplReceiver::Shared | ImplReceiver::Mutable => {
                text || !output_of(&header).contains("'static")
            }
        };
        Ok(Self {
            name,
            hidden,
            header,
            hidden_header,
            receiver: method.receiver(),
            inputs: method.inputs().len(),
            text,
            native,
        })
    }

    /// Its arguments after the receiver `receiver`, if it takes one.
    fn arguments(&self, receiver: Option<&str>) -> String {
        receiver
            .map(str::to_owned)
            .into_iter()
            .chain((0..self.inputs).map(|position| format!("input_{position}")))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The stand-in's method of the trait at `path`: the program form's,
    /// or, where the stand-in holds native values, the native value's.
    fn dispatch(&self, program: &str, native: bool) -> String {
        let Self { hidden, header, .. } = self;
        if self.receiver == ImplReceiver::None {
            return format!(
                "{header}{{\n        {program}::{hidden}({})\n    }}\n",
                self.arguments(None)
            );
        }
        let native = if native {
            format!(
                "\n            Self::Native(value) => value.{hidden}({}),",
                self.arguments(None)
            )
        } else {
            String::new()
        };
        format!(
            "{header}{{\n        match self {{\n            Self::Program(value) => {program}::{hidden}({}),{native}\n        }}\n    }}\n",
            self.arguments(Some("value"))
        )
    }

    /// The hidden trait's declaration of it, whose inputs bind no pattern.
    fn declaration(&self) -> String {
        let declared = self
            .hidden_header
            .replace("(mut input_", "(input_")
            .replace(", mut input_", ", input_");
        format!("{};\n", declared.trim_end())
    }

    /// The hidden trait's method for any native type, which calls the
    /// type's method of the trait at `path`.
    fn forwarded(&self, path: &str) -> String {
        let receiver = match self.receiver {
            ImplReceiver::Owned => "*self",
            ImplReceiver::Shared | ImplReceiver::Mutable | ImplReceiver::None => "self",
        };
        let call = format!(
            "<W as {path}>::{}({})",
            self.name,
            self.arguments(Some(receiver))
        );
        let call = if self.text {
            format!("::std::borrow::Cow::Owned(::std::string::ToString::to_string(&{call}))")
        } else {
            call
        };
        format!("{}{{\n        {call}\n    }}\n", self.hidden_header)
    }
}

/// The text of `header`, a method's header, after its parameters: its
/// output and `where` clauses.
fn output_of(header: &str) -> &str {
    let Some(open) = header.find('(') else {
        return "";
    };
    let mut depth = 0_usize;
    for (at, character) in header[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &header[open + at + 1..];
                }
            }
            _ => {}
        }
    }
    ""
}

/// The stand-in `name`'s enum, of its program form and, where `rows`, its
/// native form; its constructors, of a program's value and, by a row, of
/// each native type `held`; its impls of each of `traits`, the principal
/// `principal` first, by their methods; and where `rows`, the hidden trait
/// its native form holds a value as, implemented for every native type of
/// the principal (D1200.2).
fn render_native(
    name: &str,
    principal: &str,
    traits: &[(&str, Vec<Forward>)],
    held: &[Held],
    rows: bool,
) -> Result<String, request::Error> {
    let program = format!("{name}Program");
    let hidden = format!("{name}Hidden");
    let mut text = String::new();
    let (variant, made) = if rows {
        let mut arms = String::new();
        for Held { tag, rust, hidden } in held {
            let taken = format!(
                "inner.try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch).and_then(|handle| arena.take::<{rust}>(handle)).map(Self::native)"
            );
            // A value of a type that carries a lifetime, made in the
            // region a callable's call runs in, as a view's `Column<'a,
            // ..>` is, comes out of that region by its family.
            let made = match super::written_family(hidden) {
                Some(family) => format!(
                    "{{ let scoped = inner.read_lock::<__rawr_runtime::scope::Scoped>().map(|scoped| *scoped); match (scoped, region) {{ (Some(scoped), Some(region)) => region.take::<{family}>(scoped).map_err(|error| Error::Value(error.to_string())).map(Self::native), _ => {taken} }} }}"
                ),
                None => taken,
            };
            write!(arms, "\n            {tag:?} => {made},").map_err(request::unwritable)?;
        }
        (
            format!("\n    Native(Box<dyn {hidden}>),"),
            format!(
                "
    /// The stand-in of a native value, as the trait's object: the generic
    /// row the runner makes it of each native type by (D1200.2).
    pub fn native<W: {principal} + 'static>(value: W) -> Self {{
        Self::Native(Box::new(value))
    }}

    /// The stand-in of `inner`, the native value a value of the type
    /// tagged `tag` crosses as, by the type's row, or `None` where the
    /// runner holds no row of it (`object::Unheld`). A value `region`
    /// holds comes out of it.
    pub fn coerced(tag: &str, inner: Dynamic, arena: &mut Arena, region: Option<&mut __rawr_runtime::scope::Region<'static>>) -> Option<Result<Self, Error>> {{
        let made = match tag {{{arms}
            _ => return None,
        }};
        Some(made)
    }}
"
            ),
        )
    } else {
        (String::new(), String::new())
    };
    write!(
        text,
        "
/// The runner's one stand-in for a trait at its arguments: a program's
/// value of any type, or a native value as the trait's object (D1200.2).
pub enum {name} {{
    Program({program}),{variant}
}}

#[allow(dead_code)]
impl {name} {{
    /// The stand-in of a program's value.
    pub fn program(object: __rawr_runtime::crossing::Object) -> Self {{
        Self::Program({program}(object))
    }}
{made}}}
"
    )
    .map_err(request::unwritable)?;
    for (path, forwards) in traits {
        let body = forwards
            .iter()
            .map(|forward| forward.dispatch(&program, rows))
            .collect::<String>();
        write!(
            text,
            "
#[allow(unused_mut, unused_variables, clippy::all)]
impl {path} for {name} {{
{body}}}
"
        )
        .map_err(request::unwritable)?;
    }
    if !rows {
        return Ok(text);
    }
    let declared = traits
        .iter()
        .flat_map(|(_, forwards)| forwards.iter().map(Forward::declaration))
        .collect::<String>();
    let forwarded = traits
        .iter()
        .flat_map(|(path, forwards)| forwards.iter().map(|forward| forward.forwarded(path)))
        .collect::<String>();
    write!(
        text,
        "
/// What a [`{name}`] calls of the native value it holds: each method of
/// the trait and its supertraits, named apart, one that takes `self` by
/// `Box<Self>`, so the value's own method runs, provided, overridden or
/// moved (D1200.2). The trait is its supertrait, so its object carries
/// the trait's auto traits, as `log::Log: Sync + Send` asks of the
/// stand-in.
pub trait {hidden}: {principal} {{
{declared}}}

#[allow(unused_mut, clippy::all)]
impl<W: {principal} + 'static> {hidden} for W {{
{forwarded}}}
"
    )
    .map_err(request::unwritable)?;
    Ok(text)
}

/// Whether `ty` is a stand-in that holds native values by rows, whose
/// conversion from a `Dynamic` takes the native value out of the arena
/// ([`render_owned`]), as a slot's output at a callable's stand-in does
/// (D1200.1).
pub(super) fn holds_rows(ty: &convert::Type) -> bool {
    matches!(ty, convert::Type::Object(object) if object.pointer() == Pointer::StandIn && rows(object))
}

/// Whether the stand-in for `object` holds native values by rows.
fn rows(object: &Object) -> bool {
    let Some(dynamic) = object_type(&object.behind(Pointer::Boxed)) else {
        return false;
    };
    STAND_INS.with_borrow(|stand_ins| {
        stand_ins
            .get(&dynamic)
            .is_some_and(|known| known.as_ref().is_some_and(|stand_in| stand_in.rows))
    })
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
        "Ok::<{rust}, Error>({owner}({name}::program(__rawr_runtime::crossing::Object::new(inner))))"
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
    if object.pointer() == Pointer::StandIn {
        return render_stand_in_value(object, value, "None", output);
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

/// A generated `Result<T, Error>` expression making the stand-in `object`
/// from the owned `Dynamic` named `value`: a program's value, or a native
/// one of a type the runner holds a row of (D1200.2), which the region
/// `region`, an `Option<&mut Region<'static>>`, holds where its type
/// carries a lifetime.
pub(super) fn render_stand_in_value(
    object: &Object,
    value: &str,
    region: &str,
    output: &mut String,
) -> Result<(), request::Error> {
    let rust = rust_type(object).ok_or_else(|| request::drift("a trait object's type"))?;
    let native = if rows(object) {
        format!(
            "Some((inner, tag)) => {rust}::coerced(tag.as_str(), inner, arguments.arena, {region}).unwrap_or(Err(Error::TypeMismatch)), "
        )
    } else {
        String::new()
    };
    write!(
        output,
        "{{ let value = {value}; match __rawr_runtime::object::Coerced::of(&value) {{ Some((inner, tag)) if tag.as_str() == {PROGRAM:?} => Ok::<{rust}, Error>({rust}::program(__rawr_runtime::crossing::Object::new(inner))), {native}_ => Err(Error::TypeMismatch) }} }}"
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
            "{PROGRAM:?} => {{ argument_{local}_made = Box::new({name}::program(__rawr_runtime::crossing::Object::new(inner))); &*argument_{local}_made }}, "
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

/// Whether `object` is a `&mut dyn Trait` input a program's value fills
/// as the trait's stand-in, which goes back to the program after the
/// call ([`render_lent_mutable`]).
pub(super) fn lends_stand_in(object: &Object) -> Result<bool, request::Error> {
    Ok(object.pointer() == Pointer::Mutable && stand_in(object)?.is_some())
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
    // The program's value goes back after the call, with what native
    // code changed in it, through the handle its stand-in holds
    // (`Copied`).
    let (arms, lent_value) = match stand_in(object)? {
        Some(name) => (
            format!(
                "{PROGRAM:?} => {{ let object = __rawr_runtime::crossing::Object::new(inner); argument_{local}_lent = Some(object.lend()); argument_{local}_made = Box::new({name}::program(object)); &mut *argument_{local}_made }}, "
            ),
            format!(
                "\n    #[allow(unused_variables, unused_mut)]\n    let mut argument_{local}_lent: Option<Dynamic> = None;"
            ),
        ),
        None => (String::new(), String::new()),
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
    let mut argument_{local}_held: PlaceHeld<{boxed}>;{lent_value}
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
            "{PROGRAM:?} => Ok({held}::Made(Box::new({name}::program(__rawr_runtime::crossing::Object::new(inner))))), "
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

    /// The stand-in's enum and its hidden trait compile for a trait with
    /// a required, a provided, a `self`-consuming, a lending and a
    /// borrowing method, a text output and a supertrait, and a native
    /// value it holds runs its own methods, overrides included, natively:
    /// made by its generic row or by the row of its tag (D1200.2).
    #[test]
    fn a_native_value_in_a_stand_in_calls_its_own_methods() {
        let method = |name: &str, receiver, inputs: usize, output, provided| {
            Method::new(
                name.into(),
                receiver,
                vec![convert::Type::Unit; inputs].into_boxed_slice(),
                output,
                provided,
            )
        };
        let shape = [
            (
                "    fn area(&self) -> u32 {\n        body\n    }\n",
                method("area", ImplReceiver::Shared, 0, convert::Type::Unit, false),
            ),
            (
                "    fn scaled(&self, input_0: u32) -> u32 {\n        body\n    }\n",
                method("scaled", ImplReceiver::Shared, 1, convert::Type::Unit, true),
            ),
            (
                "    fn boxed(self) -> Boxed<'static> {\n        body\n    }\n",
                method("boxed", ImplReceiver::Owned, 0, convert::Type::Unit, true)
                    .with_generics(
                        Box::from([Box::from("a")]),
                        Box::from([Clause::SelfSized, Clause::SelfOutlives("a".into())]),
                    ),
            ),
            (
                "    fn parts<'rawr>(&'rawr mut self, input_0: &'rawr mut Vec<u32>) -> Parts<'rawr> {\n        body\n    }\n",
                method("parts", ImplReceiver::Mutable, 1, convert::Type::Unit, false),
            ),
            (
                "    fn first(&self) -> &u32 {\n        body\n    }\n",
                method("first", ImplReceiver::Shared, 0, convert::Type::Unit, false),
            ),
            (
                "    fn describe(&self) -> ::std::borrow::Cow<'static, str> {\n        body\n    }\n",
                method(
                    "describe",
                    ImplReceiver::Shared,
                    0,
                    convert::Type::Builtin(convert::Builtin::Text),
                    true,
                ),
            ),
        ];
        let named = [(
            "    fn name(&self) -> String {\n        body\n    }\n",
            method("name", ImplReceiver::Shared, 0, convert::Type::Unit, true),
        )];
        let forwards = |methods: &[(&str, Method)], position| {
            methods
                .iter()
                .map(|(rendered, method)| super::Forward::of(rendered, method, position).unwrap())
                .collect::<Vec<_>>()
        };
        let traits = [
            ("Shape", forwards(&shape, None)),
            ("Named", forwards(&named, Some(0))),
        ];
        assert!(traits
            .iter()
            .all(|(_, forwards)| forwards.iter().all(|forward| forward.native)));
        let held = [super::Held {
            tag: "#square".to_owned(),
            rust: "Square".to_owned(),
            hidden: convert::Type::Unit,
        }];
        let rendered = super::render_native("Shapes", "Shape", &traits, &held, true).unwrap();
        let source = format!("{STAND_IN_PRELUDE}{rendered}{STAND_IN_MAIN}");
        let root =
            std::env::temp_dir().join(format!("rawr-stand-in-native-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("main.rs");
        let executable = root.join("stand_in");
        std::fs::write(&path, &source).unwrap();
        let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let output = std::process::Command::new(compiler)
            .args(["--edition=2024", "-Awarnings"])
            .arg(&path)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{source}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = std::process::Command::new(&executable).output().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), "native ok\n");
    }

    /// An output the program form gives at `'static` where the trait's
    /// borrows the receiver is no native value's: the stand-in holds none.
    #[test]
    fn a_static_output_of_a_borrowed_receiver_holds_no_native_value() {
        let method = Method::new(
            "label".into(),
            ImplReceiver::Shared,
            Box::default(),
            convert::Type::Unit,
            false,
        );
        let rendered = "    fn label(&self) -> &'static str {\n        body\n    }\n";
        assert!(!super::Forward::of(rendered, &method, None).unwrap().native);
    }

    /// What a stand-in's native form names of the runner, and a trait with
    /// a supertrait, its program form and a native type.
    const STAND_IN_PRELUDE: &str = "
pub mod __rawr_runtime {
    pub mod crossing { pub struct Object(pub u32); }
    pub mod scope { pub struct Region<'r>(pub &'r ()); }
}
pub struct Dynamic;
pub struct NativeHandle;
impl Dynamic {
    pub fn try_cast_result<T>(self) -> Result<NativeHandle, ()> { Ok(NativeHandle) }
}
pub struct Arena(pub Option<Box<dyn std::any::Any>>);
impl Arena {
    pub fn take<T: 'static>(&mut self, _: NativeHandle) -> Result<T, Error> {
        self.0.take().and_then(|value| value.downcast().ok()).map(|value| *value).ok_or(Error::TypeMismatch)
    }
}
#[derive(Debug)]
pub enum Error { TypeMismatch }
pub struct Boxed<'a>(pub Box<dyn Shape + 'a>);
pub struct Parts<'a>(pub &'a mut Vec<u32>, pub &'a mut u32);
pub trait Named {
    fn name(&self) -> String { \"shape\".to_owned() }
}
pub trait Shape: Named {
    fn area(&self) -> u32;
    fn scaled(&self, by: u32) -> u32 { self.area() * by }
    fn boxed<'a>(self) -> Boxed<'a> where Self: Sized + 'a { Boxed(Box::new(self)) }
    fn parts<'a>(&'a mut self, held: &'a mut Vec<u32>) -> Parts<'a>;
    fn first(&self) -> &u32;
    fn describe(&self) -> std::borrow::Cow<'_, str> { std::borrow::Cow::Borrowed(\"a shape\") }
}
pub struct ShapesProgram(pub __rawr_runtime::crossing::Object);
impl ShapesProgram {
    pub fn __rawr_area(&self) -> u32 { self.0.0 }
    pub fn __rawr_scaled(&self, input_0: u32) -> u32 { self.0.0 * input_0 }
    pub fn __rawr_boxed<'a>(self) -> Boxed<'static> where Self: Sized + 'a { Boxed(Box::new(Shapes::Program(self))) }
    pub fn __rawr_parts<'rawr>(&'rawr mut self, input_0: &'rawr mut Vec<u32>) -> Parts<'rawr> { Parts(input_0, &mut self.0.0) }
    pub fn __rawr_first(&self) -> &u32 { &self.0.0 }
    pub fn __rawr_describe(&self) -> std::borrow::Cow<'static, str> { std::borrow::Cow::Borrowed(\"a program\") }
    pub fn __rawr_0_name(&self) -> String { \"shape\".to_owned() }
}
pub struct Square(pub u32, pub String);
impl Named for Square {
    fn name(&self) -> String { \"square\".to_owned() }
}
impl Shape for Square {
    fn area(&self) -> u32 { self.0 * self.0 }
    fn scaled(&self, by: u32) -> u32 { self.area() * by + 1 }
    fn parts<'a>(&'a mut self, held: &'a mut Vec<u32>) -> Parts<'a> { held.push(self.0); Parts(held, &mut self.0) }
    fn first(&self) -> &u32 { &self.0 }
    fn describe(&self) -> std::borrow::Cow<'_, str> { std::borrow::Cow::Borrowed(&self.1) }
}
";

    /// Calls of each method of a native value in the stand-in.
    const STAND_IN_MAIN: &str = "
fn main() {
    let mut native = Shapes::native(Square(3, \"three\".to_owned()));
    assert_eq!(native.area(), 9);
    assert_eq!(native.scaled(2), 19);
    assert_eq!(native.name(), \"square\");
    assert_eq!(*native.first(), 3);
    assert_eq!(native.describe(), \"three\");
    let mut held = Vec::new();
    let parts = native.parts(&mut held);
    *parts.1 = 4;
    assert_eq!(parts.0, &[3]);
    assert_eq!(native.area(), 16);
    let boxed = native.boxed();
    assert_eq!(boxed.0.scaled(1), 17);
    assert_eq!(boxed.0.name(), \"square\");
    let program = Shapes::program(__rawr_runtime::crossing::Object(4));
    assert_eq!(program.area(), 4);
    assert_eq!(program.scaled(2), 8);
    assert_eq!(program.name(), \"shape\");
    assert_eq!(program.describe(), \"a program\");
    let mut arena = Arena(Some(Box::new(Square(5, String::new()))));
    let coerced = Shapes::coerced(\"#square\", Dynamic, &mut arena, None).unwrap().unwrap();
    assert_eq!(coerced.area(), 25);
    assert!(Shapes::coerced(\"#circle\", Dynamic, &mut arena, None).is_none());
    println!(\"native ok\");
}
";

    /// A trait whose supertraits are auto traits, as `log::Log: Sync +
    /// Send`, has a stand-in whose native form carries them: its hidden
    /// trait's object is the trait's, so the stand-in implements the trait
    /// (E0277 before).
    #[test]
    fn a_native_stand_in_carries_its_traits_auto_traits() {
        let method = Method::new(
            "area".into(),
            ImplReceiver::Shared,
            Box::default(),
            convert::Type::Unit,
            false,
        );
        let rendered = "    fn area(&self) -> u32 {\n        body\n    }\n";
        let traits = [(
            "Shape",
            vec![super::Forward::of(rendered, &method, None).unwrap()],
        )];
        let held = [super::Held {
            tag: "#square".to_owned(),
            rust: "Square".to_owned(),
            hidden: convert::Type::Unit,
        }];
        let rendered = super::render_native("Shapes", "Shape", &traits, &held, true).unwrap();
        let prelude = "
pub mod __rawr_runtime {
    pub mod crossing { pub struct Object(pub u32); }
    pub mod scope { pub struct Region<'r>(pub &'r ()); }
}
pub struct Dynamic;
pub struct NativeHandle;
impl Dynamic {
    pub fn try_cast_result<T>(self) -> Result<NativeHandle, ()> { Ok(NativeHandle) }
}
pub struct Arena;
impl Arena {
    pub fn take<T: 'static>(&mut self, _: NativeHandle) -> Result<T, Error> { Err(Error::TypeMismatch) }
}
#[derive(Debug)]
pub enum Error { TypeMismatch }
pub trait Shape: Sync + Send {
    fn area(&self) -> u32;
}
pub struct ShapesProgram(pub __rawr_runtime::crossing::Object);
impl ShapesProgram {
    pub fn __rawr_area(&self) -> u32 { self.0.0 }
}
pub struct Square(pub u32);
impl Shape for Square {
    fn area(&self) -> u32 { self.0 * self.0 }
}
fn main() {
    fn shared<T: Shape + 'static>(value: T) -> u32 {
        std::thread::spawn(move || value.area()).join().unwrap()
    }
    assert_eq!(shared(Shapes::native(Square(3))), 9);
    assert_eq!(shared(Shapes::program(__rawr_runtime::crossing::Object(4))), 4);
    println!(\"native ok\");
}
";
        let source = format!("{prelude}{rendered}");
        let root = std::env::temp_dir().join(format!("rawr-stand-in-auto-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("main.rs");
        let executable = root.join("stand_in");
        std::fs::write(&path, &source).unwrap();
        let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let output = std::process::Command::new(compiler)
            .args(["--edition=2024", "-Awarnings"])
            .arg(&path)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{source}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = std::process::Command::new(&executable).output().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "native ok\n");
    }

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
