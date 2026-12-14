//! std's trait impls on rawr's native types, from the std table (D711
//! step 3). An impl is selected as rustc selects one among std's: by the
//! trait and the self type's simplified key, then by matching its header's
//! types and proving its where-clauses the same way. A type std doesn't
//! declare (a program's, a crate's, a parameter) answers through the
//! program's own impls, derives and bounds.
//!
//! [`std_type`] and [`std_definition`] are the binding: which rawr type
//! stands for which std type. They state no signature, impl or arity.

use super::*;
use rawr_runtime::std_table::{self, Written};

/// What an impl's parameters stand for once its header matched.
#[derive(Clone, Debug, Default)]
pub(super) struct Substitution {
    types: BTreeMap<&'static str, Ty>,
    lengths: BTreeMap<&'static str, sequence::Length>,
    /// The parameters at a declaration's defaulted allocator, as `A` of
    /// `Vec<T, A>`, which rawr's types leave the default's: `Global`,
    /// which every bound on it holds of (`A: Clone`).
    allocators: Vec<&'static str>,
}

/// An impl the solver selected.
#[derive(Clone, Debug)]
pub(super) struct Selected {
    pub(super) line: std_table::Impl,
    substitution: Substitution,
}

/// Why no impl holds: the innermost self type and trait argument an impl
/// needed, as rustc's E0277 names them.
pub(super) type Unmet = (Ty, Option<Ty>);

/// How deep where-clauses are proven before giving up, as rustc's
/// recursion limit does.
pub(super) const DEPTH: usize = 16;

/// The std definition the native type `ty` stands for, with its type
/// arguments: `alloc::string::String`, `alloc::vec::Vec` of a `Vec<T>`,
/// `i64`. `None` for a type std
/// doesn't declare, and for a literal whose kind is still to be inferred.
pub(super) fn std_definition(ty: &Ty) -> Option<(&'static str, Vec<Ty>)> {
    let one = |ty: &Ty| vec![ty.clone()];
    Some(match ty {
        Ty::Bool => ("bool", Vec::new()),
        Ty::Char => ("char", Vec::new()),
        Ty::Int(Int::Var(_)) | Ty::Float(Float::Var(_)) => return None,
        Ty::Int(kind) => (kind.name(), Vec::new()),
        Ty::Float(Float::F32) => ("f32", Vec::new()),
        Ty::Float(_) => ("f64", Vec::new()),
        Ty::String => ("alloc::string::String", Vec::new()),
        Ty::Array {
            element,
            kind: sequence::Kind::Vec,
        } => ("alloc::vec::Vec", one(element)),
        Ty::Array {
            element,
            kind: sequence::Kind::Deque,
        } => ("alloc::collections::vec_deque::VecDeque", one(element)),
        Ty::Option(inner) => ("core::option::Option", one(inner)),
        Ty::Result(ok, error) => (
            "core::result::Result",
            vec![(**ok).clone(), (**error).clone()],
        ),
        Ty::Boxed(inner) => ("alloc::boxed::Box", one(inner)),
        Ty::Counted(counter, inner) => (counter.std_paths().0, one(inner)),
        Ty::Weak(counter, inner) => (counter.std_paths().1, one(inner)),
        Ty::Keyed(kind, arguments) => (
            match kind {
                Keyed::HashMap => "std::collections::hash::map::HashMap",
                Keyed::HashSet => "std::collections::hash::set::HashSet",
                Keyed::BTreeMap => "alloc::collections::btree::map::BTreeMap",
                Keyed::BTreeSet => "alloc::collections::btree::set::BTreeSet",
            },
            arguments.to_vec(),
        ),
        Ty::Reverse(inner) => ("core::cmp::Reverse", one(inner)),
        Ty::Cow(borrowed) => (cow::DEFINITION, one(borrowed)),
        Ty::Cell(CellKind::RefCell, inner) => ("core::cell::RefCell", one(inner)),
        Ty::Cell(CellKind::Cell, inner) => ("core::cell::Cell", one(inner)),
        Ty::Cell(CellKind::Mutex, inner) => ("std::sync::poison::mutex::Mutex", one(inner)),
        Ty::Thread(kind, inner) => match kind.definition()? {
            (definition, true) => (definition, one(inner)),
            (definition, false) => (definition, Vec::new()),
        },
        Ty::Ordering => ("core::cmp::Ordering", Vec::new()),
        // `format_args!`'s value, as log's `__private_api::log` takes it,
        // which an error names (`Ty::spelled`).
        Ty::Arguments => ("core::fmt::Arguments", Vec::new()),
        Ty::Time(Time::Duration) => ("core::time::Duration", Vec::new()),
        Ty::Time(Time::Instant) => ("std::time::Instant", Vec::new()),
        Ty::ParseError(error) => (error.definition(), Vec::new()),
        Ty::Range(inner) => ("core::ops::range::Range", one(inner)),
        Ty::InclusiveOf(inner) => ("core::ops::range::RangeInclusive", one(inner)),
        Ty::InclusiveRange(kind) => ("core::ops::range::RangeInclusive", vec![Ty::Int(*kind)]),
        Ty::FloatRange => (
            "core::ops::range::RangeInclusive",
            vec![Ty::Float(Float::F64)],
        ),
        Ty::OpenRange(rawr_runtime::std_value::range::Open::Full, _) => (
            rawr_runtime::std_value::range::Open::Full.definition(),
            Vec::new(),
        ),
        Ty::OpenRange(open, element) => (open.definition(), one(element)),
        _ => return None,
    })
}

/// The native type that stands for the std definition `definition` with
/// `arguments`: the inverse of [`std_definition`].
pub(super) fn std_type(definition: &str, arguments: &[Ty]) -> Option<Ty> {
    let first = || arguments.first().cloned().map(Box::new);
    if let Some(kind) = Int::named(definition) {
        return Some(Ty::Int(kind));
    }
    Some(match definition {
        "bool" => Ty::Bool,
        "char" => Ty::Char,
        "f32" => Ty::Float(Float::F32),
        "f64" => Ty::Float(Float::F64),
        "alloc::string::String" => Ty::String,
        "alloc::vec::Vec" => Ty::Array {
            element: first()?,
            kind: sequence::Kind::Vec,
        },
        "alloc::collections::vec_deque::VecDeque" => Ty::Array {
            element: first()?,
            kind: sequence::Kind::Deque,
        },
        "core::option::Option" => Ty::Option(first()?),
        "core::result::Result" => Ty::Result(first()?, Box::new(arguments.get(1)?.clone())),
        "alloc::boxed::Box" => Ty::Boxed(first()?),
        "alloc::rcs::rc::Rc" => Ty::Counted(Counter::Rc, first()?),
        "alloc::rcs::arc::Arc" => Ty::Counted(Counter::Arc, first()?),
        "alloc::rcs::rc::Weak" => Ty::Weak(Counter::Rc, first()?),
        "alloc::rcs::arc::Weak" => Ty::Weak(Counter::Arc, first()?),

        "std::collections::hash::map::HashMap" => {
            Ty::Keyed(Keyed::HashMap, arguments.get(..2)?.into())
        }
        "alloc::collections::btree::map::BTreeMap" => {
            Ty::Keyed(Keyed::BTreeMap, arguments.get(..2)?.into())
        }
        "std::collections::hash::set::HashSet" => {
            Ty::Keyed(Keyed::HashSet, arguments.get(..1)?.into())
        }
        "alloc::collections::btree::set::BTreeSet" => {
            Ty::Keyed(Keyed::BTreeSet, arguments.get(..1)?.into())
        }
        "core::cmp::Reverse" => Ty::Reverse(first()?),
        cow::DEFINITION => Ty::Cow(first()?),
        "core::cell::RefCell" => Ty::Cell(CellKind::RefCell, first()?),
        "core::cell::Cell" => Ty::Cell(CellKind::Cell, first()?),
        "core::cmp::Ordering" => Ty::Ordering,
        "core::time::Duration" => Ty::Time(Time::Duration),
        "std::time::Instant" => Ty::Time(Time::Instant),
        "core::num::error::ParseIntError" => Ty::ParseError(ParseError::Int),
        "core::num::float_parse::ParseFloatError" => Ty::ParseError(ParseError::Float),
        "core::str::error::ParseBoolError" => Ty::ParseError(ParseError::Bool),
        "core::char::convert::ParseCharError" => Ty::ParseError(ParseError::Char),
        "alloc::string::FromUtf8Error" => Ty::ParseError(ParseError::Utf8),
        "core::num::error::TryFromIntError" => Ty::ParseError(ParseError::TryFromInt),
        "core::ops::range::Range" => Ty::Range(first()?),
        "core::ops::range::RangeInclusive" => match arguments.first()? {
            Ty::Int(kind) => Ty::InclusiveRange(*kind),
            Ty::Float(_) => Ty::FloatRange,
            element => Ty::InclusiveOf(Box::new(element.clone())),
        },
        "core::ops::range::RangeFrom" => {
            Ty::OpenRange(rawr_runtime::std_value::range::Open::From, first()?)
        }
        "core::ops::range::RangeTo" => {
            Ty::OpenRange(rawr_runtime::std_value::range::Open::To, first()?)
        }
        "core::ops::range::RangeToInclusive" => {
            Ty::OpenRange(rawr_runtime::std_value::range::Open::ToInclusive, first()?)
        }
        "core::ops::range::RangeFull" => Ty::OpenRange(
            rawr_runtime::std_value::range::Open::Full,
            Box::new(Ty::Unit),
        ),
        _ => return None,
    })
}

/// The name the program knows a std trait's definition by: `PartialEq`,
/// `std::io::Write` (`std_trait::known`).
fn trait_name(definition: &str) -> &str {
    rawr_resolve::std_trait::known(definition)
}

/// What the solver asks of the program being lowered: the parser itself,
/// which binds what is still to be inferred, or a [`Probe`] of it, which
/// only asks.
pub(super) trait Solve {
    fn resolved(&self, ty: &Ty) -> Ty;
    /// Whether two types are one, binding what is still to be inferred.
    fn unify(&mut self, expected: &Ty, actual: &Ty) -> bool;
    fn checkpoint(&mut self) -> Option<Checkpoint>;
    fn rollback(&mut self, checkpoint: Option<Checkpoint>);
    fn commit(&mut self, checkpoint: Option<Checkpoint>);
    /// A type to be inferred, for an impl parameter nothing bound.
    fn fresh(&mut self) -> Option<Ty>;
    /// Whether a type std doesn't declare implements the trait `name` with
    /// `arguments`: by its impl, derive or bound.
    fn program_implements(&mut self, ty: &Ty, name: &str, arguments: &[Ty]) -> bool;
}

impl Solve for Parser<'_> {
    fn resolved(&self, ty: &Ty) -> Ty {
        self.inference.resolve(ty)
    }

    fn unify(&mut self, expected: &Ty, actual: &Ty) -> bool {
        self.unify_type(expected, actual)
    }

    fn checkpoint(&mut self) -> Option<Checkpoint> {
        Some(self.inference.checkpoint())
    }

    fn rollback(&mut self, checkpoint: Option<Checkpoint>) {
        if let Some(checkpoint) = checkpoint {
            self.inference.rollback(checkpoint);
        }
    }

    fn commit(&mut self, checkpoint: Option<Checkpoint>) {
        if let Some(checkpoint) = checkpoint {
            self.inference.commit(checkpoint);
        }
    }

    fn fresh(&mut self) -> Option<Ty> {
        Some(self.inference.fresh())
    }

    fn program_implements(&mut self, ty: &Ty, name: &str, arguments: &[Ty]) -> bool {
        match capability::Kind::from_derive(name) {
            Some(kind) => self.type_provides(ty, kind),
            None => self.type_implements_with(ty, name, arguments),
        }
    }
}

/// A question to the solver from where nothing may be bound: a type still
/// to be inferred matches what it may become.
pub(super) struct Probe<'a, 'p>(pub(super) &'a Parser<'p>);

impl Solve for Probe<'_, '_> {
    fn resolved(&self, ty: &Ty) -> Ty {
        self.0.inference.resolve(ty)
    }

    fn unify(&mut self, expected: &Ty, actual: &Ty) -> bool {
        let (expected, actual) = (self.resolved(expected), self.resolved(actual));
        expected == actual
            || matches!(
                (&expected, &actual),
                (Ty::Infer(_), _)
                    | (_, Ty::Infer(_))
                    | (Ty::Int(Int::Var(_)), Ty::Int(_))
                    | (Ty::Int(_), Ty::Int(Int::Var(_)))
                    | (Ty::Float(Float::Var(_)), Ty::Float(_))
                    | (Ty::Float(_), Ty::Float(Float::Var(_)))
            )
    }

    fn checkpoint(&mut self) -> Option<Checkpoint> {
        None
    }

    fn rollback(&mut self, _: Option<Checkpoint>) {}

    fn commit(&mut self, _: Option<Checkpoint>) {}

    fn fresh(&mut self) -> Option<Ty> {
        None
    }

    fn program_implements(&mut self, ty: &Ty, name: &str, _: &[Ty]) -> bool {
        match capability::Kind::from_derive(name) {
            Some(kind) => self.0.type_provides(ty, kind),
            None => self.0.type_implements(ty, name),
        }
    }
}

/// Whether std's table states `ty`'s impl of the std trait `capability`.
/// rustc makes `Clone` and `Copy` of a tuple itself, and the table writes
/// the lengths of std's per-length `Default` impls for arrays as their
/// anonymous constants.
pub(super) fn states(ty: &Ty, capability: capability::Kind) -> bool {
    match ty {
        Ty::Unit | Ty::Tuple(_) => {
            !matches!(capability, capability::Kind::Clone | capability::Kind::Copy)
        }
        Ty::Array {
            kind: sequence::Kind::Array(_),
            ..
        } => capability != capability::Kind::Default,
        _ => true,
    }
}

/// Whether std declares `ty`, a resolved type, so that std's table states
/// its impls of std's traits.
pub(super) fn declares(ty: &Ty) -> bool {
    match ty {
        Ty::UnsizedStr
        | Ty::Str
        | Ty::Reference { .. }
        | Ty::Array { .. }
        | Ty::Unit
        | Ty::Tuple(_)
        | Ty::Never => true,
        ty => std_definition(ty).is_some(),
    }
}

/// The simplified keys `impls.tsv` files `side`'s impls under, as rustc's
/// simplified type: `None` for a type std doesn't declare.
fn keys(solver: &impl Solve, side: &Ty) -> Option<Vec<&'static str>> {
    Some(match solver.resolved(side) {
        Ty::UnsizedStr => vec!["str"],
        Ty::Str | Ty::Reference { mutable: false, .. } => vec!["&"],
        Ty::Reference { mutable: true, .. } => vec!["&mut"],
        Ty::Array { kind, .. } => vec![match kind {
            sequence::Kind::Array(_) => "[;]",
            sequence::Kind::Vec => "alloc::vec::Vec",
            sequence::Kind::Slice => "[]",
            sequence::Kind::Deque => "alloc::collections::vec_deque::VecDeque",
        }],
        Ty::Unit | Ty::Tuple(_) => vec!["()"],
        Ty::Never => vec!["!"],
        ty => vec![std_definition(&ty)?.0],
    })
}

/// The impl of the std trait `trait_` (its definition) for `side` that
/// takes `arguments`, as rustc selects it: the first whose header matches
/// and whose where-clauses hold, its matching kept. `strict` proves a
/// program type's comparison by its impl or derive; else it takes its own
/// type, and the use checks it after.
pub(super) fn select(
    solver: &mut impl Solve,
    trait_: &str,
    side: &Ty,
    arguments: &[Ty],
    strict: bool,
    depth: usize,
) -> Result<Selected, Unmet> {
    let unmet = || (side.clone(), arguments.first().cloned());
    if depth > DEPTH {
        return Err(unmet());
    }
    // A type std doesn't declare has only std's blanket impls.
    let mut keys = keys(solver, side).unwrap_or_default();
    keys.push("_");
    let mut deepest = None;
    for key in keys {
        for line in std_table::impls(trait_, key) {
            let checkpoint = solver.checkpoint();
            match try_impl(solver, line, side, arguments, strict, depth) {
                Ok(substitution) => {
                    solver.commit(checkpoint);
                    return Ok(Selected { line, substitution });
                }
                Err(inner) => {
                    solver.rollback(checkpoint);
                    if deepest.is_none() {
                        deepest = inner;
                    }
                }
            }
        }
    }
    Err(deepest.unwrap_or_else(unmet))
}

/// How many of std's impls of `trait_` have a self type `side` matches.
fn candidates(solver: &mut impl Solve, trait_: &str, side: &Ty) -> usize {
    let mut keys = keys(solver, side).unwrap_or_default();
    keys.push("_");
    let mut count = 0;
    for key in keys {
        for line in std_table::impls(trait_, key) {
            let checkpoint = solver.checkpoint();
            let parameters = line.generics().collect::<Vec<_>>();
            if bind(
                solver,
                &std_table::written(line.self_ty),
                side,
                &parameters,
                &mut Substitution::default(),
            ) {
                count += 1;
            }
            solver.rollback(checkpoint);
        }
    }
    count
}

/// `line`'s header matched against `side` and `arguments`, and its
/// where-clauses proven: its substitution, else the innermost unmet clause
/// (`None` when the header didn't match).
fn try_impl(
    solver: &mut impl Solve,
    line: std_table::Impl,
    side: &Ty,
    arguments: &[Ty],
    strict: bool,
    depth: usize,
) -> Result<Substitution, Option<Unmet>> {
    let parameters = line.generics().collect::<Vec<_>>();
    let mut substitution = Substitution::default();
    let written = line.arguments();
    if written.len() < arguments.len()
        || !bind(
            solver,
            &std_table::written(line.self_ty),
            side,
            &parameters,
            &mut substitution,
        )
    {
        return Err(None);
    }
    for (pattern, argument) in written.iter().zip(arguments) {
        if !bind(
            solver,
            &std_table::written(pattern),
            argument,
            &parameters,
            &mut substitution,
        ) {
            return Err(None);
        }
    }
    for (subject, bounds) in line.wheres() {
        if substitution.allocators.contains(&subject.trim()) {
            continue;
        }
        let Some(subject) = instantiate(
            solver,
            &std_table::written(subject),
            &parameters,
            &substitution,
        ) else {
            // A clause on a type rawr has none of (`[T]: ToOwned`).
            continue;
        };
        for bound in std_table::split_bounds(bounds) {
            let Written::Path {
                path, arguments, ..
            } = std_table::written(bound)
            else {
                continue;
            };
            let Some(definition) = std_table::definition_of(path) else {
                continue;
            };
            let Some(arguments) = arguments
                .iter()
                .map(|argument| instantiate(solver, argument, &parameters, &substitution))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            holds(solver, definition, &subject, &arguments, strict, depth + 1).map_err(Some)?;
        }
    }
    Ok(substitution)
}

/// Whether `side` implements the std trait `trait_` with `arguments`: by
/// std's impls for a type std declares, else by the program's.
pub(super) fn holds(
    solver: &mut impl Solve,
    trait_: &str,
    side: &Ty,
    arguments: &[Ty],
    strict: bool,
    depth: usize,
) -> Result<(), Unmet> {
    let filled;
    let arguments = match with_defaults(solver, trait_, side, arguments) {
        Some(arguments) => {
            filled = arguments;
            &filled[..]
        }
        None => arguments,
    };
    let ty = solver.resolved(side);
    let name = trait_name(trait_);
    // A tuple's `Clone` is rustc's own, which the table doesn't state: it
    // holds as its members' do, as `K: Clone` of `HashMap<(i64, i64), char>`'s
    // `Clone` needs.
    let stated = capability::Kind::from_derive(name).is_none_or(|kind| states(&ty, kind));
    if stated && keys(solver, side).is_some() {
        return select(solver, trait_, side, arguments, strict, depth).map(|_| ());
    }
    let unmet = || (side.clone(), arguments.first().cloned());
    // A literal of a kind still to be inferred: the kind rawr runs it as
    // stands for every kind it may take, and binds nothing.
    if strict && let Ty::Int(Int::Var(_)) | Ty::Float(Float::Var(_)) = ty {
        let standing = match ty {
            Ty::Int(_) => Ty::Int(Int::I64),
            _ => Ty::Float(Float::F64),
        };
        let arguments = arguments
            .iter()
            .map(|argument| {
                if solver.resolved(argument) == ty {
                    standing.clone()
                } else {
                    argument.clone()
                }
            })
            .collect::<Vec<_>>();
        let checkpoint = solver.checkpoint();
        let selected = select(solver, trait_, &standing, &arguments, strict, depth);
        solver.rollback(checkpoint);
        return selected.map(|_| ()).map_err(|_| unmet());
    }
    let types = arguments
        .iter()
        .map(|argument| (*argument != Ty::UnsizedStr).then(|| argument.clone()))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(unmet)?;
    // A comparison of a type std doesn't declare takes its own type: a
    // derive's, a builtin's, a parameter's bound by `T: PartialEq`.
    if matches!(name, "PartialEq" | "PartialOrd")
        && let [argument] = &types[..]
        && !solver.unify(&ty, argument)
    {
        return Err(unmet());
    }
    if !strict || solver.program_implements(&ty, name, &types) {
        Ok(())
    } else {
        Err(unmet())
    }
}

/// `arguments` of the std trait `trait_` with the defaults of those it
/// leaves out: `PartialEq` is `PartialEq<Self>`. `None` when none is left
/// out.
fn with_defaults(
    solver: &mut impl Solve,
    trait_: &str,
    side: &Ty,
    arguments: &[Ty],
) -> Option<Vec<Ty>> {
    let parameters = std_table::item(trait_)?
        .generics()
        .filter(|parameter| {
            parameter.kind == std_table::ParameterKind::Type
                && parameter.stability == std_table::Stability::Stable
        })
        .collect::<Vec<_>>();
    if parameters.len() <= arguments.len() {
        return None;
    }
    let mut filled = arguments.to_vec();
    for parameter in &parameters[arguments.len()..] {
        filled.push(match parameter.default? {
            "Self" => side.clone(),
            default => instantiate(
                solver,
                &std_table::written(default),
                &[],
                &Substitution::default(),
            )?,
        });
    }
    Some(filled)
}

/// Match the std type `pattern` against `side`, binding `parameters` in
/// `substitution`; a type still to be inferred is bound as it unifies.
fn bind(
    solver: &mut impl Solve,
    pattern: &Written,
    side: &Ty,
    parameters: &[&'static str],
    substitution: &mut Substitution,
) -> bool {
    // `str` binds only a parameter or `str`.
    let ty = Some(solver.resolved(side)).filter(|ty| *ty != Ty::UnsizedStr);
    match pattern {
        Written::Path {
            path, arguments, ..
        } if arguments.is_empty() && parameters.contains(path) => {
            match substitution.types.get(path).cloned() {
                None => {
                    let bound = match ty {
                        Some(ty) => ty,
                        None => Ty::UnsizedStr,
                    };
                    substitution.types.insert(path, bound);
                    true
                }
                Some(Ty::UnsizedStr) => ty.is_none(),
                Some(bound) => ty.is_some_and(|ty| solver.unify(&bound, &ty)),
            }
        }
        Written::Reference { mutable, target } => match ty {
            Some(Ty::Str) if !mutable => {
                bind(solver, target, &Ty::UnsizedStr, parameters, substitution)
            }
            Some(Ty::Reference {
                mutable: given,
                target: referent,
            }) if given == *mutable => bind(solver, target, &referent, parameters, substitution),
            _ => false,
        },
        Written::Slice(element) => match ty {
            Some(Ty::Array {
                element: given,
                kind: sequence::Kind::Slice,
            }) => bind(solver, element, &given, parameters, substitution),
            // A type still to be inferred, as `Cow::from`'s `B`, becomes a
            // slice of an element to be inferred.
            Some(ty @ Ty::Infer(_)) => solver.fresh().is_some_and(|given| {
                let slice = Ty::Array {
                    element: Box::new(given.clone()),
                    kind: sequence::Kind::Slice,
                };
                solver.unify(&slice, &ty) && bind(solver, element, &given, parameters, substitution)
            }),
            _ => false,
        },
        Written::Array(element, length) => match ty {
            Some(Ty::Array {
                element: given,
                kind: sequence::Kind::Array(given_length),
            }) => {
                let fits = match substitution.lengths.get(length) {
                    Some(bound) => *bound == given_length,
                    None if parameters
                        .iter()
                        .any(|parameter| parameter.strip_prefix("const:") == Some(*length)) =>
                    {
                        substitution.lengths.insert(length, given_length);
                        true
                    }
                    None => length.parse::<usize>().ok() == given_length.fixed(),
                };
                fits && bind(solver, element, &given, parameters, substitution)
            }
            _ => false,
        },
        Written::Tuple(members) => match ty {
            Some(Ty::Unit) => members.is_empty(),
            Some(Ty::Tuple(given)) if given.len() == members.len() => members
                .iter()
                .zip(given.iter())
                .all(|(member, given)| bind(solver, member, given, parameters, substitution)),
            _ => false,
        },
        Written::Never => matches!(ty, Some(Ty::Never)),
        Written::Path {
            path, arguments, ..
        } => {
            let Some(definition) = std_table::definition_of(path) else {
                return false;
            };
            if definition == "str" {
                // A type still to be inferred becomes `str`.
                return match ty {
                    None => true,
                    Some(ty @ Ty::Infer(_)) => solver.unify(&Ty::UnsizedStr, &ty),
                    Some(_) => false,
                };
            }
            let Some(ty) = ty else {
                return false;
            };
            // A literal still to be inferred takes a primitive's kind.
            if let Ty::Int(Int::Var(_)) | Ty::Float(Float::Var(_)) | Ty::Infer(_) = ty {
                return match std_type(definition, &[]) {
                    Some(primitive) if arguments.is_empty() => solver.unify(&primitive, &ty),
                    _ => false,
                };
            }
            // A type Rawr's std holds as another's value is each std type
            // it stands for: `PathBuf` is also the `Path` a borrow of it
            // lends (#1675).
            if let Ty::Host { proof, .. } = &ty {
                return arguments.is_empty()
                    && rawr_runtime::std_facade::held_forms(&proof.definition.path())
                        .into_iter()
                        .filter_map(std_table::definition_of)
                        .any(|form| form == definition);
            }
            let Some((given, given_arguments)) = std_definition(&ty) else {
                return false;
            };
            // Rawr's `Vec<T>` binds a declaration's `Vec<T, A>`: the
            // allocator is the default's, which binds nothing.
            if given != definition {
                return false;
            }
            for argument in arguments.iter().skip(given_arguments.len()) {
                if let Written::Path { path, .. } = argument
                    && parameters.contains(path)
                {
                    substitution.allocators.push(path);
                }
            }
            arguments
                .iter()
                .zip(given_arguments)
                .all(|(argument, given)| bind(solver, argument, &given, parameters, substitution))
        }
        Written::Other(_) => false,
    }
}

/// The std type `pattern` with `substitution`'s types for its
/// `parameters`: `None` when it names a type rawr has none of. A parameter
/// nothing bound is a fresh type, to be inferred.
fn instantiate<S: Solve>(
    solver: &mut S,
    pattern: &Written,
    parameters: &[&'static str],
    substitution: &Substitution,
) -> Option<Ty> {
    let ty = |solver: &mut S, pattern| instantiate_ty(solver, pattern, parameters, substitution);
    Some(match pattern {
        Written::Path {
            path, arguments, ..
        } if arguments.is_empty() && parameters.contains(path) => {
            match substitution.types.get(path) {
                Some(bound) => bound.clone(),
                None => solver.fresh()?,
            }
        }
        Written::Reference { mutable, target } => {
            match instantiate(solver, target, parameters, substitution)? {
                Ty::UnsizedStr if !mutable => Ty::Str,
                Ty::UnsizedStr => return None,
                target => Ty::Reference {
                    mutable: *mutable,
                    target: Box::new(target),
                },
            }
        }
        Written::Slice(element) => Ty::Array {
            element: Box::new(ty(solver, element)?),
            kind: sequence::Kind::Slice,
        },
        Written::Array(element, length) => {
            let length = match substitution.lengths.get(length) {
                Some(length) => length.clone(),
                None => sequence::Length::Fixed(length.parse().ok()?),
            };
            Ty::Array {
                element: Box::new(ty(solver, element)?),
                kind: sequence::Kind::Array(length),
            }
        }
        Written::Tuple(members) if members.is_empty() => Ty::Unit,
        Written::Tuple(members) => Ty::Tuple(
            members
                .iter()
                .map(|member| ty(solver, member))
                .collect::<Option<_>>()?,
        ),
        Written::Never => Ty::Never,
        Written::Path {
            path, arguments, ..
        } => {
            let definition = std_table::definition_of(path)?;
            if definition == "str" {
                return Some(Ty::UnsizedStr);
            }
            let arguments = arguments
                .iter()
                .map(|argument| ty(solver, argument))
                .collect::<Option<Vec<_>>>()?;
            std_type(definition, &arguments)?
        }
        Written::Other(_) => return None,
    })
}

fn instantiate_ty(
    solver: &mut impl Solve,
    pattern: &Written,
    parameters: &[&'static str],
    substitution: &Substitution,
) -> Option<Ty> {
    instantiate(solver, pattern, parameters, substitution)
}

/// The associated type `name` of a selected impl: `str` for `Target` of
/// `impl Deref for String`.
pub(super) fn associated(solver: &mut impl Solve, selected: &Selected, name: &str) -> Option<Ty> {
    let parameters = selected.line.generics().collect::<Vec<_>>();
    let written = std_table::written(selected.line.associated(name)?);
    instantiate(solver, &written, &parameters, &selected.substitution)
}

impl Parser<'_> {
    /// Whether `side` is a type std declares, whose impls are std's.
    pub(super) fn std_declared(&self, side: &Ty) -> bool {
        keys(&Probe(self), side).is_some()
    }

    /// The `PartialEq` impl `lhs == rhs` selects from std's (D711 step 3):
    /// `Own` when it takes the left operand's type, `Between` when it
    /// compares two types, or the innermost two types an impl needed.
    pub(super) fn std_partial_eq(&mut self, lhs: &Ty, rhs: &Ty) -> Result<PartialEqImpl, (Ty, Ty)> {
        let resolve = |this: &Self, side: &Ty| this.inference.resolve(side);
        let (lhs, rhs) = (resolve(self, lhs), resolve(self, rhs));
        // A right operand still to be inferred takes the left's type.
        if matches!(rhs, Ty::Infer(_) | Ty::Unknown | Ty::Never) {
            return Ok(PartialEqImpl::Own);
        }
        // A scalar compares as a builtin operator, which takes its own type
        // (rustc's E0308 otherwise), as does a type std doesn't declare,
        // whose comparison the use checks.
        let scalar = |side: &Ty| matches!(side, Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char);
        if scalar(&lhs) || keys(self, &lhs).is_none() {
            return Ok(PartialEqImpl::Own);
        }
        // One impl for the left operand's type fixes the right's, as
        // rustc's inference does before it checks the right operand
        // (`Option<T>`'s, a tuple's): it takes its own type.
        if candidates(self, "core::cmp::PartialEq", &lhs) == 1 {
            return Ok(PartialEqImpl::Own);
        }
        match select(
            self,
            "core::cmp::PartialEq",
            &lhs,
            std::slice::from_ref(&rhs),
            false,
            0,
        ) {
            // An impl that compared two values of one type is its own.
            Ok(_) if resolve(self, &lhs) == resolve(self, &rhs) => Ok(PartialEqImpl::Own),
            Ok(_) => Ok(PartialEqImpl::Between),
            Err((inner, argument)) => Err((inner, argument.unwrap_or(rhs))),
        }
    }

    /// Whether a value of `ty` has std's `PartialOrd` (`partial`) or `Ord`
    /// with its own type, from std's impls (D711 step 3).
    pub(super) fn std_ordered(&self, ty: &Ty, partial: bool) -> bool {
        let trait_ = if partial {
            "core::cmp::PartialOrd"
        } else {
            "core::cmp::Ord"
        };
        let side = self.inference.resolve(ty);
        let arguments = if partial {
            vec![side.clone()]
        } else {
            Vec::new()
        };
        holds(&mut Probe(self), trait_, &side, &arguments, true, 0).is_ok()
    }
}

impl Parser<'_> {
    /// Whether std has `impl From<source> for target` (D711 step 3), its
    /// where-clauses proven; nothing is bound.
    pub(super) fn std_from(&mut self, target: &Ty, source: &Ty) -> bool {
        let checkpoint = self.inference.checkpoint();
        let target = self.inference.resolve(target);
        let source = self.inference.resolve(source);
        let holds = select(self, "core::convert::From", &target, &[source], true, 0).is_ok();
        self.inference.rollback(checkpoint);
        holds
    }
}

/// How rawr runs std's `impl From<source> for target`, both resolved
/// (D711's execution mapping): the value as it is, where the two types
/// have one runtime form, or a prelude op. `None` when rawr doesn't run it
/// yet. Which impls exist is the table's to say.
pub(super) fn runs_from(target: &Ty, source: &Ty) -> Option<Option<PreludeOp>> {
    let text = |ty: &Ty| matches!(ty, Ty::String | Ty::Str);
    // A text, or a reference to one: `&str`, `String`, `&String`.
    let text_value = |ty: &Ty| match ty {
        Ty::Reference { target, .. } => text(target),
        ty => text(ty),
    };
    // A sequence, or a reference to one: `[T; N]`, `&[T]`, `&Vec<T>`.
    // Every sequence is an array at runtime, and a reference its value.
    let sequence = |ty: &Ty| match ty {
        Ty::Reference { target, .. } => matches!(**target, Ty::Array { .. }),
        ty => matches!(ty, Ty::Array { .. }),
    };
    // One runtime form: a literal of a kind still to be inferred takes the
    // kind the impl names.
    // A `str` is the text a `&str`, a `String` and a `Box<str>` hold.
    let same = |a: &Ty, b: &Ty| {
        a == b
            || matches!(
                (a, b),
                (Ty::Int(_), Ty::Int(_)) | (Ty::Float(_), Ty::Float(_))
            )
            || matches!(a, Ty::Array { .. }) && sequence(b)
            || *a == Ty::UnsizedStr && (text_value(b) || *b == Ty::Boxed(Box::new(Ty::UnsizedStr)))
    };
    match (target, source) {
        _ if target == source => Some(None),
        (Ty::String, Ty::Str) => Some(None),
        (Ty::String, Ty::Reference { target, .. }) if text(target) => Some(None),
        // Every integer is an `i64` at runtime, and std's `From`s among
        // them only widen.
        (Ty::Int(_), Ty::Int(_)) => Some(None),
        // An `f32` is an `f64` rounded at runtime.
        (Ty::Float(Float::F64), Ty::Float(_)) => Some(None),
        // `u32::from(c)` is the char's scalar value, and `char::from(b)`
        // the char of a byte's.
        (Ty::Int(_), Ty::Char) => Some(Some(PreludeOp::IntFromChar)),
        (Ty::Char, Ty::Int(_)) => Some(Some(PreludeOp::CharFromByte)),
        // A text's bytes are an array of integers at runtime.
        (Ty::Array { .. }, source) if text_value(source) => Some(Some(PreludeOp::StrBytes)),
        (Ty::Array { .. }, source) if sequence(source) => Some(None),
        // A `Cow` of a reference borrows it, and of a value owns it.
        (Ty::Cow(_), Ty::Str | Ty::Reference { .. }) => Some(Some(PreludeOp::CowBorrowed)),
        (Ty::Cow(_), _) => Some(Some(PreludeOp::CowOwned)),
        // A box is its value at runtime, and an `Rc` or `Arc` a new
        // allocation of it.
        (Ty::Boxed(inner), source) if same(inner, source) => Some(None),
        (Ty::Counted(_, inner), source) if same(inner, source) => Some(Some(PreludeOp::CountedNew)),
        _ => {
            let (to, from) = (builtin_code(target)?, builtin_code(source)?);
            BUILTIN_CONVERSIONS
                .iter()
                .find(|(target, source, _)| *target == to && *source == from)
                .map(|(.., op)| Some(*op))
        }
    }
}

impl Parser<'_> {
    /// How rawr runs `target::from(source)` when std has that impl
    /// (`runs_from`).
    pub(super) fn std_conversion(&mut self, target: &Ty, source: &Ty) -> Option<Option<PreludeOp>> {
        self.settle_conversion(target, source);
        let (target, source) = (
            self.inference.resolve(target),
            self.inference.resolve(source),
        );
        if !self.std_from(&target, &source) {
            return None;
        }
        runs_from(&target, &source)
    }

    /// The types std's impl of `From<source>` for `target` names, which
    /// rustc's selection of it gives what the two leave open: `(0.1, 0.2)`
    /// into `(f32, f32)` is the reflexive impl's, so a pair of `f32`s, and
    /// `VecDeque::from(tasks)` is a `VecDeque<Task>`. A lone literal or an
    /// unknown target is left to the use: many impls take a literal, and
    /// rustc's fallback chooses among them.
    pub(super) fn settle_conversion(&mut self, target: &Ty, source: &Ty) {
        let (target, source) = (
            self.inference.resolve(target),
            self.inference.resolve(source),
        );
        if is_unsettled(&source)
            || is_unsettled(&target)
            || !(contains_unsettled(&source) || contains_unsettled(&target))
        {
            return;
        }
        let checkpoint = self.inference.checkpoint();
        if select(self, "core::convert::From", &target, &[source], true, 0).is_ok() {
            self.inference.commit(checkpoint);
        } else {
            self.inference.rollback(checkpoint);
        }
    }

    /// rawr's not-yet error (D712.1) for a conversion std has and rawr
    /// doesn't run: `From<u8> for f64`.
    pub(super) fn conversion_not_yet(
        &mut self,
        target: &Ty,
        source: &Ty,
        reference: Span,
    ) -> Option<Error> {
        self.settle_conversion(target, source);
        let (target, source) = (
            self.inference.resolve(target),
            self.inference.resolve(source),
        );
        (self.std_from(&target, &source) && runs_from(&target, &source).is_none()).then(|| {
            Error::NotYet {
                path: format!(
                    "impl From<{}> for {}",
                    source.name(&self.models),
                    target.name(&self.models)
                )
                .into(),
                reference,
            }
        })
    }
}

/// Whether std's `Deref` for the std type Rawr's std holds as the facade
/// type at `definition`, and its `DerefMut` with `mutable`, targets
/// another std type the same value stands for: `Path` of `PathBuf`.
fn held_deref(definition: &str, mutable: bool) -> bool {
    let forms = rawr_runtime::std_facade::held_forms(definition)
        .into_iter()
        .filter_map(std_table::definition_of)
        .collect::<Vec<_>>();
    let Some(own) = forms.first() else {
        return false;
    };
    let target = std_table::impls("core::ops::deref::Deref", own)
        .find_map(|line| line.associated("Target"))
        .and_then(|target| match std_table::written(target) {
            Written::Path {
                path, arguments, ..
            } if arguments.is_empty() => std_table::definition_of(path),
            _ => None,
        });
    target.is_some_and(|target| forms.contains(&target))
        && (!mutable
            || std_table::impls("core::ops::deref::DerefMut", own)
                .next()
                .is_some())
}

/// One step of a deref, and how rawr runs it (D711's execution mapping
/// for std's `Deref` impls).
#[derive(Clone)]
pub(super) enum DerefCall {
    /// The target is the value itself at runtime: std's impls on rawr's
    /// natives, as a `String`'s `str`, a box's value, a reference's.
    Value,
    /// The program's `deref` (or `deref_mut`), called.
    Program(Box<method::Definition>),
    /// An `Rc`'s or `Arc`'s value, read (`counted.rs`).
    Counted,
    /// A crate type's `deref` (or `deref_mut`), called through its facade.
    #[cfg(feature = "rust-import")]
    Host { mutable: bool },
    /// A `Cow`'s payload, read (`cow.rs`).
    Cow,
}

impl Parser<'_> {
    /// `<ty as Deref>::Target` (D711 step 3, one rule for coercion, the
    /// method probe and `as_deref`): from std's impls on natives, the
    /// program's `impl Deref`, as `str` for a `String`. With `mutable`,
    /// through `DerefMut`. `None` when `ty` has no `Deref`.
    pub(super) fn deref_target(&mut self, ty: &Ty, mutable: bool) -> Option<(Ty, DerefCall)> {
        let ty = self.inference.resolve(ty);
        if let Ty::Script(id, _) = &ty {
            let (trait_name, function) = if mutable {
                ("DerefMut", "deref_mut")
            } else {
                ("Deref", "deref")
            };
            // std's trait, which the program implements: not one of its
            // own by that name.
            let std = self
                .models
                .traits
                .get(trait_name)
                .is_some_and(|(_, declared)| declared.std.is_some());
            if !std {
                return None;
            }
            let call = self
                .models
                .trait_functions(*id, function)?
                .iter()
                .find(|definition| {
                    definition
                        .trait_name()
                        .is_some_and(|name| name == trait_name)
                })?
                .clone();
            let target = self.inference.resolve(&Ty::Projection(
                Box::new(ty.clone()),
                "Deref".into(),
                "Target".into(),
            ));
            return Some((target, DerefCall::Program(Box::new(call))));
        }
        // A type Rawr's std holds as the value of each std type it stands
        // for is its own target where std's impl gives another of those,
        // as a `PathBuf`'s `Path` is the `PathBuf` (#1705).
        if let Ty::Host { proof, .. } = &ty
            && held_deref(&proof.definition.path(), mutable)
        {
            return Some((ty, DerefCall::Value));
        }
        #[cfg(feature = "rust-import")]
        if matches!(ty, Ty::Host { .. })
            && let Some(target) = self.host_deref_target(&ty, mutable)
        {
            return Some((target, DerefCall::Host { mutable }));
        }
        let trait_ = if mutable {
            "core::ops::deref::DerefMut"
        } else {
            "core::ops::deref::Deref"
        };
        let checkpoint = self.inference.checkpoint();
        let side = ty.clone();
        let target = select(self, trait_, &side, &[], false, 0)
            .ok()
            .and_then(|_| {
                // `DerefMut`'s target is its `Deref`'s.
                let selected =
                    select(self, "core::ops::deref::Deref", &side, &[], false, 0).ok()?;
                associated(self, &selected, "Target")
            });
        self.inference.commit(checkpoint);
        let call = match ty {
            Ty::Counted(..) => DerefCall::Counted,
            Ty::Cow(_) => DerefCall::Cow,
            _ => DerefCall::Value,
        };
        target.map(|target| (target, call))
    }

    /// `*value` of a program type with `Deref`: `value` becomes the
    /// reference its `deref` returns, or its `deref_mut` (a place below
    /// `value`) when an assignment follows or a `&mut self` method is
    /// called on it (`(*w).push(1)`), as rustc's place deref is
    /// `*Deref::deref(&value)` or `*DerefMut::deref_mut(&mut value)`, with
    /// the type's name; `value` itself for another type.
    pub(super) fn program_deref(
        &mut self,
        value: ParsedExpr,
    ) -> Result<(ParsedExpr, Option<ImmutableString>), Error> {
        let ty = self.inference.resolve(&value.ty);
        let Ty::Script(id, _) = ty else {
            return Ok((value, None));
        };
        let Some((target, DerefCall::Program(_))) = self.deref_target(&ty, false) else {
            return Ok((value, None));
        };
        let name: ImmutableString = self.models.definition(id).name().into();
        let assigned = assignment_token(&self.peek());
        let mutated = assigned || self.mutable_method_ahead(&target);
        if mutated && self.deref_target(&ty, true).is_none() {
            let (code, message) = if assigned {
                (
                    "E0594",
                    format!("cannot assign to data in dereference of `{name}`"),
                )
            } else {
                (
                    "E0596",
                    format!("cannot borrow data in dereference of `{name}` as mutable"),
                )
            };
            return Err(Error::BorrowConflict {
                code,
                message: message.into(),
                access: value.span,
                borrow: Span::NONE,
            });
        }
        let member = if mutated { "deref_mut" } else { "deref" };
        let at = value.span;
        match postfix::call_owner_method(
            self,
            value,
            id,
            name.clone(),
            &member.into(),
            at,
            Vec::new(),
            at.end(),
        )? {
            Ok(called) => Ok((called, Some(name))),
            Err(_) => unreachable!("`Deref` has `deref` and `DerefMut` `deref_mut`"),
        }
    }

    /// `*value` under `&mut`, of a place of a program type with `Deref`:
    /// its `DerefMut` target and the `deref_mut` call `&mut *value` makes
    /// of `&mut value`, or rustc's E0596 when the type has no `DerefMut`.
    /// `None` for any other value.
    pub(super) fn lent_program_deref(
        &mut self,
        value: &ParsedExpr,
    ) -> Result<Option<(Ty, DerefCall)>, Error> {
        let ty = self.inference.resolve(&value.ty);
        let Ty::Script(id, _) = ty else {
            return Ok(None);
        };
        if value.lvalue.is_none()
            || !matches!(
                self.deref_target(&ty, false),
                Some((_, DerefCall::Program(_)))
            )
        {
            return Ok(None);
        }
        match self.deref_target(&ty, true) {
            Some(deref) => Ok(Some(deref)),
            None => Err(Error::BorrowConflict {
                code: "E0596",
                message: format!(
                    "cannot borrow data in dereference of `{}` as mutable",
                    self.models.definition(id).name()
                )
                .into(),
                access: value.span,
                borrow: Span::NONE,
            }),
        }
    }

    /// Whether `(*w)` is followed by a call of a `&mut self` method of
    /// `target`, as in `(*w).push(1)`: rustc's `convert_place_derefs_to_
    /// mutable` makes such a place deref `DerefMut`'s.
    fn mutable_method_ahead(&mut self, target: &Ty) -> bool {
        if self.split_angle.is_some() {
            return false;
        }
        let mut ahead = self.input.clone();
        let tokens = [ahead.next(), ahead.next(), ahead.next(), ahead.next()];
        let [Some((Token::RightParen, _)), Some((Token::Period, _)), Some((Token::Identifier(member), _)), Some((Token::LeftParen | Token::Unit, _))] =
            tokens
        else {
            return false;
        };
        self.member_receiver(target, &member) == Some(receiver::Mode::Mutable)
    }

    /// One deref step of the reference `reference`: `&Target` of `&T`,
    /// shared when `shared` (rustc's reborrow of a `&mut T` before it
    /// derefs), with the call it makes.
    pub(super) fn deref_reference(
        &mut self,
        reference: &Ty,
        shared: bool,
    ) -> Option<(Ty, DerefCall)> {
        let Ty::Reference { mutable, target } = self.inference.resolve(reference) else {
            return None;
        };
        let mutable = mutable && !shared;
        let (target, call) = self.deref_target(&target, mutable)?;
        let ty = match target {
            Ty::UnsizedStr if !mutable => Ty::Str,
            target => Ty::Reference {
                mutable,
                target: Box::new(target),
            },
        };
        Some((ty, call))
    }

    /// Deref coercion (D711 step 3): a reference where `expected`, another
    /// reference, is taken, through as many deref steps as make it one:
    /// `&String` to `&str`, `&&T` to `&T`, `&Box<T>` to `&T`, a program's
    /// `&Wrapper` to `&Target`. The type it ends at and each step's call;
    /// `None` when it is `expected` already or no steps make it one.
    pub(super) fn deref_coercion(
        &mut self,
        expected: &Ty,
        source: &Ty,
    ) -> Option<(Ty, Vec<DerefCall>)> {
        let shared = match self.inference.resolve(expected) {
            Ty::Str => true,
            Ty::Reference { mutable, target } => {
                // An unsizing coercion's, or one inference still decides.
                if matches!(
                    self.inference.resolve(&target),
                    Ty::Infer(_) | Ty::Dyn(..) | Ty::Unknown
                ) {
                    return None;
                }
                !mutable
            }
            _ => return None,
        };
        let mut current = self.inference.resolve(source);
        // A `&mut T` where `&T` is taken is the reborrow's.
        let reborrowed = match &current {
            Ty::Reference {
                mutable: true,
                target,
            } if shared => Ty::Reference {
                mutable: false,
                target: target.clone(),
            },
            _ => current.clone(),
        };
        if !matches!(current, Ty::Reference { .. })
            || self.unifies(expected, &current)
            || self.unifies(expected, &reborrowed)
        {
            return None;
        }
        let mut calls = Vec::new();
        for _ in 0..DEPTH {
            let (next, call) = self.deref_reference(&current, shared)?;
            // A `Vec<T>`'s `[T]` is rawr's type of it already.
            if next == current {
                return None;
            }
            calls.push(call);
            current = next;
            if self.unifies(expected, &current) {
                return Some((current, calls));
            }
        }
        None
    }

    /// `value` through `calls`, the deref steps a coercion or a method probe
    /// takes, as type `ty`: each program `deref` called on the last, and
    /// each crate type's through its facade.
    pub(super) fn apply_derefs(
        &mut self,
        value: &mut ParsedExpr,
        calls: Vec<DerefCall>,
        ty: Ty,
    ) -> Result<(), Error> {
        for call in calls {
            match call {
                DerefCall::Value => {}
                // A `deref_mut` is called on the place, whose part its
                // output is: `push(&mut w)` changes `w`.
                DerefCall::Program(call)
                    if call.receiver() == Some(receiver::Mode::Mutable)
                        && let Some(id) = self.referent_owner(&value.ty) =>
                {
                    let name = self.models.definition(id).name().into();
                    let at = value.span;
                    *value = match postfix::call_owner_method(
                        self,
                        value.clone(),
                        id,
                        name,
                        &"deref_mut".into(),
                        at,
                        Vec::new(),
                        at.end(),
                    )? {
                        Ok(called) => called,
                        Err(_) => unreachable!("`DerefMut` has `deref_mut`"),
                    };
                }
                DerefCall::Program(call) => {
                    value.source = Self::std_call(&call, value.rendered_source(), &[]);
                    value.prelude = origin::Fragment::default();
                    value.lvalue = None;
                }
                DerefCall::Counted => self.counted_value(value),
                #[cfg(feature = "rust-import")]
                DerefCall::Host { mutable } => {
                    let name = if mutable { "deref_mut" } else { "deref" };
                    let at = value.span;
                    self.pending_arguments = Some((Vec::new(), at.end()));
                    let receiver = value.clone();
                    *value = self.parse_host_method(receiver, name.into(), at)?;
                }
                DerefCall::Cow => {
                    value.source = self.prelude_op(PreludeOp::CowValue, [value.rendered_source()]);
                    value.prelude = origin::Fragment::default();
                    value.lvalue = None;
                }
            }
        }
        value.ty = ty;
        Ok(())
    }

    /// The program type `ty` is, or refers to through its references.
    fn referent_owner(&self, ty: &Ty) -> Option<type_def::Id> {
        let mut ty = self.inference.resolve(ty);
        while let Ty::Reference { target, .. } = ty {
            ty = self.inference.resolve(&target);
        }
        match ty {
            Ty::Script(id, _) => Some(id),
            _ => None,
        }
    }

    /// The method probe's deref steps, as rustc's probe takes them: while
    /// `value`'s type, or the type it refers to, is a program's or a
    /// crate's type that lacks `member`, one step through its `Deref`. A
    /// method found past the steps that takes `&mut self` takes them
    /// through `DerefMut`, each `deref_mut` called on the place before it,
    /// as rustc's `convert_place_derefs_to_mutable` does.
    pub(super) fn probe_derefs(
        &mut self,
        mut value: ParsedExpr,
        member: &ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let mut steps = Vec::new();
        let mut probed = self.inference.resolve(&value.ty);
        loop {
            let target = match &probed {
                Ty::Reference { target, .. } => self.inference.resolve(target),
                owned => owned.clone(),
            };
            let own = match &target {
                Ty::Script(id, _) => self.own_member(*id, member),
                #[cfg(feature = "rust-import")]
                Ty::Host { .. } => self.host_own_member(&target, member),
                _ => break,
            };
            if own {
                break;
            }
            let reference = match &probed {
                reference @ Ty::Reference { .. } => reference.clone(),
                owned => Ty::Reference {
                    mutable: false,
                    target: Box::new(owned.clone()),
                },
            };
            let Some((ty, call)) = self.deref_reference(&reference, true) else {
                break;
            };
            // A `PathBuf`'s `Path` is rawr's type of it already.
            if ty == reference {
                break;
            }
            steps.push((target, ty.clone(), call));
            probed = ty;
        }
        let method = matches!(self.peek(), Token::LeftParen | Token::Unit);
        if !method || self.member_receiver(&probed, member) != Some(receiver::Mode::Mutable) {
            for (_, ty, call) in steps {
                self.apply_derefs(&mut value, vec![call], ty)?;
            }
            return Ok(value);
        }
        for (owner, _, _) in steps {
            // rustc's E0596 when the type has no `DerefMut`.
            let Some((target, call)) = self.deref_target(&owner, true) else {
                return Err(Error::BorrowConflict {
                    code: "E0596",
                    message: format!(
                        "cannot borrow data in dereference of `{}` as mutable",
                        owner.name(&self.models)
                    )
                    .into(),
                    access: value.span,
                    borrow: Span::NONE,
                });
            };
            let Ty::Script(id, _) = owner else {
                let ty = match target {
                    Ty::UnsizedStr => Ty::Str,
                    target => Ty::Reference {
                        mutable: true,
                        target: Box::new(target),
                    },
                };
                self.apply_derefs(&mut value, vec![call], ty)?;
                continue;
            };
            let name = self.models.definition(id).name().into();
            value = match postfix::call_owner_method(
                self,
                value,
                id,
                name,
                &"deref_mut".into(),
                member_span,
                Vec::new(),
                member_span.start(),
            )? {
                Ok(called) => called,
                Err(_) => unreachable!("`DerefMut` has `deref_mut`"),
            };
        }
        Ok(value)
    }

    /// The receiver `member` takes on `ty`, through its references: a
    /// program type's method's, a crate type's, or std's inherent method's.
    pub(super) fn member_receiver(&self, ty: &Ty, member: &str) -> Option<receiver::Mode> {
        let mut ty = self.inference.resolve(ty);
        while let Ty::Reference { target, .. } = ty {
            ty = self.inference.resolve(&target);
        }
        match ty {
            Ty::Script(id, _) => self.receiver_method(id, member)?.receiver(),
            #[cfg(feature = "rust-import")]
            ty @ Ty::Host { .. } => {
                let owner = self.host_member_owner(&ty, member)?;
                let items = self
                    .models
                    .host_items(&format!("{}::{member}", owner.path()))?;
                items
                    .iter()
                    .find_map(rawr_runtime::host::item::Definition::receiver)
            }
            ty => std_method::inherent(&ty, member).map(|found| found.mode),
        }
    }

    /// `<ty as Deref>::Target` of a crate's type `ty`, or `DerefMut`'s with
    /// `mutable`: the target of the borrow guard its facade's `deref` (or
    /// `deref_mut`) gives (D554), or of the shared reference a `deref` to a
    /// slice of scalars or a `str` gives as Rawr's own value. `None` when
    /// the facade has none.
    #[cfg(feature = "rust-import")]
    fn host_deref_target(&mut self, ty: &Ty, mutable: bool) -> Option<Ty> {
        let (name, guard) = if mutable {
            ("deref_mut", rawr_runtime::host::item::Guard::Mutable)
        } else {
            ("deref", rawr_runtime::host::item::Guard::Shared)
        };
        let Some(owner) = self.host_member_owner(ty, name) else {
            // The type may implement `Deref` all the same, as a member miss
            // finds (#762): a pass that fails demands its `deref` with what
            // else it missed, so a coercion through it is checked again. A
            // type no path of the program names, as the `Bytes` of iced's
            // `Screenshot::rgba`, is demanded by its own definition.
            let definition = match ty {
                Ty::Host { proof, .. } if proof.alias.is_none() => Some(&proof.definition),
                ty => ty.host_alias(),
            };
            // A type whose own crate's impls were read whole says whether
            // it implements `Deref` or `DerefMut`: one it doesn't is no
            // missing fact, and nothing is demanded (D1190).
            let derefs = |definition: &rawr_runtime::host::type_def::Definition| {
                use rawr_runtime::host::type_def::implemented::Deref;
                definition
                    .implemented()
                    .is_none_or(|own| match own.deref() {
                        Deref::Absent => false,
                        Deref::Shared => !mutable,
                        Deref::Mutable => true,
                    })
            };
            if let Some(definition) = definition.filter(|definition| {
                definition.identity().imported().is_some() && derefs(definition)
            }) {
                self.recovered.push(Error::UnknownMember {
                    owner: definition.path().into(),
                    member: name.into(),
                    reference: Span::NONE,
                });
            }
            return None;
        };
        let items = self
            .models
            .host_items(&format!("{}::{name}", owner.path()))?
            .to_vec();
        // A `deref_mut` changes the value where it is, through its guard.
        let guarded = items.iter().all(|item| item.guard() == Some(guard));
        let read = !mutable && items.iter().all(|item| item.guard().is_none());
        if !(guarded || read)
            || items
                .iter()
                .any(|item| !item.signature().parameters().is_empty())
        {
            return None;
        }
        let checkpoint = self.inference.checkpoint();
        let selected = self.select_host_signature(&items, Some(ty), &mut [], false, Span::NONE);
        let output = selected
            .ok()
            .map(|(_, signature)| self.inference.resolve(&signature.output));
        self.inference.commit(checkpoint);
        match output? {
            Ty::Reference { target, .. } if read => Some(*target),
            Ty::Str if read => Some(Ty::UnsizedStr),
            _ if read => None,
            target => Some(target),
        }
    }

    /// Whether `field.member(..)` of a crate struct's field of type `ty`
    /// borrows the field shared, as rustc's autoref does: a `&self` method
    /// of its own, or one of its `Deref` target's. A field of std's types,
    /// as a `Vec` or an `Option`, is borrowed by std's `&self` methods,
    /// through `Deref` as `Vec::iter` is `[T]`'s.
    #[cfg(feature = "rust-import")]
    pub(super) fn borrows_for_method(&mut self, ty: &Ty, member: &str) -> bool {
        if !matches!(self.inference.resolve(ty), Ty::Host { .. })
            || self.host_own_member(ty, member)
        {
            return self.member_receiver(ty, member) == Some(receiver::Mode::Shared);
        }
        self.host_deref_target(ty, false).is_some_and(|target| {
            self.member_receiver(&target, member) == Some(receiver::Mode::Shared)
        })
    }

    /// Whether the crate's type `ty` has a field or method `member` of its
    /// own, which the method probe finds before it derefs.
    #[cfg(feature = "rust-import")]
    fn host_own_member(&self, ty: &Ty, member: &str) -> bool {
        self.host_member_owner(ty, member).is_some() || ty.host_alias().is_some_and(|definition| {
            matches!(definition.shape(), rawr_runtime::host::type_def::Shape::Struct { fields, .. }
                    if fields.iter().any(|field| field.name() == member && self.names_field(field)))
        }) || self.imported_field_owner(ty, member).is_some()
    }

    /// The definition of the crate's type `ty` whose facade declares the
    /// function `member`, at the path the type was named by or another.
    #[cfg(feature = "rust-import")]
    fn host_member_owner(
        &self,
        ty: &Ty,
        member: &str,
    ) -> Option<rawr_runtime::host::type_def::Definition> {
        ty.host_alias()
            .filter(|definition| {
                self.models
                    .host_items(&format!("{}::{member}", definition.path()))
                    .is_some()
            })
            .cloned()
            .or_else(|| self.imported_member_owner(ty, member))
    }

    /// Whether the program's type `id` has a field or method `member` of its
    /// own, which the method probe finds before it derefs. A probe that
    /// reads the fields is reused only while it finds the same (#1885).
    pub(super) fn own_member(&mut self, id: type_def::Id, member: &str) -> bool {
        self.models.method(id, member).is_some()
            || self.models.trait_functions(id, member).is_some()
            || match self.models.definition(id) {
                Nominal::Struct { definition, item } => {
                    let found = item.fields.iter().any(|field| field.name.text == member);
                    #[cfg(feature = "rust-import")]
                    self.read(super::kept::Read::field(definition, member, found));
                    #[cfg(not(feature = "rust-import"))]
                    let _ = definition;
                    found
                }
                Nominal::Enum { .. } => false,
            }
    }
}
