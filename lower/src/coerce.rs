//! Coercions at a use site: an expression to its expected type, branches
//! to one type, `&String` to `&str`, and script types to the facade types
//! they erase to.

use super::*;

impl<'a> Parser<'a> {
    /// The crate items whose calls in the body so far give a value of the
    /// crate type `ty`, as `events::made::framed` gives a `Framed<Label>`:
    /// a native instance the runner can't hold runs from source, and so do
    /// the calls that make it (D1120.2).
    pub(super) fn producers_of(&self, ty: &Ty) -> Vec<ImmutableString> {
        let ty = self.inference.resolve(ty);
        let mut producers = self
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::Intrinsic { operation }
                    if operation.item.imported_identity().is_some()
                        && self.inference.resolve(&operation.output) == ty =>
                {
                    Some(ImmutableString::from(operation.item.path()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        producers.sort();
        producers.dedup();
        producers
    }
    /// A call's argument for a parameter declared `parameter`: an `impl
    /// IntoIterator` parameter takes any iterable (a `Vec`, `&Vec`, map,
    /// range) as the iterator over it.
    pub(super) fn coerce_argument(
        &mut self,
        parameter: &resolved::Type,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) -> Result<(), Error> {
        // `I: IntoIterator<Item = X>` takes what Rust's `IntoIterator`
        // walks; `I: Iterator<Item = X>` a crate or imported type that
        // implements `Iterator` too, whose items its `next()` gives (T380).
        let iterator = |this: &Self, ty: &Ty| {
            let ty = this.inference.resolve(ty);
            matches!(ty, Ty::Script(..) | Ty::Host { .. }) && this.type_implements(&ty, "Iterator")
                || this.stepped_item(&ty).is_some()
        };
        if parameter
            .iterator_item()
            .is_some_and(|(_, into)| into || iterator(self, &argument.ty))
            && !matches!(self.inference.resolve(&argument.ty), Ty::Iter(..))
            && let Some(iterator) = self.iterator_of(argument)
        {
            *argument = iterator;
        }
        self.fill_fn_bound(expected, argument);
        self.coerce_expr(expected, argument)?;
        // A `u64` or a `usize` passed where the parameter's type names a
        // generic (`T`, `&[T]`, `Option<T>`), which the body formats and
        // orders without its type: tagged, so it stays the unsigned number
        // (`compare_value`, `Dynamic`'s `Display`). A tuple likewise stays
        // a tuple to the body's `{:?}` (#2473).
        let mutable = matches!(parameter, resolved::Type::Reference { mutable: true, .. });
        if !mutable && mentions_parameter(parameter) {
            self.tag_shape(argument);
        }
        Ok(())
    }

    /// `value`, which code that doesn't know its type reads (a generic
    /// body, a trait object's `Debug`), with each unsigned integer and
    /// each tuple in it tagged as one (`compare::tag_unsigned`).
    pub(super) fn tag_shape(&mut self, value: &mut ParsedExpr) {
        if Shape::with_tuples(&value.ty, &|ty| self.inference.resolve(ty)).is_plain() {
            return;
        }
        let helper = self.push_op(Op::Shaped {
            op: PreludeOp::Unsigned,
            ty: value.ty.clone(),
            flags: SHAPED_TUPLES,
        });
        let source = value.rendered_source();
        value.prelude = origin::Fragment::default();
        value.source = origin::Fragment::call(&helper, [source]);
        value.source.cover(value.span);
    }

    /// `value`, returned where the output is an opaque type the body fills
    /// (D1109), tagged as a value a generic body reads, so a caller that
    /// knows it by its bounds writes its tuples and unsigned integers as
    /// they are.
    pub(super) fn tag_hidden_output(&mut self, value: &mut ParsedExpr) {
        if !self.hidden_outputs.is_empty() {
            self.tag_shape(value);
        }
    }

    /// A `Box<dyn Fn>` or a `&dyn Fn` (or a box or reference of one, as
    /// `&Box<dyn Fn>`) given where a function takes a function value, as a
    /// crate's `impl Fn(&Theme) -> Style` or a script's `F: Fn(i64)`: the
    /// function it points to, as std's `impl Fn for Box<F>` and `impl Fn
    /// for &F` let it fill the bound. Boxes and references are their
    /// values at runtime, so the value is passed on as it is, and a crate
    /// takes it as it takes any closure. std has no such impl for `Rc` or
    /// `Arc`, so a counted function stays a mismatch, as in rustc.
    pub(super) fn fill_fn_bound(&self, expected: &Ty, argument: &mut ParsedExpr) {
        if !matches!(
            self.inference.resolve(expected),
            Ty::Fn { .. } | Ty::Callable { .. }
        ) {
            return;
        }
        let mut ty = self.inference.resolve(&argument.ty);
        let (mut boxed, mut borrowed) = (false, false);
        loop {
            ty = match ty {
                Ty::Boxed(target) => {
                    boxed = true;
                    self.inference.resolve(&target)
                }
                Ty::Reference { target, .. } => {
                    borrowed = true;
                    self.inference.resolve(&target)
                }
                _ => break,
            };
        }
        // A borrowed closure item stays the caller's: only a function
        // value, which a use copies, reads through a reference.
        let function = match ty {
            Ty::Fn { .. } => boxed || borrowed,
            Ty::FnItem { .. } | Ty::FnChoice { .. } => boxed && !borrowed,
            _ => false,
        };
        if function {
            argument.ty = ty;
        }
    }

    /// `&String` reads as `&str` where Rust takes a string slice.
    pub(super) fn strip_string_reference(&mut self, value: &mut ParsedExpr) {
        if let Ty::Reference { target, .. } = self.inference.resolve(&value.ty)
            && self.inference.resolve(&target).is_text()
        {
            value.ty = Ty::Str;
        }
    }

    pub(super) fn coerce_expr(
        &mut self,
        expected: &Ty,
        value: &mut ParsedExpr,
    ) -> Result<Option<String>, Error> {
        let coerced = self.coerce_value(expected, value);
        // A native crate call's value where a crate type this compile runs
        // from source is expected, as a from-source `picker_of` returns
        // `picker(..)`: the call runs from source too, as the reveal
        // decides once it hears of it (D1143.1, D1186.2).
        #[cfg(feature = "rust-import")]
        if coerced.is_err()
            && self.holds_sourced_crate_type(expected)
            && let Some(call) = self.host_calls.get(&value.span).cloned()
        {
            self.crate_sources.push(call);
        }
        coerced
    }

    fn coerce_value(
        &mut self,
        expected: &Ty,
        value: &mut ParsedExpr,
    ) -> Result<Option<String>, Error> {
        self.reject_invocation(&value.ty, value.span, "used except to call its methods")?;
        let mut source = self.inference.resolve(&value.ty);
        let target = self.inference.resolve(expected);
        // A named function passed where a host callable is expected.
        #[cfg(feature = "rust-import")]
        let imported_callable = matches!(
            target,
            Ty::ImportedFunctionItem { .. } | Ty::ProfileMapper { .. }
        );
        #[cfg(not(feature = "rust-import"))]
        let imported_callable = false;
        // A crate's own `impl Fn(A..) -> B` value where a crate's callable
        // is taken, as `Task::map(Message::Loaded.with(id))`: the value
        // itself, whose inputs and output are the callable's.
        #[cfg(feature = "rust-import")]
        if let Ty::Callable { inputs, output, .. } = &target
            && let Some((given, gives)) = self.native_callable(&source)
            && given.len() == inputs.len()
        {
            for (input, given) in inputs.iter().zip(&given) {
                self.require_type(input, given, value.span)?;
            }
            self.require_type(output, &gives, value.span)?;
            return Ok(None);
        }
        if imported_callable || matches!(target, Ty::Callable { .. }) {
            self.host_callable(value)?;
            source = self.inference.resolve(&value.ty);
        }
        if let Ty::Option(target_element) = &target
            && matches!(**target_element, Ty::Callable { .. })
        {
            self.option_host_callable(value)?;
            source = self.inference.resolve(&value.ty);
        }
        if let Ty::Reference {
            target: borrowed, ..
        } = &target
            && matches!(self.inference.resolve(borrowed), Ty::Callable { .. })
        {
            self.borrowed_host_callable(value, false)?;
            source = self.inference.resolve(&value.ty);
        }
        // A crate body's `Cow<str>` where the build crosses a crate's
        // `Cow<'a, str>` as rawr's string, copied out (D558), as iced's
        // `ComboBox::new` keeps `placeholder.into_fragment()` in its
        // `text::Fragment<'a>` field: the `Cow`'s text, and a string where
        // the crate's own `Cow` is taken, owned. rustc compiled the body,
        // so only rawr's crossing of the alias meets one with the other.
        #[cfg(feature = "rust-import")]
        if self.models.crate_source() {
            let text = |ty: &Ty| matches!(ty, Ty::Cow(borrowed) if **borrowed == Ty::UnsizedStr);
            let op = match (&target, &source) {
                (Ty::String, cow) if text(cow) => Some((PreludeOp::CowValue, Ty::String)),
                (cow, Ty::String) if text(cow) => Some((PreludeOp::CowOwned, cow.clone())),
                _ => None,
            };
            if let Some((op, ty)) = op {
                value.source = self.prelude_op(op, [value.rendered_source()]);
                value.prelude = origin::Fragment::default();
                value.lvalue = None;
                value.ty = ty;
                source = self.inference.resolve(&value.ty);
            }
        }
        // std's range where an iterator is taken (`-> impl Iterator`,
        // `Box<dyn Iterator>`): the iterator over its items, as the range
        // is its own `Iterator`. A box is its value at runtime.
        let boxed = |ty: &Ty| match ty {
            Ty::Boxed(inner) => (true, self.inference.resolve(inner)),
            ty => (false, ty.clone()),
        };
        if let ((to_box, Ty::Iter(..)), (from_box, range)) = (boxed(&target), boxed(&source))
            && to_box == from_box
            && self.stepped_item(&range).is_some()
        {
            let mut inner = value.clone();
            inner.ty = range;
            if let Some(mut iterator) = self.iterator_of(&inner) {
                if from_box {
                    iterator.ty = Ty::Boxed(Box::new(iterator.ty));
                }
                *value = iterator;
                source = self.inference.resolve(&value.ty);
            }
        }
        // `Box<Pin<Box<F>>>` where a `Box<dyn Future<Output = T>>` is
        // taken: a pinned box of a future is itself a future of its output
        // (std's `impl Future for Pin<P>`), and `dyn Future<Output = T>` is
        // the core's future of `T`. A `Pin` is its pointer and a box its
        // value at runtime, so the value is unchanged.
        if let Ty::Boxed(to) = &target
            && let Some(output) = self.task_output(to)
            && let Ty::Boxed(from) = &source
            && let Ty::Boxed(pinned) = self.inference.resolve(from)
            && let Some(made) = self.polled_future(&pinned)
            && self.unify_type(&output, &made)
        {
            value.ty = target.clone();
            source = target.clone();
        }
        // A tuple expression coerces each field to its expected type, as
        // `pair((&name, &catalog))` passes a `&String` field as `&str`.
        if let (Ty::Tuple(to), Ty::Tuple(from)) = (&target, &source)
            && to.len() == from.len()
            && let Some(fields) = self.tuple_fields.get(&value.span).cloned()
            && fields.len() == to.len()
        {
            let tuple = self.temporary("tuple");
            let mut changed = false;
            let mut members = Vec::with_capacity(to.len());
            for (index, ((to, from), field)) in to.iter().zip(from.iter()).zip(fields).enumerate() {
                let read = format!("{tuple}[{index}]");
                let mut member =
                    self.operator_expr(origin::Fragment::plain(read.as_str()), from.clone(), field);
                self.coerce_expr(to, &mut member)?;
                let rendered = member.rendered_source();
                changed |= rendered.as_str() != read;
                members.push(rendered);
            }
            if changed {
                let mut rendered = origin::Fragment::plain(format!("{{ let {tuple} = "));
                rendered.push(value.rendered_source());
                rendered.push_text("; ");
                rendered.push(origin::Fragment::join(members, ", ").surrounded("[", "]"));
                rendered.push_text(" }");
                value.prelude = origin::Fragment::default();
                value.source = rendered;
                value.lvalue = None;
                value.source.cover(value.span);
            }
            value.ty = target;
            return Ok(None);
        }
        // `Some(&point)` where an `Option<&dyn Value>` is expected, as an
        // array's later element is: its payload coerces to the expected
        // payload, as rustc's expectation reaches the constructor's
        // argument (#1623). The option is the literal's, so it holds one.
        if let (Ty::Option(to), Ty::Option(from)) = (&target, &source)
            && let Some(payload) = self.some_payloads.get(&value.span.start()).copied()
            && !self.unifies(to, from)
        {
            let option = self.temporary("option");
            let read = self.prelude_op(PreludeOp::Unwrap, [option.as_str().into()]);
            let mut member = self.operator_expr(read, (**from).clone(), payload);
            self.coerce_expr(to, &mut member)?;
            let mut rendered = origin::Fragment::plain(format!("{{ let {option} = "));
            rendered.push(value.rendered_source());
            rendered.push_text("; ");
            rendered.push(self.prelude_op(PreludeOp::Some, [member.rendered_source()]));
            rendered.push_text(" }");
            value.prelude = origin::Fragment::default();
            value.source = rendered;
            value.lvalue = None;
            value.source.cover(value.span);
            value.ty = target;
            return Ok(None);
        }
        // A crate function where a `fn` pointer is expected, as the array
        // `[primary as fn(&Theme, _) -> _, secondary]` holds two: the
        // closure that calls it, a function value at runtime.
        #[cfg(feature = "rust-import")]
        if matches!(target, Ty::Fn { .. })
            && let Ty::ImportedFunctionItem {
                item: Some(proof), ..
            } = &source
        {
            let at = value.span;
            *value = self.host_function_value(proof.item.clone(), at)?;
            value.span = at;
            source = self.inference.resolve(&value.ty);
        }
        // `&F` where `F: Fn` is itself `Fn`: a borrowed closure passed as a
        // function, as `.map(self.on_change.as_ref())`.
        if matches!(target, Ty::Fn { .. })
            && let Ty::Reference {
                target: function, ..
            } = &source
            && matches!(
                self.inference.resolve(function),
                Ty::Fn { .. } | Ty::FnItem { .. }
            )
        {
            value.ty = self.inference.resolve(function);
            source = value.ty.clone();
        }
        // A crate type where a facade type is expected, through the crate's
        // `impl From<T> for` it: a facade's `impl Into<Color>` parameter.
        if let (Ty::Host { .. }, Ty::Script(..)) = (&target, &source)
            && let Some(id) = owner_id(&target)
            && self.models.conversions.contains_key(&id)
            && let Some((conversion, ..)) =
                self.select_conversion(id, Some(&target), &source, value.span)?
        {
            value.source =
                origin::Fragment::call(method_name(&conversion), [value.rendered_source()]);
            value.prelude = origin::Fragment::default();
            value.ty = target.clone();
            value.lvalue = None;
            value.source.cover(value.span);
            source = target.clone();
        }
        // A function item taking its place in a `fn` pointer choice.
        if let Ty::FnChoice { keys, .. } = &target
            && let Some(candidate) = FnCandidate::of(&source)
            && let Some(index) = keys.iter().position(|known| known.same(&candidate))
        {
            // A crate function's value is `()`: the pointer slot holds the
            // closure that calls it.
            #[cfg(feature = "rust-import")]
            if let FnCandidate::Imported { proof, .. } = &candidate {
                let at = value.span;
                *value = self.host_function_value(proof.item.clone(), at)?;
                value.span = at;
            }
            let mut rendered = origin::Fragment::plain(format!("[{index}, "));
            rendered.push(value.rendered_source());
            rendered.push_text("]");
            value.prelude = origin::Fragment::default();
            value.source = rendered;
            value.ty = target.clone();
            value.lvalue = None;
            value.source.cover(value.span);
            return Ok(None);
        }
        // A choice widening to one that holds its functions and more, as
        // the inner `if` of `if a { x } else if b { y } else { z }` meets
        // `x`: its index becomes the wider choice's.
        if let (Ty::FnChoice { keys, .. }, Ty::FnChoice { keys: inner, .. }) = (&target, &source)
            && keys != inner
            && let Some(indices) = inner
                .iter()
                .map(|candidate| keys.iter().position(|known| known.same(candidate)))
                .collect::<Option<Vec<_>>>()
        {
            let chosen = self.temporary("choice");
            let widened = self.temporary("widened");
            let indices = indices
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let mut rendered = origin::Fragment::plain(format!("{{ const {chosen} = "));
            rendered.push(value.rendered_source());
            rendered.push_text(format!(
                "; const {widened} = [{indices}]; [{widened}[{chosen}[0]], {chosen}[1]] }}"
            ));
            value.prelude = origin::Fragment::default();
            value.source = rendered;
            value.ty = target.clone();
            value.lvalue = None;
            value.source.cover(value.span);
            return Ok(None);
        }
        // A variant constructor (`Shape::Circle`) used as a Rust function.
        if matches!(target, Ty::Fn { .. })
            && let Some(function) = self.constructor_function(&source, value.span)
        {
            value.prelude = origin::Fragment::default();
            value.source = function.source;
            value.ty = function.ty;
            value.lvalue = None;
            source = value.ty.clone();
        }
        // A `fn` pointer choice used as a plain `fn` pointer.
        if let (Ty::Fn { .. }, Ty::FnChoice { inputs, output, .. }) = (&target, &source) {
            let mut rendered = value.rendered_source();
            rendered.push_text("[1]");
            value.prelude = origin::Fragment::default();
            value.source = rendered;
            value.ty = Ty::Fn {
                inputs: inputs.clone(),
                output: output.clone(),
            };
            value.lvalue = None;
            value.source.cover(value.span);
            source = value.ty.clone();
        }
        // Unsized coercion: `&[T; N]` where `&[T]` is expected, or where a
        // host's slice, which crosses as a `Vec`, is.
        if let (
            Ty::Reference { target: to, .. },
            Ty::Reference {
                mutable,
                target: from,
            },
        ) = (&target, &source)
            && let (
                Ty::Array {
                    kind: kind @ (sequence::Kind::Slice | sequence::Kind::Vec),
                    ..
                },
                Ty::Array {
                    element,
                    kind: sequence::Kind::Array(_),
                },
            ) = (self.inference.resolve(to), self.inference.resolve(from))
        {
            source = Ty::Reference {
                mutable: *mutable,
                target: Box::new(Ty::Array { element, kind }),
            };
            value.ty = source.clone();
        }
        // Deref coercion (D711 step 3), through std's `Deref` impls and the
        // program's: `&String` or `&Arc<String>` where `&str` is expected,
        // `&&T` where `&T` is (as `b"aeiou".contains(b)` takes a filter's
        // `&&u8`), `&Box<T>` where `&T` is, a program's `&Wrapper` where
        // `&Target` is. std's steps are the value itself at runtime; a
        // program's calls its `deref`.
        if let Some((ty, calls)) = self.deref_coercion(&target, &source) {
            self.flow().deref_coerced(value.span);
            source = ty.clone();
            self.apply_derefs(value, calls, ty)?;
        }
        // A reborrow: `&mut T` where `&T` is expected, as a `&mut Game`
        // parameter passed on to a function that only reads it. The
        // reference is the same value at runtime, so only the type changes.
        // So is one where a `&_` is, as a crate's `&dyn Window` input
        // takes a `&mut Arc<Window>` the program bound by a pattern: the
        // type it refers to is the one the `&_` infers.
        if let Ty::Reference { mutable: false, .. } = &target
            && let Ty::Reference {
                mutable: true,
                target: from,
            } = &source
        {
            source = Ty::Reference {
                mutable: false,
                target: from.clone(),
            };
            value.ty = source.clone();
        }
        // `Err(Box::new(e))` or `Err("text".into())` where a `Result<T,
        // Box<dyn Error>>` is expected: its error boxed as below. The error
        // of an `Err(error)` that is no box is rustc's E0308 at the error.
        if let (Ty::Result(to_ok, to_error), Ty::Result(from_ok, from_error)) = (&target, &source)
            && self.boxed_std_error(to_error)
            && !self.boxed_std_error(from_error)
            && !matches!(self.inference.resolve(from_error), Ty::Infer(_) | Ty::Never)
        {
            if let Some(payload) = self.err_payloads.get(&value.span.start()).copied()
                && !self.text_into_at(payload.start())
                && let Some(error) = self.unboxed_error(to_error, from_error, payload)
            {
                return Err(error);
            }
            self.require_type(to_ok, from_ok, value.span)?;
            let result = self.temporary("result");
            let error = self.prelude_op(PreludeOp::UnwrapErr, [result.as_str().into()]);
            let Some(object) = self.error_object(from_error, error, true, value.span)? else {
                return Err(Error::MissingCapability {
                    owner: from_error.name(&self.models),
                    capability: "std::error::Error".into(),
                    operation: value.span,
                    derive: matches!(from_error.as_ref(), Ty::Script(..)),
                    declared: self.declared_name(from_error.as_ref()),
                    required_by: None,
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                });
            };
            let mut boxed = origin::Fragment::plain(format!("{{ let {result} = "));
            boxed.push(value.rendered_source());
            boxed.push_text("; if ");
            boxed.push(self.prelude_op(PreludeOp::IsOk, [result.as_str().into()]));
            boxed.push_text(format!(" {{ {result} }} else {{ "));
            boxed.push(self.prelude_op(PreludeOp::Err, [object]));
            boxed.push_text(" } }");
            *value = self.operator_expr(boxed, target, value.span);
            return Ok(None);
        }
        // `text.into()` whose target nothing fixed before this
        // `Box<dyn Error>` is expected of it: std's `From<&str>` and
        // `From<String>` for the box, which rawr makes from the text's
        // `String`, as `box_returned_error` does for an `Err(..)`.
        if self.boxed_std_error(&target)
            && let Ty::Infer(_) = source
            && let Some(into) = self.text_into.iter().find(|into| into.span == value.span)
        {
            let into = into.target.clone();
            self.unify_type(&into, &Ty::String);
            source = Ty::String;
        }
        // A box of an error, or `.into()` of a `&str` or a `String`, where a
        // `Box<dyn Error>` is expected: boxed as std's `dyn Error`, as
        // `Box`'s unsizing and its `From` impls make one
        // (`error_object.rs`). Any other value is rustc's E0308.
        if self.boxed_std_error(&target)
            && !self.boxed_std_error(&source)
            && !matches!(source, Ty::Infer(_) | Ty::Never)
        {
            if !self.text_into_at(value.span.start())
                && let Some(error) = self.unboxed_error(&target, &source, value.span)
            {
                return Err(error);
            }
            let Some(object) =
                self.error_object(&source, value.rendered_source(), true, value.span)?
            else {
                return Err(Error::MissingCapability {
                    owner: source.name(&self.models),
                    capability: "std::error::Error".into(),
                    operation: value.span,
                    derive: matches!(source, Ty::Script(..)),
                    declared: self.declared_name(&source),
                    required_by: None,
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                });
            };
            *value = self.operator_expr(object, target, value.span);
            return Ok(None);
        }
        // Unsized coercion: `&T` to `&dyn Trait` and `Box<T>` to
        // `Box<dyn Trait>` for a `T: Trait`; the value is unchanged.
        let unsizing = match (&target, &source) {
            (
                Ty::Reference {
                    mutable: to_mutable,
                    target: to,
                },
                Ty::Reference {
                    mutable: from_mutable,
                    target: from,
                },
            ) if !*to_mutable || *from_mutable => Some((&**to, &**from)),
            (Ty::Boxed(to), Ty::Boxed(from)) => Some((&**to, &**from)),
            (Ty::Counted(to_counter, to), Ty::Counted(from_counter, from))
                if to_counter == from_counter =>
            {
                Some((&**to, &**from))
            }
            _ => None,
        }
        .and_then(|(to, from)| {
            match (self.inference.resolve(to), self.inference.resolve(from)) {
                (Ty::Dyn(trait_name, bindings, auto), from)
                    if !matches!(from, Ty::Dyn(..) | Ty::Infer(_) | Ty::Never) =>
                {
                    Some((trait_name, bindings, auto, from))
                }
                // Trait upcasting: `&dyn Named` to `&dyn Shape` for a
                // supertrait `Shape` (Rust 1.86); the value is unchanged.
                (Ty::Dyn(trait_name, bindings, auto), Ty::Dyn(sub, sub_bindings, sub_auto))
                    if supertraits(&self.models, &sub).contains(&trait_name) =>
                {
                    Some((
                        trait_name,
                        bindings,
                        auto,
                        Ty::Dyn(sub, sub_bindings, sub_auto),
                    ))
                }
                _ => None,
            }
        });
        if let Some((trait_name, bindings, auto, concrete)) = unsizing {
            // `dyn Shape + Send` holds only what is `Send`.
            if auto.sends()
                && let Some(unsendable) = self.unsendable(&concrete, &|_| None)
            {
                return Err(unsendable.error(&self.models, value.span, None));
            }
            // One whose object's arguments are still to be inferred, as
            // iced's `overlay::Element::new(Box::new(AutoScrollIcon { .. }))`
            // whose `Message`, `Theme` and `Renderer` the `Vec` it is
            // collected into gives: the members its impl gives are found
            // once the body's types are known (`finish_object_coercions`),
            // as rustc proves the unsizing then (D1156.2).
            #[cfg(feature = "rust-import")]
            if self.models.native_trait(&trait_name)
                && self.native_stand_in(&trait_name)
                && matches!(
                    target,
                    Ty::Boxed(_) | Ty::Counted(..) | Ty::Reference { mutable: false, .. }
                )
                && matches!(self.unreferenced(&concrete), Ty::Script(..))
                && self.native_object_owner(&concrete, &trait_name).is_none()
                && dyn_arguments(&bindings)
                    .iter()
                    .any(|argument| contains_inference(&self.inference.resolve(argument)))
            {
                let object = Ty::Dyn(trait_name.clone(), bindings.clone(), auto);
                self.defer_object_coercion(value, concrete, object);
                value.ty = target;
                return Ok(None);
            }
            // A value of the program's own type that implements a native
            // trait, a crate's generic type at the program's arguments among
            // them: the runner's one stand-in for the trait holds it, and
            // calls the member of its impl each method names, so no runner
            // is built for the type (#2698). A type of a native island's is
            // the stand-in rawr's copy of the crate declares for it, where
            // the running build has one (#1264).
            #[cfg(feature = "rust-import")]
            if self.models.native_trait(&trait_name)
                && self.native_stand_in(&trait_name)
                && matches!(
                    target,
                    Ty::Boxed(_) | Ty::Counted(..) | Ty::Reference { mutable: false, .. }
                )
                && let Some(members) = self.native_object_members(
                    &concrete,
                    (&trait_name, &dyn_arguments(&bindings)),
                    value.span,
                )?
            {
                let written = members
                    .iter()
                    .flat_map(|(name, path)| [name.as_str(), path.as_str()])
                    .collect::<Vec<_>>()
                    .join("\n");
                let (owner, island) = self
                    .native_object_owner(&concrete, &trait_name)
                    .map_or_else(Default::default, |(owner, written)| {
                        (owner, written.to_string())
                    });
                let source = std::mem::take(&mut value.source);
                value.source = self.prelude_op(
                    PreludeOp::NativeProgram,
                    [
                        source,
                        format!("{written:?}").into(),
                        format!("{owner:?}").into(),
                        format!("{island:?}").into(),
                    ],
                );
                value.source.cover(value.span);
                value.ty = target;
                value.lvalue = None;
                return Ok(None);
            }
            // A box of the program's own type that implements a native
            // trait becomes that trait's object: the stand-in rawr's copy of
            // the crate declares for the type, which holds the value's
            // handle and calls the impl's functions through it (#1264). A
            // shared borrow of it is that stand-in lent for the call that
            // takes it, which shares the value with the program (#1304).
            if self.models.native_trait(&trait_name)
                && matches!(
                    target,
                    Ty::Boxed(_) | Ty::Counted(..) | Ty::Reference { mutable: false, .. }
                )
                && let Some((owner, written)) = self.native_object_owner(&concrete, &trait_name)
            {
                // Only a marked type of a native root has a stand-in of its
                // own, in rawr's copy of its crate; any other value would
                // reach native code as no type it takes.
                #[cfg(feature = "rust-import")]
                if !self.models.native_root {
                    return Err(Error::UnsupportedNominalSyntax {
                        construct: rawr_resolve::Unsupported::said(format!(
                            "coercing `{}` to the native trait object `dyn {trait_name}` is not \
                             supported yet: rawr's runner has no stand-in for the trait, as a \
                             method of it takes or gives a type the runner can't cross",
                            concrete.name(&self.models)
                        )),
                        source: value.span,
                    });
                }
                let source = std::mem::take(&mut value.source);
                value.source = self.prelude_op(
                    PreludeOp::NativeObject,
                    [
                        source,
                        format!("{owner:?}").into(),
                        format!("{written:?}").into(),
                    ],
                );
                value.source.cover(value.span);
                value.ty = target;
                value.lvalue = None;
                return Ok(None);
            }
            // A number, `bool`, `char` or crate value the crate implements
            // the trait for, borrowed or boxed (D872): the value as it is,
            // tagged with its type, which the runner's adapter coerces
            // where native code takes the object.
            #[cfg(feature = "rust-import")]
            if self.models.native_trait(&trait_name)
                && let Some(tag) =
                    self.native_implementor(&concrete, &trait_name, &dyn_arguments(&bindings))
            {
                let source = std::mem::take(&mut value.source);
                value.source =
                    self.prelude_op(PreludeOp::NativeCoerce, [source, format!("{tag:?}").into()]);
                value.source.cover(value.span);
                value.ty = target;
                value.lvalue = None;
                return Ok(None);
            }
            // A function or closure, borrowed or boxed, where the crate
            // implements the trait for every callable, as rustc coerces
            // `&Code::highlight` to `&dyn Highlighter<Code>` (#1981): the
            // callable the impl's `Fn` bound takes, tagged as one with the
            // witness of its type (`callable_object`), which the runner's
            // adapter makes into the closure the impl calls.
            // A borrow or a box of a callable is the callable at runtime.
            #[cfg(feature = "rust-import")]
            if self.models.native_trait(&trait_name)
                && matches!(target, Ty::Boxed(_) | Ty::Reference { .. })
                && matches!(
                    concrete,
                    Ty::Fn { .. }
                        | Ty::FnItem { .. }
                        | Ty::Callable { .. }
                        | Ty::ImportedFunctionItem { .. }
                )
                && let Some(call) = self.native_trait_call(&trait_name, &dyn_arguments(&bindings))
            {
                value.ty = concrete;
                self.coerce_expr(&call, value)?;
                // The witness of each input is its value's: native code
                // passes a borrow of a crate value as a copy of it, as a
                // closure's call does (`host_callable`). Its item is the
                // symbolic function the callable became, which the witness
                // names.
                let given = match self.inference.resolve(&value.ty) {
                    Ty::Callable { item, .. } => item,
                    _ => None,
                };
                let call = match self.inference.resolve(&call) {
                    Ty::Callable {
                        inputs,
                        output,
                        item,
                    } => Ty::Callable {
                        inputs: inputs
                            .iter()
                            .map(|input| match self.inference.resolve(input) {
                                Ty::Reference {
                                    mutable: false,
                                    target,
                                } if !matches!(self.inference.resolve(&target), Ty::Script(..)) => {
                                    *target
                                }
                                input => input,
                            })
                            .collect(),
                        output,
                        item: given.or(item),
                    },
                    call => call,
                };
                let helper = self.push_op(Op::CallableObject {
                    call,
                    span: value.span,
                });
                if self.normalize_private_calls {
                    let operand = self.materialize_in_place(value, &format!("{helper}_arg_0"));
                    value.source = self.op_call(&helper, [operand]);
                } else {
                    let source = std::mem::take(&mut value.source);
                    value.source = self.op_call(&helper, [source]);
                }
                value.source.cover(value.span);
                value.ty = target;
                value.lvalue = None;
                return Ok(None);
            }
            // Making a native trait's object of anything else, a borrow or
            // a counted pointer of the program's type, is not done yet.
            if self.models.native_trait(&trait_name) {
                let construct = rawr_resolve::Unsupported::said(format!(
                    "coercing `{}` to the native trait object `{}` is not supported yet",
                    concrete.name(&self.models),
                    Ty::Dyn(trait_name.clone(), bindings.clone(), auto).name(&self.models)
                ));
                // A crate generic type's native instance: the runner has
                // no contract for its unsizing, so the next round may run
                // the type from source (D1120.2).
                // The crate calls that made the value run from source with
                // it, as one instance has one representation.
                let construct = match &concrete {
                    Ty::Host { proof, arguments } if !arguments.is_empty() => construct
                        .at_instance(super::ty::host_type_name(proof, &self.models))
                        .made_by(self.producers_of(&concrete)),
                    _ => construct,
                };
                return Err(Error::UnsupportedNominalSyntax {
                    construct,
                    source: value.span,
                });
            }
            // std's `dyn Error` behind a reference is an error object, as a
            // box of one is above (`error_object.rs`), and std's `dyn Any`
            // behind a reference or a box is the value with its type
            // (`any_object.rs`).
            let object = Ty::Dyn(trait_name.clone(), bindings.clone(), auto);
            if matches!(target, Ty::Reference { .. } | Ty::Counted(..))
                && self.std_error(&object, false)
            {
                // An `Rc` or `Arc` of an error points at its error object,
                // a pointer of its own whose counts start at the coercion.
                let counted = matches!(target, Ty::Counted(..));
                let error = if counted {
                    self.counted_call(PreludeOp::CountedGet, value.rendered_source(), [])
                } else {
                    value.rendered_source()
                };
                let Some(mut converted) = self.error_object(&concrete, error, false, value.span)?
                else {
                    return Err(Error::MissingCapability {
                        owner: concrete.name(&self.models),
                        capability: "std::error::Error".into(),
                        operation: value.span,
                        derive: matches!(concrete, Ty::Script(..)),
                        declared: self.declared_name(&concrete),
                        required_by: None,
                        formatted: None,
                        chain: rawr_resolve::Chain::default(),
                    });
                };
                if counted {
                    converted = self.prelude_op(PreludeOp::CountedNew, [converted]);
                }
                *value = self.operator_expr(converted, target, value.span);
                return Ok(None);
            }
            if matches!(target, Ty::Reference { .. } | Ty::Boxed(_)) && self.std_any(&object, false)
            {
                let converted = self.any_object(&concrete, value.rendered_source(), value.span)?;
                *value = self.operator_expr(converted, target, value.span);
                return Ok(None);
            }
            let positional = dyn_arguments(&bindings);
            // A capability's std trait (`dyn Debug` of an `i32` or a
            // derive) holds by the capability.
            let capable = positional.is_empty()
                && capability::Kind::from_derive(&trait_name)
                    .is_some_and(|kind| self.type_provides(&concrete, kind));
            if !capable && !self.type_implements_with(&concrete, &trait_name, &positional) {
                return Err(Error::MissingCapability {
                    owner: concrete.name(&self.models),
                    capability: trait_name,
                    operation: value.span,
                    derive: matches!(concrete, Ty::Script(..)),
                    declared: self.declared_name(&concrete),
                    required_by: None,
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                });
            }
            // `dyn Shape<Output = i64>`: the type's `Output` is `i64`.
            for (name, bound) in bindings
                .iter()
                .filter(|(name, _)| name.parse::<usize>().is_err())
            {
                let projected =
                    Ty::Projection(Box::new(concrete.clone()), trait_name.clone(), name.clone());
                self.require_type(bound, &projected, value.span)?;
            }
            // `Box<dyn Debug>` or `&dyn Debug` of a tuple writes it as one,
            // and of an `f32` as one: a box or a shared borrow is its value
            // at runtime.
            if matches!(target, Ty::Boxed(_) | Ty::Reference { mutable: false, .. }) {
                value.ty = concrete.clone();
                self.tag_shape(value);
            }
            let mutable = matches!(target, Ty::Reference { mutable: true, .. });
            self.key_object(&concrete, (&trait_name, &positional), mutable, value);
            value.ty = target;
            return Ok(None);
        }
        if self.coerce_implemented_trait(&source, &target, value)? {
            return self.coerce_expr(&target, value);
        }
        if self.coerce_children(&source, &target, value)? {
            return Ok(None);
        }
        // A crate value whose type is a future, as tokio's `Sleep` or
        // `JoinHandle<T>`, goes where a future is taken as the core's
        // future of its `Output`, as rustc passes it to `select!` or a
        // crate's `F: Future`.
        #[cfg(feature = "rust-import")]
        if let Some(expected) = self.task_output(&target)
            && matches!(&source, Ty::Host { proof, .. } if proof.definition.future().is_some())
            && let Some(given) = self.awaited_output(&source, value.span)?
        {
            self.require_type(&expected, &given, value.span)?;
            let span = value.span;
            *value = self.core_future(value.clone(), &given, span)?;
            return Ok(None);
        }
        // A native value whose opaque type is a future, whatever bound
        // makes it one, as a program's own `impl Straw<..>` is through
        // `Core`, goes where a future is taken, as rustc passes it to
        // iced's `Task::future(impl Future<Output = T>)`: its `Output` is
        // the future's.
        #[cfg(feature = "rust-import")]
        if let Some(expected) = self.task_output(&target)
            && let Ty::Host { proof, arguments } = &source
            && let Some(given) = proof
                .definition
                .associated(
                    rawr_import_vocabulary::surface::identity::future().as_bytes(),
                    "Output",
                )
                .and_then(|position| arguments.get(position))
        {
            let given = given.clone();
            self.require_type(&expected, &given, value.span)?;
            return Ok(None);
        }
        let checkpoint = self.inference.checkpoint();
        if let Some((key, projected)) = self.selected_projection(&source, &target)
            && self.unify_type(&target, &projected)
        {
            let target = self.inference.resolve(&target);
            let helper = self.push_op(Op::Projection {
                operation: Box::new(ProjectionOperation {
                    key,
                    source,
                    target: target.clone(),
                    span: value.span,
                }),
            });
            if self.normalize_private_calls {
                let operand = self.materialize_in_place(value, &format!("{helper}_arg_0"));
                value.source = self.op_call(&helper, [operand]);
            } else {
                assert!(
                    value.prelude.is_empty(),
                    "a value lowered without normalized private calls has no prelude"
                );
                value.source = self.op_call(&helper, [std::mem::take(&mut value.source)]);
            }
            value.ty = target;
            value.lvalue = None;
            value.source.cover(value.span);
            self.inference.commit(checkpoint);
            return Ok(Some(helper));
        }
        self.inference.rollback(checkpoint);
        self.require_type(&target, &source, value.span)?;
        Ok(None)
    }

    /// `argument` coerced to `expected`, a crate call's input
    /// (`crate_argument`).
    pub(super) fn coerce_crate_argument(
        &mut self,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) -> Result<Option<String>, Error> {
        #[cfg(feature = "rust-import")]
        self.boxed_callable_argument(expected, argument)?;
        let outer = std::mem::replace(&mut self.crate_argument, true);
        let coerced = self.coerce_expr(expected, argument);
        self.crate_argument = outer;
        coerced
    }

    /// A crate call's `Box<dyn Fn(A..) -> B>` argument, or a borrow of one,
    /// as `theme.style(&self.class)` lends a container's class (#2698): the
    /// box native code gave, as it is, or the program's function pointer as
    /// the callable that calls it, which the runner boxes. Which one it is
    /// is known only at runtime (`op::boxed_callable`).
    #[cfg(feature = "rust-import")]
    fn boxed_callable_argument(
        &mut self,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) -> Result<(), Error> {
        let boxed_function = |this: &Self, ty: &Ty| {
            let ty = match this.inference.resolve(ty) {
                Ty::Reference {
                    mutable: false,
                    target,
                } => this.inference.resolve(&target),
                ty => ty,
            };
            let Ty::Boxed(inner) = ty else {
                return None;
            };
            Some(this.inference.resolve(&inner))
        };
        let (Some(Ty::Callable { .. }), Some(function @ Ty::Fn { .. })) = (
            boxed_function(self, expected),
            boxed_function(self, &argument.ty),
        ) else {
            return self.counted_callable_argument(expected, argument);
        };
        let given = self.temporary("boxed");
        let mut callable = self.operator_expr(
            origin::Fragment::plain(given.as_str()),
            function,
            argument.span,
        );
        self.host_callable(&mut callable)?;
        if !matches!(self.inference.resolve(&callable.ty), Ty::Callable { .. }) {
            return Ok(());
        }
        let helper = self.push_op(Op::BoxedCallable);
        let mut rendered = origin::Fragment::plain(format!("{{ let {given} = "));
        rendered.push(argument.rendered_source());
        rendered.push_text("; ");
        rendered.push(self.op_call(
            &helper,
            [
                origin::Fragment::plain(given.as_str()),
                callable.rendered_source(),
            ],
        ));
        rendered.push_text(" }");
        argument.prelude = origin::Fragment::default();
        argument.source = rendered;
        argument.source.cover(argument.span);
        argument.lvalue = None;
        Ok(())
    }

    /// A crate's `Arc<dyn Fn(A..) -> B>` or `Rc` of one that `argument`,
    /// rawr's pointer of the program's function pointer, fills, as the
    /// from-source `Waker::new` writes `Waker { wake: Arc::new(wake) }`
    /// (D1197.3): a pointer of the callable that calls the function, which
    /// the runner boxes as the callable stand-in. The pointer is a new
    /// one, as `Arc::new` made it for the literal alone.
    #[cfg(feature = "rust-import")]
    pub(super) fn counted_callable_argument(
        &mut self,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) -> Result<(), Error> {
        let counted = |this: &Self, ty: &Ty| match this.inference.resolve(ty) {
            Ty::Counted(counter, inner) => Some((counter, this.inference.resolve(&inner))),
            _ => None,
        };
        let (Some((counter, Ty::Callable { .. })), Some((given_counter, function @ Ty::Fn { .. }))) =
            (counted(self, expected), counted(self, &argument.ty))
        else {
            return Ok(());
        };
        if counter != given_counter {
            return Ok(());
        }
        let given = self.temporary("counted");
        let pointee = self.counted_call(
            PreludeOp::CountedGet,
            origin::Fragment::plain(given.as_str()),
            [],
        );
        let mut callable = self.operator_expr(pointee, function, argument.span);
        self.host_callable(&mut callable)?;
        if !matches!(self.inference.resolve(&callable.ty), Ty::Callable { .. }) {
            return Ok(());
        }
        let mut rendered = origin::Fragment::plain(format!("{{ let {given} = "));
        rendered.push(argument.rendered_source());
        rendered.push_text("; ");
        rendered.push(self.prelude_op(PreludeOp::CountedNew, [callable.rendered_source()]));
        rendered.push_text(" }");
        argument.prelude = origin::Fragment::default();
        argument.source = rendered;
        argument.source.cover(argument.span);
        argument.ty = Ty::Counted(counter, Box::new(callable.ty));
        argument.lvalue = None;
        Ok(())
    }

    /// iced's `impl IntoIterator<Item = Element>`, a facade slice of
    /// Elements: an array or an iterator of Elements is taken as the slice,
    /// as `column([a, b])` takes `[Element; 2]`. Only a crate call's
    /// argument is one: elsewhere a slice of Elements is the `Vec` it
    /// says, which no array is (rustc's E0308).
    pub(super) fn coerce_children(
        &mut self,
        source: &Ty,
        target: &Ty,
        value: &mut ParsedExpr,
    ) -> Result<bool, Error> {
        if !self.crate_argument {
            return Ok(false);
        }
        let Ty::Array {
            element: target_element,
            kind: sequence::Kind::Vec,
        } = target
        else {
            return Ok(false);
        };
        let target_element = self.inference.resolve(target_element);
        let source_element = match source {
            Ty::Array { element, .. } | Ty::Iter(element, _, _) => self.inference.resolve(element),
            _ => return Ok(false),
        };
        let fixed = matches!(
            source,
            Ty::Array {
                kind: sequence::Kind::Array(_),
                ..
            }
        );
        let iterator = matches!(source, Ty::Iter(..));
        // iced's `keyed_column(pairs)`: an iterator of `(key, Element)`
        // pairs, a facade slice of tuples that hold a widget.
        if iterator
            && let Ty::Tuple(members) = &target_element
            && members
                .iter()
                .any(|member| matches!(self.inference.resolve(member), Ty::Host { .. }))
        {
            let checkpoint = self.inference.checkpoint();
            if !self.unify_type(&target_element, &source_element) {
                self.inference.rollback(checkpoint);
                return Ok(false);
            }
            self.inference.commit(checkpoint);
            self.collect_children(value);
            value.ty = target.clone();
            return Ok(true);
        }
        if !matches!(target_element, Ty::Host { .. })
            || !matches!(source_element, Ty::Host { .. } | Ty::Script(..))
        {
            return Ok(false);
        }
        let same = {
            let checkpoint = self.inference.checkpoint();
            let same = match (&target_element, &source_element) {
                (
                    Ty::Host {
                        proof: expected, ..
                    },
                    Ty::Host { proof: actual, .. },
                ) => same_host_definition(
                    &expected.definition,
                    &expected.owner,
                    &actual.definition,
                    &actual.owner,
                ),
                _ => false,
            } && self.unify_type(&target_element, &source_element);
            if same {
                self.inference.commit(checkpoint);
            } else {
                self.inference.rollback(checkpoint);
            }
            same
        };
        // Items of another type are `Item = Element` unmet (E0271), as
        // rustc holds `column(texts)`: no coercion converts each one.
        if !same || (!fixed && !iterator) {
            return Ok(false);
        }
        // An array or an iterator of Elements already: only its type widens
        // to the slice.
        if iterator {
            self.collect_children(value);
        }
        value.ty = target.clone();
        Ok(true)
    }

    /// An iterator passed where the facade takes a slice: the array of its
    /// items.
    pub(super) fn collect_children(&mut self, value: &mut ParsedExpr) {
        if let Some((items, _)) = self.collected_items(value) {
            value.prelude = origin::Fragment::default();
            value.source = items;
        }
    }

    /// Arms naming different functions of one signature meet at a `fn`
    /// pointer, as in Rust; the pointer keeps which function it is.
    pub(super) fn fn_choice(&mut self, sources: &[Ty]) -> Option<Ty> {
        let pointer = fn_pointer(sources.first()?)?;
        let mut keys = Vec::<FnCandidate>::new();
        for source in sources {
            // An arm that is itself a choice, as an `else if`, gives each of
            // its functions.
            let candidates = match source {
                Ty::FnChoice { keys, .. } => keys.to_vec(),
                source => vec![FnCandidate::of(source)?],
            };
            for candidate in candidates {
                // A closure that captures is chosen as its value, not its
                // item.
                if let FnCandidate::Script(key) = &candidate
                    && self
                        .lifted
                        .iter()
                        .any(|closure| closure.key == *key && !closure.captures.is_empty())
                {
                    return None;
                }
                if !keys.iter().any(|known| known.same(&candidate)) {
                    keys.push(candidate);
                }
            }
        }
        if keys.len() < 2 {
            return None;
        }
        // Each function's own pointer meets the first's: its signature.
        let checkpoint = self.inference.checkpoint();
        if !sources.iter().all(|source| {
            fn_pointer(source).is_some_and(|source| self.unify_type(&pointer, &source))
        }) {
            self.inference.rollback(checkpoint);
            return None;
        }
        self.inference.commit(checkpoint);
        let Ty::Fn { inputs, output } = self.inference.resolve(&pointer) else {
            return None;
        };
        Some(Ty::FnChoice {
            keys: rawr_runtime::Shared::new(keys),
            inputs,
            output,
        })
    }

    /// The type the expression being parsed is expected to have, as a
    /// typed `let`, a call's parameter, a `return` or a block's tail
    /// expects it, when no part of it is still to be inferred: what rustc
    /// coerces each of its arms or `break` values to.
    pub(super) fn coercion_target(&mut self) -> Option<Ty> {
        let expected = self.inference.resolve(&self.block_expectation()?);
        (!contains(&expected, &|ty| matches!(ty, Ty::Infer(_) | Ty::Unknown))).then_some(expected)
    }

    /// The coercion target of the branching expression just parsed, when
    /// the expectation is the whole expression's: the token after it ends
    /// it, where `match .. {}.len()` goes on to a method.
    pub(super) fn branch_expectation(&mut self) -> Option<Ty> {
        let ended = matches!(
            self.peek(),
            Token::SemiColon | Token::Comma | Token::RightParen | Token::RightBrace | Token::EOF
        );
        self.coercion_target().filter(|_| ended)
    }

    /// Each branch coerced to `target`, rustc's coercion of every arm to
    /// the expected type. Branches already of that type are left to the
    /// least upper bound, which gives it, and so are branches one of which
    /// does not coerce.
    fn coerce_each(&mut self, target: &Ty, branches: &mut [&mut ParsedExpr]) -> Option<Ty> {
        let sources = branches
            .iter()
            .map(|branch| self.inference.resolve(&branch.ty))
            .filter(|source| *source != Ty::Never)
            .collect::<Vec<_>>();
        let checkpoint = self.inference.checkpoint();
        let exact = sources
            .iter()
            .all(|source| self.unify_type(target, source) && self.unify_type(&sources[0], source));
        self.inference.rollback(checkpoint);
        if exact {
            return None;
        }
        let checkpoint = self.inference.checkpoint();
        let mut coerced = Vec::with_capacity(branches.len());
        for branch in branches.iter() {
            let mut value = (**branch).clone();
            if self.inference.resolve(&value.ty) != Ty::Never
                && self.coerce_expr(target, &mut value).is_err()
            {
                self.inference.rollback(checkpoint);
                return None;
            }
            coerced.push(value);
        }
        self.inference.commit(checkpoint);
        for (branch, value) in branches.iter_mut().zip(coerced) {
            **branch = value;
        }
        Some(self.inference.resolve(target))
    }

    pub(super) fn coerce_branches(
        &mut self,
        branches: &mut [&mut ParsedExpr],
    ) -> Result<Ty, Error> {
        let sources = branches
            .iter()
            .map(|branch| self.inference.resolve(&branch.ty))
            .filter(|ty| *ty != Ty::Never)
            .collect::<Vec<_>>();
        let Some(first) = sources.first().cloned() else {
            return Ok(Ty::Never);
        };
        if let Some(target) = self.fn_choice(&sources) {
            for branch in branches {
                self.coerce_expr(&target, branch)?;
            }
            return Ok(target);
        }
        if let Some(target) = self.branch_expectation()
            && let Some(target) = self.coerce_each(&target, branches)
        {
            return Ok(target);
        }

        // Rust gives every arm one type; a projection is chosen only when the
        // arms cannot unify exactly.
        let checkpoint = self.inference.checkpoint();
        let exact = sources.iter().all(|source| self.unify_type(&first, source));
        if exact {
            self.inference.commit(checkpoint);
        } else {
            self.inference.rollback(checkpoint);
        }
        let target = if exact {
            first
        } else {
            let candidates = sources
                .iter()
                .cloned()
                .chain(
                    sources
                        .iter()
                        .flat_map(|source| self.projected_host_types(source)),
                )
                .chain(sources.iter().filter_map(|source| match source {
                    Ty::FnItem { inputs, output, .. } => Some(Ty::Fn {
                        inputs: inputs.clone(),
                        output: output.clone(),
                    }),
                    _ => None,
                }))
                .collect::<Vec<_>>();
            let mut selected = None::<(Ty, Patch)>;
            for candidate in candidates {
                let checkpoint = self.inference.checkpoint();
                if !sources
                    .iter()
                    .all(|source| self.unify_type(&candidate, source))
                {
                    self.inference.rollback(checkpoint);
                    continue;
                }
                let candidate = self.inference.resolve(&candidate);
                if selected.as_ref().is_some_and(|(current, _)| {
                    !same_head(current, &candidate) || !same_inferred(current, &candidate)
                }) {
                    self.inference.rollback(checkpoint);
                    return Err(Error::UnsupportedNominalSyntax {
                        construct:
                            "control-flow branches have more than one common host projection".into(),
                        source: branches
                            .iter()
                            .find(|branch| self.inference.resolve(&branch.ty) != first)
                            .map_or(Span::NONE, |branch| branch.span),
                    });
                }
                if selected.is_none() {
                    selected = Some((candidate, self.inference.patch(checkpoint)));
                }
                self.inference.rollback(checkpoint);
            }
            let Some((target, patch)) = selected else {
                // rustc coerces each later arm to the type the ones before
                // give, or those to the later arm's, as `"Loading"` then
                // `&pokemon.name` deref-coerces the `&String` to the `&str`,
                // in either order.
                for target in &sources {
                    if let Some(target) = self.coerce_each(target, branches) {
                        return Ok(target);
                    }
                }
                let (actual, expression) = branches
                    .iter()
                    .find(|branch| {
                        let source = self.inference.resolve(&branch.ty);
                        source != Ty::Never && source != first
                    })
                    .map_or((Ty::Unit, Span::NONE), |branch| {
                        (self.inference.resolve(&branch.ty), branch.span)
                    });
                return Err(Error::TypeMismatch {
                    expected: first.name(&self.models),
                    actual: actual.name(&self.models),
                    expression,
                });
            };
            self.inference.apply(patch);
            target
        };

        for branch in branches {
            self.coerce_expr(&target, branch)?;
        }
        Ok(self.inference.resolve(&target))
    }

    /// The type a widget erases to (iced's `Element`), when `source` is a
    /// widget.
    pub(super) fn widget_erasure(&mut self, source: &Ty) -> Option<Ty> {
        match self.projected_host_types(source).into_iter().next() {
            None if self.erased_widget(source) => self.erasure_types().into_iter().next(),
            target => target,
        }
    }

    /// A widget's `.into()` or `Element::from(widget)`, which rustc rejects
    /// (E0277) and Rawr rejects with the `.boxed()` fix.
    pub(super) fn no_widget_conversion(
        &self,
        source: &Ty,
        target: &Ty,
        method: &str,
        call: Span,
    ) -> Error {
        let (source, target) = (source.name(&self.models), target.name(&self.models));
        Error::InvalidMethodCall {
            owner: if method == "from" {
                target.clone()
            } else {
                source.clone()
            },
            method: method.into(),
            reason: format!(
                "the trait bound `{target}: From<{source}>` is not satisfied; pass the widget \
                 as it is, or call `.boxed()`"
            )
            .into(),
            call,
        }
    }

    /// The types facade traits erase to (iced's `Element`), each with fresh
    /// arguments. A trait script types implement (`implemented_trait`)
    /// erases nothing.
    pub(super) fn erasure_types(&mut self) -> Vec<Ty> {
        let traits = self
            .models
            .host
            .trait_types()
            .filter(|(definition, _)| {
                !matches!(
                    definition.shape(),
                    rawr_runtime::host::type_def::Shape::Trait(_)
                )
            })
            .map(|(definition, owner)| (definition.clone(), owner.clone()))
            .collect::<Vec<_>>();
        let mut erased = Vec::<Ty>::new();
        for (definition, owner) in traits {
            let arguments = definition
                .parameters()
                .iter()
                .map(|_| self.inference.fresh())
                .collect();
            let source = Ty::Host {
                proof: HostTyProof::new(definition, None, Some(owner)),
                arguments,
            };
            for target in self.projected_host_types(&source) {
                if !erased.iter().any(|known| same_head(known, &target)) {
                    erased.push(target);
                }
            }
        }
        erased
    }

    /// A script type implementing a facade trait it may implement (iced's
    /// `component::Component`) where its projection is expected: `value`
    /// becomes that projection's `new` call, which the caller coerces.
    #[inline(never)]
    pub(super) fn coerce_implemented_trait(
        &mut self,
        source: &Ty,
        target: &Ty,
        value: &mut ParsedExpr,
    ) -> Result<bool, Error> {
        // `canvas(self)` with `self: &Clock`: the program's value.
        let source = &match self.inference.resolve(source) {
            Ty::Reference { target, .. } if matches!(*target, Ty::Script(..)) => *target,
            source => source,
        };
        if let Ty::Script(id, _) = source
            && let Ty::Host { proof, .. } = target
            && let Some((trait_name, path)) = self.implemented_trait(*id, &proof.definition.path())
            && let Some(items) = self.models.host_items(&path).map(<[_]>::to_vec)
        {
            let call = value.span;
            let owner = self.models.definition(*id).definition().clone();
            let (_, declared) = self.models.traits[&trait_name].clone();
            let mut arguments = Vec::new();
            // `impl<Message> canvas::Program<Message> for C`: the impl's
            // parameters are fresh, shared by its methods.
            let mut substitution = None::<BTreeMap<ImmutableString, Ty>>;
            for function in declared.functions.iter() {
                let Some(method) = self
                    .models
                    .trait_functions(*id, &function.name.text)
                    .and_then(|methods| {
                        methods
                            .iter()
                            .find(|method| method.trait_name() == Some(&trait_name))
                    })
                    .cloned()
                else {
                    return Err(Error::MissingCapability {
                        owner: owner.name().into(),
                        capability: trait_name,
                        operation: call,
                        derive: true,
                        declared: None,
                        required_by: None,
                        formatted: None,
                        chain: rawr_resolve::Chain::default(),
                    });
                };
                let item = rawr_runtime::item::Value::new(
                    method.key().clone(),
                    rawr_runtime::item::Kind::Method,
                    Some(method.owner_identity().clone()),
                    method.receiver(),
                    method.fingerprint().clone(),
                    owner.capabilities().fingerprint(),
                );
                let substitution = match &substitution {
                    Some(substitution) => substitution.clone(),
                    None => {
                        let fresh = self.method_substitution(&method, None, call)?;
                        substitution = Some(fresh.clone());
                        fresh
                    }
                };
                let inputs = std::iter::once(source.clone())
                    .chain(method.parameters().iter().map(|parameter| {
                        let ty = instantiate(&Ty::from_resolved(&parameter.ty), &substitution);
                        match self.inference.resolve(&ty) {
                            Ty::Reference { target, .. } => *target,
                            ty => ty,
                        }
                    }))
                    .collect();
                let output = self.inference.resolve(&instantiate(
                    &Ty::from_resolved(method.output()),
                    &substitution,
                ));
                arguments.push(self.symbolic_expr(item, inputs, output, call, Vec::new()));
            }
            for (name, (bounds, _)) in declared
                .associated
                .iter()
                .zip(declared.associated_bounds.iter())
            {
                if !bounds.contains(capability::Kind::Default) {
                    continue;
                }
                let ty = self.inference.resolve(&Ty::Projection(
                    Box::new(source.clone()),
                    trait_name.clone(),
                    name.text.clone(),
                ));
                let default = self.default_source(&ty, call)?;
                arguments.push(self.operator_expr(default, ty, call));
            }
            // A projection that takes one more argument is told which
            // methods the impl writes itself, so it runs the trait's
            // default natively for the rest (bit `n` for function `n`).
            let takes = items
                .first()
                .map_or(0, |item| item.signature().parameters().len());
            if takes == arguments.len() + 2 {
                let written = declared
                    .functions
                    .iter()
                    .enumerate()
                    .filter(|(_, function)| {
                        self.models
                            .trait_functions(*id, &function.name.text)
                            .is_some_and(|methods| {
                                methods.iter().any(|method| {
                                    method.trait_name() == Some(&trait_name)
                                        && method.trait_default().is_none()
                                })
                            })
                    })
                    .fold(0_i64, |mask, (index, _)| mask | (1 << index));
                let ty = Ty::Int(Int::Var(self.inference.fresh_id()));
                arguments.push(self.operator_expr(
                    origin::Fragment::plain(written.to_string()),
                    ty,
                    call,
                ));
            }
            let placeholder = self.operator_expr(origin::Fragment::default(), Ty::Unit, call);
            let mut program = std::mem::replace(value, placeholder);
            // A reference is its value at runtime.
            program.ty = source.clone();
            arguments.insert(0, program);
            let owner = self.models.item_owner(&path).cloned();
            *value = self.call_host_function(&items, owner, arguments, call)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// The facade trait script types may implement whose projection is
    /// `target`, when the script type `id` implements it: its name and its
    /// projection's `new`.
    pub(super) fn implemented_trait(
        &self,
        id: type_def::Id,
        target: &str,
    ) -> Option<(ImmutableString, String)> {
        self.models.host.trait_types().find_map(|(definition, _)| {
            if !matches!(
                definition.shape(),
                rawr_runtime::host::type_def::Shape::Trait(_)
            ) {
                return None;
            }
            // The trait's projection, or the type it projects to when that
            // type projects to `target` in turn: iced's `advanced::Widget`
            // makes an `Instance`, which is an `Element`.
            let projected = definition.projections().iter().find_map(|projection| {
                let projected = projection.target();
                (projected == target
                    || self.models.host.type_(&projected).is_some_and(|instance| {
                        instance
                            .projections()
                            .iter()
                            .any(|projection| projection.target() == target)
                    }))
                .then_some(projected)
            })?;
            let path = definition.path();
            let name: ImmutableString = path.rsplit("::").next()?.into();
            self.models
                .impls
                .contains(&(name.clone(), id))
                .then(|| (name, format!("{projected}::new")))
        })
    }

    /// A facade trait's implementor has the methods of the type the trait
    /// erases to, as iced's `Widget` gives every widget `map` and `boxed`:
    /// that type, when `source` converts into it and it has `member`.
    pub(super) fn erasure_with(&mut self, source: &Ty, member: &str) -> Option<Ty> {
        let erased = self.erasure_types();
        let candidates = if self.erased_widget(source) {
            erased
        } else {
            self.projected_host_types(source)
                .into_iter()
                .filter(|target| erased.iter().any(|known| same_head(known, target)))
                .collect()
        };
        candidates.into_iter().find(|target| {
            target.host().is_some_and(|definition| {
                self.models
                    .host_items(&format!("{}::{member}", definition.path()))
                    .is_some()
            })
        })
    }

    /// A widget that converts into an erased type by its widget protocol
    /// rather than a facade projection: an imported native widget.
    pub(super) fn erased_widget(&self, source: &Ty) -> bool {
        match source {
            #[cfg(feature = "rust-import")]
            Ty::Host { arguments, .. } => matches!(arguments.as_ref(), [Ty::ProfileMessage { .. }]),
            _ => false,
        }
    }

    pub(super) fn projected_host_types(&mut self, source: &Ty) -> Vec<Ty> {
        let Ty::Host { proof, arguments } = source else {
            return Vec::new();
        };
        if proof.owner.is_none() {
            return Vec::new();
        }
        let definition = &proof.definition;
        let substitutions = definition
            .parameters()
            .iter()
            .zip(arguments.iter())
            .map(|(name, argument)| (name.as_str(), argument.clone()))
            .collect::<BTreeMap<_, _>>();

        let projected = definition
            .projections()
            .iter()
            .filter_map(|projection| {
                let target_path = projection.target();
                let target = self.models.host.type_(&target_path)?.clone();
                let owner = self.models.host.type_owner(&target_path)?.clone();
                let arguments = projection
                    .arguments()
                    .iter()
                    .map(|argument| match argument {
                        rawr_runtime::host::type_def::Argument::Source(name) => {
                            substitutions.get(name.as_str()).cloned()
                        }
                        rawr_runtime::host::type_def::Argument::Fresh => {
                            Some(self.inference.fresh())
                        }
                    })
                    .collect::<Option<Box<[_]>>>()?;
                let alias = target.identity().imported().map(|_| target.clone());
                Some(Ty::Host {
                    proof: HostTyProof::new(target, alias, Some(owner)),
                    arguments,
                })
            })
            .collect::<Vec<_>>();
        projected
            .iter()
            .map(|target| self.inference.resolve(target))
            .collect()
    }

    pub(super) fn coerce_tail(&mut self, expected: &Ty, body: Span) -> Result<(), Error> {
        let Some((start, span)) = self.last_expression else {
            return self.require_type(expected, &self.last_type.clone(), body);
        };
        let mut value = self.take_tail(start, span);
        if value.lvalue.is_some() {
            self.move_local(&mut value)?;
        }
        value.lvalue = None;
        let result = self.coerce_expr(expected, &mut value);
        result?;
        self.tag_hidden_output(&mut value);
        self.returned(value.span, &value.ty);
        self.write_output(value.rendered_source(), value.span);
        self.last_type = value.ty;
        Ok(())
    }

    /// The tail written from `start`, taken out of the output. A local the
    /// body ends with is its lvalue: it moves out to the caller, as in Rust,
    /// rather than being copied as the body's locals end.
    pub(super) fn take_tail(&mut self, start: usize, span: Span) -> ParsedExpr {
        let mut source = self.output.split_off(start);
        source.trim_end();
        let lvalue = variable_name(source.as_str())
            .filter(|name| {
                self.bindings
                    .get(name.as_str())
                    .is_some_and(|binding| matches!(binding.kind, BindingKind::Local))
            })
            .map(|binding| Lvalue::Binding {
                binding,
                ty: self.last_type.clone(),
            });
        ParsedExpr {
            prelude: origin::Fragment::default(),
            source,
            ty: self.last_type.clone(),
            span,
            lvalue,
            outcome: rawr_runtime::host::usage::Outcome::Conservative,
            evaluation: rawr_runtime::host::usage::Evaluation::Required,
        }
    }
}

/// The `fn` pointer a named function, or a choice of them, coerces to, of
/// its own signature.
fn fn_pointer(function: &Ty) -> Option<Ty> {
    match function {
        Ty::FnItem { inputs, output, .. } | Ty::FnChoice { inputs, output, .. } => Some(Ty::Fn {
            inputs: inputs.clone(),
            output: output.clone(),
        }),
        #[cfg(feature = "rust-import")]
        Ty::ImportedFunctionItem {
            input,
            output,
            item: Some(proof),
        } => {
            let inputs: Box<[Ty]> = match (proof.item.signature().parameters().len(), &**input) {
                (1, input) => Box::new([input.clone()]),
                (_, Ty::Tuple(members)) => members.clone(),
                (_, _) => Box::default(),
            };
            Some(Ty::Fn {
                inputs,
                output: output.clone(),
            })
        }
        _ => None,
    }
}
