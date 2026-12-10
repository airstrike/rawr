//! `dyn std::any::Any`: a value of any `'static` type that knows its type.
//! Rawr makes it where the value is coerced, where its type is known: the
//! runtime's object of the value with its type's id, the one the process's
//! table holds (`type_id.rs`, D1191.6). `is::<T>()`, `downcast_ref::<T>()`,
//! `downcast_mut::<T>()` and a box's `downcast::<T>()` compare `T`'s id
//! with it, as std compares `TypeId`s, of a `dyn Any` and of a `dyn Error`
//! (`error_object.rs`). A crate's `Box<dyn Any>` crosses as the same
//! object (`std_value::any`).

use super::type_id::{Unkeyed, KEY_WIDTH, NAMED_WIDTH};
use super::{error_object, invariant, origin, span, Models, ParsedExpr, Parser, PreludeOp, Ty};
use rawr_resolve::Error;
use rawr_runtime::func::FnCallArgs;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::{Dynamic, RawrResult, Span, INT};
use std::any::TypeId;

/// A value as a `dyn Any`: the value and its type.
pub use rawr_runtime::std_value::any::Object as AnyObject;

/// What a downcast gives: `downcast_ref`'s `Option<&T>`, `is`'s `bool`, a
/// box's `downcast`, `Result<Box<T>, Box<Self>>`, or `downcast_mut`'s
/// `Option<&mut T>`, the value itself, whose changes the object keeps. Its
/// code is the third operand of `Downcast`.
#[derive(Clone, Copy)]
enum Downcast {
    Borrowed = 0,
    Is = 1,
    Boxed = 2,
    Mutable = 3,
}

/// The id a type operand holds: a `TypeIdOf`'s (`type_id.rs`).
pub(super) fn type_id(value: &Dynamic) -> Result<TypeId, Box<rawr_runtime::EvalAltResult>> {
    value
        .clone()
        .try_cast::<TypeId>()
        .ok_or_else(|| invariant("a type's id is no `TypeId` at runtime"))
}

/// `AnyNew(value, type)` makes a `dyn Any` of `value`, whose type's id is
/// `type`; `Downcast(object, type, code)` compares the type of a `dyn Any`
/// or a `dyn Error` with the id `type`, giving what the code's
/// [`Downcast`] does.
pub(super) fn invoke(op: PreludeOp, args: &mut FnCallArgs) -> RawrResult {
    match op {
        PreludeOp::AnyNew => Ok(AnyObject::of(args[0].clone(), type_id(args[1])?)),
        PreludeOp::Downcast => {
            let target = type_id(args[1])?;
            let found = if let Some(object) = args[0].read_lock::<AnyObject>() {
                object
                    .typed(target)
                    .map_err(|native| {
                        rawr_runtime::EvalAltResult::ErrorRuntime(
                            native.to_string().into(),
                            rawr_runtime::Position::NONE,
                        )
                    })?
                    .cloned()
            } else if let Some(error) = args[0].read_lock::<error_object::ErrorObject>() {
                let (value, ty) = error.typed();
                (ty == Some(target)).then(|| value.clone())
            } else {
                return Err(invariant("a trait object is no `dyn Any` at runtime"));
            };
            let code = args[2].as_int().unwrap_or_default();
            Ok(match found {
                _ if code == Downcast::Is as INT => found.is_some().into(),
                Some(value) if code == Downcast::Boxed as INT => rawr_runtime::result::ok(value),
                None if code == Downcast::Boxed as INT => {
                    rawr_runtime::result::err(args[0].clone())
                }
                // A `&mut` given back is the reference to the value, whose
                // handle the object shares (`stored.rs`).
                Some(value) if code == Downcast::Mutable as INT => {
                    Dynamic::from(Some(Dynamic::from_array(vec![value])))
                }
                found => Dynamic::from(found),
            })
        }
        _ => Err(invariant("not a `dyn Any` operation")),
    }
}

impl Parser<'_> {
    /// Whether `ty` is std's `dyn Any`, behind any references and boxes
    /// when `through`.
    pub(super) fn std_any(&self, ty: &Ty, through: bool) -> bool {
        let mut ty = self.inference.resolve(ty);
        while through && let Ty::Reference { target, .. } | Ty::Boxed(target) = ty {
            ty = self.inference.resolve(&target);
        }
        matches!(&ty, Ty::Dyn(name, bindings, _) if name.as_str() == "Any" && bindings.is_empty())
            && self.models.std_trait("Any")
    }

    /// `value` of type `from` as a `dyn Any`, coerced at `at`: itself when
    /// it is one.
    pub(super) fn any_object(
        &mut self,
        from: &Ty,
        value: origin::Fragment,
        at: Span,
    ) -> Result<origin::Fragment, Error> {
        if self.std_any(from, false) {
            return Ok(value);
        }
        let id = self.type_id_of(from, Unkeyed::ByName, at)?;
        Ok(self.prelude_op(PreludeOp::AnyNew, [value, id]))
    }

    /// `e.is::<T>()`, `e.downcast_ref::<T>()`, `e.downcast_mut::<T>()` and
    /// a box's `e.downcast::<T>()` of a `dyn Any` or a `dyn Error`,
    /// `receiver`, after the member's name. `None` for another member,
    /// which `value` is given back for. A downcast written without its
    /// type, as iced's `state.downcast_mut().expect(..)` in a function that
    /// gives `&mut T`, takes the type inference gives it, and its key is
    /// written once the body is checked (`finish_downcasts`).
    pub(super) fn parse_downcast(
        &mut self,
        value: ParsedExpr,
        receiver: &Ty,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        let boxed = matches!(self.inference.resolve(receiver), Ty::Boxed(_));
        let code = match member {
            "downcast_ref" => Downcast::Borrowed,
            "downcast_mut" => Downcast::Mutable,
            "is" => Downcast::Is,
            "downcast" if boxed => Downcast::Boxed,
            _ => return Ok(Err(value)),
        };
        let mut written_span = member_span;
        let written = if matches!(self.peek(), Token::DoubleColon)
            && matches!(self.peek_second(), Token::LessThan)
        {
            self.next();
            self.next();
            let start = self.position();
            let mut types = vec![self.parse_local_argument()?];
            while matches!(self.peek(), Token::Comma) {
                self.next();
                types.push(self.parse_local_argument()?);
            }
            let close = self.expect_close_angle("'>' after turbofish type arguments")?;
            written_span = span(start, close);
            Some(types)
        } else {
            None
        };
        let target = match written.as_deref() {
            Some([target]) => Some(target.clone()),
            Some(_) => {
                return Err(Error::NotYet {
                    path: format!("{member} with more than one type argument").into(),
                    reference: written_span,
                });
            }
            None => None,
        };
        // A `dyn Error`'s downcasts take an error type: `T: Error`.
        if let Some(target) = &target
            && self.std_error(receiver, true)
            && !self.may_be_error(target)
        {
            return Err(Error::MissingCapability {
                owner: target.name(&self.models),
                capability: "std::error::Error".into(),
                operation: written_span,
                derive: false,
                declared: self.declared_name(target),
                required_by: None,
                formatted: None,
                chain: rawr_resolve::Chain::default(),
            });
        }
        let (arguments, end) = self.parse_call_arguments("downcast arguments")?;
        if !arguments.is_empty() {
            return Err(Error::argument_count(
                rawr_resolve::Callee::Method,
                rawr_resolve::Qualified(&receiver.name(&self.models), member).to_string(),
                0,
                arguments.len(),
                span(member_span.start(), end),
            ));
        }
        let call = span(value.span.start(), end);
        let (target, key) = match target {
            Some(target) => {
                let id = self.type_id_of(&target, Unkeyed::ByName, call)?;
                (target, id)
            }
            None => {
                let target = self.inference.fresh();
                let placeholder = downcast_key_placeholder(self.pending_downcasts.len());
                self.pending_downcasts.push(PendingDowncast {
                    target: target.clone(),
                    placeholder: placeholder.clone(),
                    span: call,
                });
                (target, origin::Fragment::from(placeholder))
            }
        };
        let source = self.prelude_op(
            PreludeOp::Downcast,
            [
                value.rendered_source(),
                key,
                (code as INT).to_string().into(),
            ],
        );
        let ty = match code {
            Downcast::Borrowed | Downcast::Mutable => Ty::Option(Box::new(Ty::Reference {
                mutable: matches!(code, Downcast::Mutable),
                target: Box::new(target),
            })),
            Downcast::Is => Ty::Bool,
            Downcast::Boxed => Ty::Result(
                Box::new(Ty::Boxed(Box::new(target))),
                Box::new(self.inference.resolve(receiver)),
            ),
        };
        Ok(Ok(self.operator_expr(source, ty, call)))
    }

    /// Write each downcast's key whose type inference gave, now that the
    /// body is checked: rustc's E0282 for one nothing gave a type.
    pub(super) fn finish_downcasts(&mut self) -> Result<(), Error> {
        for pending in std::mem::take(&mut self.pending_downcasts) {
            let target = self.inference.resolve(&pending.target);
            if matches!(target, Ty::Infer(_)) {
                return Err(Error::StdPath {
                    code: "E0282",
                    message: "type annotations needed".into(),
                    label: Some("cannot infer the type of the downcast".into()),
                    note: None,
                    reference: pending.span,
                });
            }
            // The id with the real one the floor exports for the type, as
            // a downcast written with its type reads it: a first read here
            // fixes no marker where a real id exists (D1191.2).
            let id = self.type_id_of(&target, Unkeyed::ByName, pending.span)?;
            if id.as_str().len() > pending.placeholder.len() {
                return Err(Error::NotYet {
                    path: "a downcast without its type at a type this long".into(),
                    reference: pending.span,
                });
            }
            self.write_over(&pending.placeholder, id.as_str());
        }
        Ok(())
    }
}

/// A downcast written without its type, whose id is written over its
/// placeholder once inference gives the type (`finish_downcasts`).
pub(super) struct PendingDowncast {
    target: Ty,
    placeholder: String,
    span: Span,
}

/// The placeholder of the pending downcast numbered `index`, with room for
/// the call of its id by any key ([`KEY_WIDTH`]) with the type's name and
/// the call of the floor's export of its real id ([`NAMED_WIDTH`]).
fn downcast_key_placeholder(index: usize) -> String {
    let head = format!("__rawr_downcast_key_{index:010}");
    format!("{head:_<width$}", width = KEY_WIDTH + NAMED_WIDTH + 192)
}

impl Parser<'_> {
    /// Whether `ty` may implement std's `Error`: all but a program type
    /// without an impl of it and std's builtins, which have none.
    fn may_be_error(&self, ty: &Ty) -> bool {
        match self.inference.resolve(ty) {
            Ty::Script(id, _) => self.models.implements("Error", id),
            // std's `impl Error for &T` and `for Box<T>` of a `T: Error`.
            Ty::Reference { target, .. } | Ty::Boxed(target) => self.may_be_error(&target),
            Ty::Unit
            | Ty::Bool
            | Ty::Char
            | Ty::Int(_)
            | Ty::Float(_)
            | Ty::String
            | Ty::Str
            | Ty::Array { .. }
            | Ty::Tuple(_)
            | Ty::Option(_)
            | Ty::Result(..)
            | Ty::Keyed(..) => false,
            _ => true,
        }
    }
}

impl Models {
    /// Whether the program's trait `name` is std's, which it names by a
    /// `use` or a path.
    pub(super) fn std_trait(&self, name: &str) -> bool {
        self.traits
            .get(name)
            .is_some_and(|(_, declared)| declared.name.span == Span::NONE)
    }
}
