//! `value.field` of a crate struct's field that isn't `pub`, which a body
//! run from source in the struct's crate reads or writes, as iced_core's
//! `Shell::capture_event` sets `self.event_status` (D1120.3, #2774). The
//! value stays where native code holds it: the use reaches the field
//! through its forwarders in the struct's canonical copy
//! (`crate_source::bound::forwarded`). A read is the place its accessor's
//! output refers to, through its `&mut` accessor where the use changes
//! the field, and an assignment is a call of a generic struct's store.

use super::lvalue::Lvalue;
use super::operator::compound_operator;
use super::tokens::{assignment_token, without_references};
use super::{origin, span, ParsedExpr, Parser, Ty};
use rawr_resolve::Error;
use rawr_runtime::host::type_def::{Definition, Shape};
use rawr_runtime::receiver::Mode;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::Span;

/// A private field's forwarders, as the floor holds them.
struct Forwarders {
    /// Its accessor, `fn(&Owner) -> &Field`.
    shared: Option<Forwarder>,
    /// Its `&mut` accessor, `fn(&mut Owner) -> &mut Field`.
    mutable: Option<Forwarder>,
    /// A generic struct's store of it, `fn(&mut Owner, Field)`.
    store: Option<Forwarder>,
    /// A generic struct's copy of it, `fn(&Owner) -> Field`, which only a
    /// `Copy` field's call can make.
    copy: Option<Forwarder>,
}

/// One forwarder: its items and their crate.
#[derive(Clone)]
struct Forwarder {
    items: Vec<rawr_runtime::host::item::Definition>,
    owner: Option<rawr_runtime::host::facade::Dependency>,
}

impl Parser<'_> {
    /// `receiver.member` of the crate struct `definition` when `member` is
    /// one of its fields that isn't `pub`, which its API leaves out: its
    /// store when an assignment follows, else a call of the field's
    /// accessor, dereferenced to the field. The receiver back when the
    /// struct declares the field `pub`, or its copy has no accessor of it.
    pub(super) fn private_field(
        &mut self,
        receiver: ParsedExpr,
        definition: &Definition,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        // A field the shape lists is one place, public or private, which
        // the runner projects through its token (D1193.1), where its
        // struct's value is lent under its type's one family. A struct that
        // carries a lifetime is lent under its copy's own family, which the
        // runner doesn't lend it under yet, so its private fields still go
        // through their accessors.
        if let Shape::Struct { fields, places, .. } = definition.shape()
            && fields
                .iter()
                .any(|field| field.name() == member && (field.public() || !places.borrowing))
        {
            return Ok(Err(receiver));
        }
        let Some(forwarders) = self.forwarders(&receiver.ty, definition, member) else {
            return Ok(Err(receiver));
        };
        let operation = span(receiver.span.start(), member_span.end());
        let shared_receiver = matches!(
            self.inference.resolve(&receiver.ty),
            Ty::Reference { mutable: false, .. }
        );
        // An operator's store reads the field first, through its accessor.
        let token = self.peek();
        if let Some(store) = &forwarders.store
            && !shared_receiver
            && assignment_token(&token)
            && (compound_operator(&token).is_none() || forwarders.shared.is_some())
        {
            let store = store.clone();
            return self.store_private_field(
                receiver,
                forwarders.shared.as_ref(),
                &store,
                operation,
            );
        }
        let changed = forwarders.mutable.as_ref().or(forwarders.shared.as_ref());
        // A read of a `Copy` field of a generic struct is its copy's call.
        if let Some(copy) = &forwarders.copy
            && !(forwarders.mutable.is_some()
                && !shared_receiver
                && changed
                    .is_some_and(|changed| self.changes_field(&receiver, changed, member_span)))
        {
            let checkpoint = self.inference.checkpoint();
            let argument = self.lent_receiver(receiver.clone(), false);
            match self.call_host_function(
                &copy.items,
                copy.owner.clone(),
                vec![argument],
                operation,
            ) {
                Ok(mut copied) => {
                    self.inference.commit(checkpoint);
                    copied.span = operation;
                    return Ok(Ok(copied));
                }
                Err(_) => self.inference.rollback(checkpoint),
            }
        }
        let mutable = match (&forwarders.mutable, changed) {
            (Some(_), Some(changed)) => {
                !shared_receiver && self.changes_field(&receiver, changed, member_span)
            }
            _ => false,
        };
        let forwarder = match (forwarders.mutable, forwarders.shared) {
            (Some(forwarder), _) if mutable => forwarder,
            (_, Some(forwarder)) => forwarder,
            _ => return Ok(Err(receiver)),
        };
        self.read_private_field(receiver, &forwarder, mutable, operation)
            .map(Ok)
    }

    /// `*accessor(receiver)`: the field's place, which a store writes
    /// through where the accessor is `mutable`.
    fn read_private_field(
        &mut self,
        receiver: ParsedExpr,
        accessor: &Forwarder,
        mutable: bool,
        operation: Span,
    ) -> Result<ParsedExpr, Error> {
        let receiver = self.lent_receiver(receiver, mutable);
        let mut called = self.call_host_function(
            &accessor.items,
            accessor.owner.clone(),
            vec![receiver],
            operation,
        )?;
        let Ty::Reference { target, .. } = self.inference.resolve(&called.ty) else {
            return Ok(called);
        };
        called.lvalue = match called.lvalue.take() {
            Some(Lvalue::Nested(mut nested)) if mutable => {
                nested.ty = (*target).clone();
                Some(Lvalue::Nested(nested))
            }
            _ => None,
        };
        called.ty = *target;
        called.span = operation;
        Ok(called)
    }

    /// `receiver.field = value`, or `+=` and its kin, through the field's
    /// store: the value first, as rustc evaluates it, then the store's
    /// call, which the operator's read of the field through `accessor`
    /// gives where there is one.
    fn store_private_field(
        &mut self,
        receiver: ParsedExpr,
        accessor: Option<&Forwarder>,
        store: &Forwarder,
        operation: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        let (token, _) = self.next();
        let operator = compound_operator(&token);
        let mut value = self.parse_expr()?;
        let temporary = self.temporary("assigned");
        let mut source = origin::Fragment::plain(format!("let {temporary} = "));
        source.push(value.rendered_source());
        source.push_text("; ");
        value.prelude = origin::Fragment::default();
        value.source = origin::Fragment::plain(temporary);
        if let (Some(operator), Some(accessor)) = (operator, accessor) {
            let current = self.read_private_field(receiver.clone(), accessor, false, operation)?;
            value = self.compound_assignment(operator, current, value)?;
        }
        let whole = span(operation.start(), value.span.end());
        let receiver = self.lent_receiver(receiver, true);
        let mut stored = self.call_host_function(
            &store.items,
            store.owner.clone(),
            vec![receiver, value],
            whole,
        )?;
        source.push(stored.rendered_source());
        stored.source = source.surrounded("{ ", " }");
        stored.prelude = origin::Fragment::default();
        Ok(Ok(stored))
    }

    /// `receiver` as a forwarder takes it, `&` or with `mutable` `&mut`:
    /// a value the body holds is borrowed where it is.
    fn lent_receiver(&mut self, mut receiver: ParsedExpr, mutable: bool) -> ParsedExpr {
        if !matches!(self.inference.resolve(&receiver.ty), Ty::Reference { .. }) {
            receiver.ty = Ty::Reference {
                mutable,
                target: Box::new(receiver.ty),
            };
        }
        receiver
    }

    /// The forwarders of the field `member` of the crate struct
    /// `definition`, a value of type `ty`, at any path of its: a concrete
    /// struct's accessor methods, and a generic struct's accessor and
    /// store functions in its declaring module's child at its crate's
    /// registry, which the runner binds at the instances the crates'
    /// bodies touch the field at (D1157.2, D1159.3).
    fn forwarders(&self, ty: &Ty, definition: &Definition, member: &str) -> Option<Forwarders> {
        let held = without_references(&self.inference.resolve(ty)).clone();
        let identity = match &held {
            Ty::Host { proof, .. } => proof.definition.identity().imported().copied(),
            _ => None,
        }
        .or_else(|| definition.identity().imported().copied());
        let paths = std::iter::once(definition.path().to_string())
            .chain(
                identity
                    .iter()
                    .flat_map(|identity| self.models.host.imported_type_paths_anywhere(identity)),
            )
            .collect::<Vec<_>>();
        let generic = !definition.parameters().is_empty();
        let found = |name: &dyn Fn(&str) -> String| {
            paths.iter().find_map(|path| {
                let path = if generic {
                    super::type_id::forwarder_path(path, name)?
                } else {
                    format!("{path}::{}", name(""))
                };
                let items = self.models.host_items(&path)?.to_vec();
                Some(Forwarder {
                    items,
                    owner: self.models.item_owner(&path).cloned(),
                })
            })
        };
        // A generic struct's are named after it, a concrete one's methods
        // after the field alone.
        let field = |owner: &str| {
            if generic {
                format!("{owner}__{member}")
            } else {
                member.to_owned()
            }
        };
        let shared = found(&|owner| super::naming::accessor(&field(owner), false));
        let mutable = found(&|owner| super::naming::accessor(&field(owner), true));
        let store = generic
            .then(|| found(&|owner| super::naming::setter(&field(owner))))
            .flatten();
        let copy = generic
            .then(|| found(&|owner| super::naming::copier(&field(owner))))
            .flatten();
        if shared.is_none() && mutable.is_none() && store.is_none() && copy.is_none() {
            return None;
        }
        Some(Forwarders {
            shared,
            mutable,
            store,
            copy,
        })
    }

    /// Whether the use of the field ahead changes it, so it is reached
    /// through its `&mut` accessor: an assignment to a field of it, a
    /// `&mut` of it, or a call of a method that takes it `&mut self`.
    fn changes_field(&mut self, receiver: &ParsedExpr, accessor: &Forwarder, at: Span) -> bool {
        if self.lent_mut_field == Some(receiver.span.start())
            || self.sourced_mutable_member_follows()
        {
            return true;
        }
        // Past the fields below it, as `self.clipboard.write = ..`.
        let mut ahead = self.input.clone();
        loop {
            match ahead.next() {
                Some((Token::Period, _)) => match (ahead.next(), ahead.clone().next()) {
                    (
                        Some((Token::Identifier(_), _)),
                        Some((Token::LeftParen | Token::Unit, _)),
                    ) => {
                        break;
                    }
                    (Some((Token::Identifier(_), _)), _) => {}
                    _ => return false,
                },
                Some((token, _)) => return assignment_token(&token),
                None => return false,
            }
        }
        // A method of the field's own type, as `self.bus.push(message)`.
        let mut ahead = self.input.clone();
        let (Some((Token::Period, _)), Some((Token::Identifier(method), _))) =
            (ahead.next(), ahead.next())
        else {
            return false;
        };
        let Some(item) = accessor.items.first() else {
            return false;
        };
        let checkpoint = self.inference.checkpoint();
        let mode = self
            .instantiate_host_signature(item, None, None, at)
            .ok()
            .and_then(|signature| self.member_receiver(&signature.output, method.as_str()));
        self.inference.rollback(checkpoint);
        mode == Some(Mode::Mutable)
    }
}
