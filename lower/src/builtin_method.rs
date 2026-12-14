//! Methods of rawr's builtin values as Rust names them: numbers, `char`,
//! `String` and `&str`, `Option`, `Result` and `bool`.

use super::*;
use rawr_runtime::std_value::slice::slice_index_fail;

impl<'a> Parser<'a> {
    pub(super) fn parse_number_method(
        &mut self,
        value: ParsedExpr,
        number: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        // Rust's sign and rounding methods, through the runtime's math.
        let unary = match (&number, member.as_str()) {
            (Ty::Int(kind), "abs") if kind.signed() && !kind.wide() => {
                Some(("abs", number.clone()))
            }
            (Ty::Float(_), member)
                if let Some((_, function)) =
                    FLOAT_UNARY_METHODS.iter().find(|(name, _)| *name == member) =>
            {
                let ty = if member.starts_with("is_") {
                    Ty::Bool
                } else {
                    number.clone()
                };
                Some((*function, ty))
            }
            (Ty::Int(kind), "signum") if kind.signed() && !kind.wide() => {
                Some(("sign", number.clone()))
            }
            _ => None,
        };
        if let Some((function, ty)) = unary {
            let (arguments, end) = self.parse_call_arguments("number method arguments")?;
            if !arguments.is_empty() {
                return Err(self.unsupported("arguments to a number method that takes none"));
            }
            let source = value
                .rendered_source()
                .surrounded(&format!("{function}("), ")");
            let value = self.operator_expr(source, ty, span(value.span.start(), end));
            return Ok(self.checked_arithmetic(value, "neg"));
        }
        if let Ty::Int(kind) = number
            && let Some(code) = int_method_code(&member)
        {
            return self.parse_int_method(value, kind, code, member_span);
        }
        // `x.try_into()`: a `Result` of the integer kind inference picks.
        if let (Ty::Int(_), "try_into") = (&number, member.as_str()) {
            let (arguments, end) = self.parse_call_arguments("number method arguments")?;
            if !arguments.is_empty() {
                return Err(self.unsupported("arguments to `try_into`"));
            }
            let target = Ty::Int(Int::Var(self.inference.fresh_id()));
            let source = self.int_op(
                "try_from",
                value.rendered_source(),
                "0".into(),
                &target,
                &number,
            );
            let ty = Ty::Result(
                Box::new(target),
                Box::new(Ty::ParseError(ParseError::TryFromInt)),
            );
            return Ok(self.operator_expr(source, ty, span(value.span.start(), end)));
        }
        // `a.total_cmp(&b)`: IEEE 754's total order, which puts `-0.0`
        // before `0.0` and each NaN at its sign's end.
        if let (Ty::Float(_), "total_cmp") = (&number, member.as_str()) {
            let (mut arguments, end) = self.parse_call_arguments("number method arguments")?;
            let [argument] = arguments.as_mut_slice() else {
                return Err(Error::argument_count(
                    Callee::Method,
                    rawr_resolve::Qualified(&number.name(&self.models), &member).to_string(),
                    1,
                    arguments.len(),
                    span(member_span.start(), end),
                ));
            };
            let other = Ty::Reference {
                mutable: false,
                target: Box::new(number.clone()),
            };
            self.coerce_expr(&other, argument)?;
            let source = self.prelude_op(
                PreludeOp::FloatTotalCmp,
                [value.rendered_source(), argument.rendered_source()],
            );
            return Ok(self.operator_expr(source, Ty::Ordering, span(value.span.start(), end)));
        }
        if let Ty::Float(_) = number
            && let Some((_, function)) = FLOAT_BINARY_METHODS
                .iter()
                .find(|(name, _)| *name == member)
        {
            let (mut arguments, end) = self.parse_call_arguments("number method arguments")?;
            let [argument] = arguments.as_mut_slice() else {
                return Err(self.unsupported("a float method without exactly one argument"));
            };
            self.coerce_expr(&number, argument)?;
            let mut source = origin::Fragment::plain(format!("{function}("));
            source.push(value.rendered_source());
            source.push_text(", ");
            source.push(argument.rendered_source());
            source.push_text(")");
            let value = self.operator_expr(source, number, span(value.span.start(), end));
            return Ok(self.checked_arithmetic(value, "neg"));
        }
        let exponent = match (&number, member.as_str()) {
            (Ty::Int(_), "pow") => Ty::Int(Int::U32),
            (Ty::Float(_), "powi") => Ty::Int(Int::I32),
            (Ty::Float(_), "powf") => number.clone(),
            _ => {
                return Err(Error::UnknownMember {
                    owner: number.name(&self.models),
                    member,
                    reference: member_span,
                })
            }
        };
        let (arguments, end) = self.parse_call_arguments("number method arguments")?;
        let [argument] = arguments.as_slice() else {
            return Err(Error::argument_count(
                Callee::Method,
                rawr_resolve::Qualified(&number.name(&self.models), &member).to_string(),
                1,
                arguments.len(),
                span(member_span.start(), end),
            ));
        };
        self.require_type(&exponent, &argument.ty, argument.span)?;
        // A `u64`'s bits and an `i128` or a `u128` past `i64`: `INT_METHODS`.
        if let Ty::Int(Int::U64 | Int::Usize | Int::I128 | Int::U128) = number {
            let expression = span(value.span.start(), end);
            let source = self.int_op(
                "**",
                value.rendered_source(),
                argument.rendered_source(),
                &number,
                &exponent,
            );
            return Ok(self.operator_expr(source, number, expression));
        }
        let mut source = value.rendered_source().surrounded("((", ") ** (");
        source.push(argument.rendered_source());
        source.push_text("))");
        let value = self.operator_expr(source, number, span(value.span.start(), end));
        Ok(self.checked_arithmetic(value, "pow"))
    }

    /// An integer method of `INT_METHODS` on `value` of `kind`.
    pub(super) fn parse_int_method(
        &mut self,
        value: ParsedExpr,
        kind: Int,
        code: usize,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let (name, operand, output) = INT_METHODS[code];
        let (mut arguments, end) = self.parse_call_arguments("integer method arguments")?;
        let ty = Ty::Int(kind);
        let operand_ty = if operand == 'u' {
            Ty::Int(Int::U32)
        } else {
            ty.clone()
        };
        let argument = match (operand, arguments.as_mut_slice()) {
            ('n', []) => origin::Fragment::plain("0"),
            ('s' | 'u', [argument]) => {
                self.coerce_expr(&operand_ty, argument)?;
                argument.rendered_source()
            }
            _ => {
                return Err(Error::argument_count(
                    Callee::Method,
                    rawr_resolve::Qualified(kind.name(), name).to_string(),
                    usize::from(operand != 'n'),
                    arguments.len(),
                    span(member_span.start(), end),
                ))
            }
        };
        if name == "is_power_of_two" && kind.signed()
            || SIGNED_INT_METHODS.contains(&name) && !kind.signed()
        {
            return Err(Error::UnknownMember {
                owner: kind.name().into(),
                member: name.into(),
                reference: member_span,
            });
        }
        let output = match output {
            'o' => Ty::Option(Box::new(ty.clone())),
            'p' => Ty::Tuple(Box::new([ty.clone(), Ty::Bool])),
            'u' => Ty::Int(Int::U32),
            'b' => Ty::Bool,
            'a' => Ty::Int(kind.unsigned()),
            'y' => Ty::Array {
                element: Box::new(Ty::Int(Int::U8)),
                kind: sequence::Kind::Array(sequence::Length::Fixed(kind.bits() as usize / 8)),
            },
            _ => ty.clone(),
        };
        let source = self.int_op(name, value.rendered_source(), argument, &ty, &operand_ty);
        Ok(self.operator_expr(source, output, span(value.span.start(), end)))
    }

    /// A member of one of std's ranges: the public fields `start` and
    /// `end` of a `Range`, a `RangeFrom` or a `RangeTo`, and the methods
    /// `start()`, `end()` and `into_inner()` of a `RangeInclusive`,
    /// `contains(&x)`, `is_empty()` and `clone()`; any other method is an
    /// iterator's, on the range's items, where std iterates it.
    pub(super) fn parse_range_method(
        &mut self,
        value: ParsedExpr,
        range: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let (kind, element) = range::parts(&range).expect("a range method's receiver is a range");
        // A float range's kind is not kept: `start()` of a
        // `RangeInclusive<f32>` is an `f32` where one is expected.
        let element = match range {
            Ty::FloatRange => Ty::Float(Float::Var(self.inference.fresh_id())),
            _ => element,
        };
        let unknown = |this: &Self| Error::UnknownMember {
            owner: range.name(&this.models),
            member: member.clone(),
            reference: member_span,
        };
        if !matches!(self.peek(), Token::LeftParen | Token::Unit) {
            let code = match (member.as_str(), kind) {
                (
                    "start",
                    rawr_runtime::std_value::range::Kind::Range
                    | rawr_runtime::std_value::range::Kind::From,
                ) => 0,
                (
                    "end",
                    rawr_runtime::std_value::range::Kind::Range
                    | rawr_runtime::std_value::range::Kind::To
                    | rawr_runtime::std_value::range::Kind::ToInclusive,
                ) => 1,
                (
                    "start" | "end" | "exhausted",
                    rawr_runtime::std_value::range::Kind::Inclusive,
                ) => {
                    let reference =
                        Span::new(member_span.start(), text_end(member_span.start(), &member));
                    return Err(Error::private_field_read(
                        "std::ops::RangeInclusive",
                        &member,
                        reference,
                    ));
                }
                _ => {
                    // The public fields std declares, which rustc lists.
                    let available: &[&str] = match kind {
                        rawr_runtime::std_value::range::Kind::Range => &["start", "end"],
                        rawr_runtime::std_value::range::Kind::From => &["start"],
                        rawr_runtime::std_value::range::Kind::To
                        | rawr_runtime::std_value::range::Kind::ToInclusive => &["end"],
                        rawr_runtime::std_value::range::Kind::Inclusive
                        | rawr_runtime::std_value::range::Kind::Full => &[],
                    };
                    return Err(Error::NoField {
                        owner: range.name(&self.models),
                        field: member,
                        reference: member_span,
                        available: available.iter().map(|name| (*name).into()).collect(),
                    });
                }
            };
            let end = text_end(member_span.start(), &member);
            let source = self.prelude_op(
                PreludeOp::RangeMethod,
                [
                    value.rendered_source(),
                    code.to_string().into(),
                    "()".into(),
                ],
            );
            return Ok(self.operator_expr(source, element, span(value.span.start(), end)));
        }
        let inclusive = kind == rawr_runtime::std_value::range::Kind::Inclusive;
        let code = match member.as_str() {
            "start" if inclusive => 0,
            "end" if inclusive => 1,
            "contains" if kind != rawr_runtime::std_value::range::Kind::Full => 2,
            "is_empty"
                if matches!(
                    kind,
                    rawr_runtime::std_value::range::Kind::Range
                        | rawr_runtime::std_value::range::Kind::Inclusive
                ) =>
            {
                3
            }
            // A range is its own `IntoIterator::IntoIter`.
            "clone" | "into_iter" => 4,
            "into_inner" if inclusive => 5,
            // `r.next()` of a range a place holds steps it there, as std's
            // `Iterator` for the range does.
            "next"
                if matches!(self.peek(), Token::Unit)
                    && value.lvalue.is_some()
                    && let Some(item) = self.stepped_item(&range) =>
            {
                let end = self.next().1;
                let place = self.keyed_place(&value)?;
                let pair = self.temporary("next");
                let mut source = origin::Fragment::plain(format!("{{ let {pair} = "));
                source.push(self.prelude_op(PreludeOp::RangeNext, [place.clone()]));
                source.push_text("; ");
                source.push(place);
                source.push_text(format!(" = {pair}[1]; {pair}[0] }}"));
                let ty = Ty::Option(Box::new(item));
                return Ok(self.operator_expr(source, ty, span(value.span.start(), end)));
            }
            _ => {
                // An iterator's method of a trait std doesn't implement for
                // the range, as `len` of a `RangeInclusive<i64>`: rustc's
                // E0599.
                if self.stepped_item(&range).is_none()
                    || member != "next" && !self.iterator_receiver(&range, &member)
                {
                    return Err(unknown(self));
                }
                let Some(items) = self.iterator_of(&value) else {
                    return Err(self.unsupported("this method of a range"));
                };
                return self.parse_iterator_method(items, member, member_span);
            }
        };
        let (mut arguments, end) = self.parse_call_arguments("range method arguments")?;
        let expected = if code == 2 { 1 } else { 0 };
        if arguments.len() != expected {
            return Err(Error::argument_count(
                Callee::Method,
                rawr_resolve::Qualified(&range.name(&self.models), &member).to_string(),
                expected,
                arguments.len(),
                span(member_span.start(), end),
            ));
        }
        let call = span(value.span.start(), end);
        if code == 4 {
            return Ok(self.operator_expr(value.rendered_source(), range, call));
        }
        let argument = match arguments.first_mut() {
            Some(argument) => {
                let reference = Ty::Reference {
                    mutable: false,
                    target: Box::new(element.clone()),
                };
                self.coerce_expr(&reference, argument)?;
                argument.rendered_source()
            }
            None => "()".into(),
        };
        let source = self.prelude_op(
            PreludeOp::RangeMethod,
            [value.rendered_source(), code.to_string().into(), argument],
        );
        let ty = match code {
            0 | 1 => Ty::Reference {
                mutable: false,
                target: Box::new(element),
            },
            5 => Ty::Tuple(Box::new([element.clone(), element])),
            _ => Ty::Bool,
        };
        Ok(self.operator_expr(source, ty, call))
    }

    /// `char`'s classification and case methods (`CHAR_METHODS`), through
    /// one native op; `to_digit` and `is_digit` take a radix.
    pub(super) fn parse_char_method(
        &mut self,
        value: ParsedExpr,
        code: usize,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let (mut arguments, end) = self.parse_call_arguments("char method arguments")?;
        let (name, output) = CHAR_METHODS[code];
        let argument = match (name, arguments.as_mut_slice()) {
            ("to_digit" | "is_digit", [radix]) => {
                self.coerce_expr(&Ty::Int(Int::U32), radix)?;
                radix.rendered_source()
            }
            ("eq_ignore_ascii_case", [other]) => {
                let expected = Ty::Reference {
                    mutable: false,
                    target: Box::new(Ty::Char),
                };
                self.coerce_expr(&expected, other)?;
                other.rendered_source()
            }
            (_, []) if !matches!(name, "to_digit" | "is_digit" | "eq_ignore_ascii_case") => {
                "()".into()
            }
            _ => {
                return Err(Error::argument_count(
                    Callee::Method,
                    rawr_resolve::Qualified("char", name).to_string(),
                    usize::from(matches!(
                        name,
                        "to_digit" | "is_digit" | "eq_ignore_ascii_case"
                    )),
                    arguments.len(),
                    span(member_span.start(), end),
                ))
            }
        };
        let ty = match output {
            'c' => Ty::Char,
            'b' => Ty::Bool,
            'u' => Ty::Int(Int::Usize),
            _ => Ty::Option(Box::new(Ty::Int(Int::U32))),
        };
        let source = self.prelude_op(
            PreludeOp::CharMethod,
            [value.rendered_source(), code.to_string().into(), argument],
        );
        Ok(self.operator_expr(source, ty, span(value.span.start(), end)))
    }

    /// The `String` methods Rust code reaches for, with Rust results.
    /// `Trait::method(text, ..)` of the crate trait at `trait_path`: the
    /// function the facade declares for the method of the trait's impl for
    /// `&str`, with the text as its first input (`surface::text`). A trait
    /// whose impls for `&str` weren't extracted yet misses `trait::member`,
    /// which the importer demands.
    #[cfg(feature = "rust-import")]
    pub(super) fn parse_text_member(
        &mut self,
        receiver: ParsedExpr,
        trait_path: &ImmutableString,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let path = rawr_import_vocabulary::surface::text::path(trait_path, &member);
        let Some(items) = self.models.host_items(&path).map(<[_]>::to_vec) else {
            // A provided method the impl leaves to the trait whose signature
            // can't cross runs from the trait's source, as iced's `overlay`
            // of `impl Widget<..> for &str` does (`provided_body_call`).
            let receiver = match self.provided_body_call(receiver, &member, member_span)? {
                Ok(value) => return Ok(value),
                Err(receiver) => receiver,
            };
            // A member the impl writes itself, which the build holds no
            // native item of, runs from the impl's source (D1197.2), as
            // iced's `placeholder.into_fragment()` of a `&str` does.
            let receiver = match self.pathless_impl_member(
                receiver,
                Some(trait_path),
                &member,
                member_span,
            )? {
                Ok(value) => return Ok(value),
                Err(receiver) => receiver,
            };
            drop(receiver);
            let error = Error::UnknownMember {
                owner: trait_path.clone(),
                member,
                reference: member_span,
            };
            return Err(self.native_miss(true, error));
        };
        let owner = self.models.item_owner(&path).cloned();
        let start = receiver.span.start();
        // A method that borrows the `&str` mutably takes the program's
        // string as a `&mut String`, copied in and stored back after the
        // call, as rustc's `&mut self` lets the method make it another one.
        let mut receiver = receiver;
        let mutable = items.first().is_some_and(|item| {
            item.signature().parameters().first().is_some_and(|ty| {
                matches!(
                    ty.shape(),
                    rawr_runtime::host::type_ref::Shape::Reference { mutable: true, .. }
                )
            })
        });
        if mutable && receiver.lvalue.is_some() {
            if let Some(error) = self.immutable_borrow(&receiver, receiver.span) {
                return Err(error);
            }
            self.mutable_use(&receiver, receiver.span);
            receiver.ty = Ty::Reference {
                mutable: true,
                target: Box::new(Ty::String),
            };
        } else if self.inference.resolve(&receiver.ty) == Ty::String {
            // A method of an impl for `str` on a `String` takes the
            // `&str` rustc's probe autorefs and derefs it to, which
            // borrows the string and never moves it.
            receiver.ty = Ty::Reference {
                mutable: false,
                target: Box::new(Ty::String),
            };
        }
        let (arguments, end) = self.parse_call_arguments("trait method arguments")?;
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        inputs.push(receiver);
        for mut argument in arguments {
            self.move_local(&mut argument)?;
            inputs.push(argument);
        }
        self.call_host_function(&items, owner, inputs, span(start, end))
    }

    pub(super) fn parse_string_method(
        &mut self,
        value: ParsedExpr,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        if member.as_str() == "parse" {
            return self.parse_str_parse(value);
        }
        // A `String`'s own changes, which a `&str` or a `&mut str` has
        // none of: rustc's E0599 for its type.
        let receiver_ty = self.inference.resolve(&value.ty);
        if *without_references(&receiver_ty) != Ty::String
            && (STR_CHANGES.contains(&member.as_str()) || member.as_str() == "as_mut_str")
            && !member.as_str().starts_with("make_ascii_")
        {
            let name = receiver_ty.name(&self.models);
            return Err(Error::NoItem {
                owner: name.clone(),
                member,
                reference: member_span,
                receiver: Box::new(rawr_resolve::Receiver {
                    kind: receiver_ty.sort(&self.models),
                    declared: name.clone(),
                    found: Some(name),
                    definition: None,
                    found_for: Box::default(),
                }),
                similar: None,
                unsatisfied: None,
            });
        }
        if matches!(member.as_str(), "drain" | "replace_range")
            && matches!(self.peek(), Token::LeftParen)
            && *without_references(&self.inference.resolve(&value.ty)) == Ty::String
        {
            return self.parse_string_range_change(value, &member);
        }
        // `s.as_mut_str()`: the `&mut str` of the `String` place, which a
        // change through it writes.
        if member.as_str() == "as_mut_str"
            && matches!(self.peek(), Token::Unit)
            && *without_references(&self.inference.resolve(&value.ty)) == Ty::String
            && value.lvalue.is_some()
        {
            let end = self.next().1;
            let whole = span(value.span.start(), end);
            if let Some(error) = self.immutable_borrow(&value, whole) {
                return Err(error);
            }
            self.mutable_use(&value, whole);
            let mut value = value;
            value.ty = Ty::Reference {
                mutable: true,
                target: Box::new(Ty::UnsizedStr),
            };
            value.span = whole;
            return Ok(value.retain_origin());
        }
        let (mut arguments, end) =
            self.parse_std_arguments(&value.ty, &member, "string method arguments")?;
        for argument in &mut arguments {
            self.strip_string_reference(argument);
        }
        let receiver = value.rendered_source().surrounded("(", ")");
        let expression = span(value.span.start(), end);
        // `s.retain(f)`: the chars `f` keeps, in order, stored back as `s`.
        if let ("retain", [filter]) = (member.as_str(), arguments.as_mut_slice()) {
            let expected = Ty::Fn {
                inputs: Box::new([Ty::Char]),
                output: Box::new(Ty::Bool),
            };
            self.coerce_expr(&expected, filter)?;
            let helper = self.push_op(Op::Prelude(PreludeOp::StrChange));
            let code = STR_CHANGES
                .iter()
                .position(|name| *name == "retain")
                .expect("listed String operation");
            let native = self.mutation_call(
                &value,
                &helper,
                vec![
                    code.to_string().into(),
                    "()".into(),
                    filter.rendered_source(),
                ],
            )?;
            return Ok(self.operator_expr(native.surrounded("{ ", "; }"), Ty::Unit, expression));
        }
        if let ("split_at", [mid]) = (member.as_str(), arguments.as_mut_slice()) {
            self.coerce_expr(&Ty::Int(Int::Usize), mid)?;
            let source = self.prelude_op(PreludeOp::SplitAt, [receiver, mid.rendered_source()]);
            let ty = Ty::Tuple(Box::new([Ty::Str, Ty::Str]));
            return Ok(self.operator_expr(source, ty, expression));
        }
        let argument_type = arguments
            .first()
            .map(|argument| self.inference.resolve(&argument.ty));
        let (rendered, ty) = match (member.as_str(), arguments.as_slice()) {
            ("len", []) => (receiver.surrounded("", ".bytes"), Ty::Int(Int::Usize)),

            ("is_empty", []) => (receiver.surrounded("(", ".len() == 0)"), Ty::Bool),
            ("to_string" | "clone" | "as_str", [])
                if without_references(&self.inference.resolve(&value.ty)).is_text()
                    || member.as_str() != "to_string" =>
            {
                // `as_str` borrows, and a `&str`'s clone is a `&str`.
                let borrowed = member.as_str() == "as_str"
                    || member.as_str() == "clone"
                        && *without_references(&self.inference.resolve(&value.ty)) != Ty::String;
                let source = if borrowed {
                    receiver
                } else {
                    self.prelude_op(PreludeOp::ValueClone, [receiver])
                };
                (source, if borrowed { Ty::Str } else { Ty::String })
            }
            ("to_string", [])
                if matches!(
                    without_references(&self.inference.resolve(&value.ty)),
                    Ty::Int(Int::U64 | Int::Usize)
                ) =>
            {
                let digits = self.prelude_op(PreludeOp::FormatRadix, [receiver, "10".into()]);
                (digits, Ty::String)
            }
            // `Display` of a float: Rust's text (`1` for `1.0`).
            ("to_string", [])
                if let Ty::Float(kind) = without_references(&self.inference.resolve(&value.ty)) =>
            {
                let mode = if *kind == Float::F32 { "2" } else { "0" };
                let text =
                    self.prelude_op(PreludeOp::FormatFloat, [receiver, "-1".into(), mode.into()]);
                (text, Ty::String)
            }
            ("to_string", []) => (receiver.surrounded("", ".to_string()"), Ty::String),
            ("to_uppercase", []) => (receiver.surrounded("", ".to_upper()"), Ty::String),
            ("chars", []) => return Ok(self.chars_iterator(&value, end)),
            // Iterators over the string's pieces, as `&str`s.
            // A char predicate splits where it holds, as iced's combo_box
            // splits its query with `|c: char| !c.is_ascii_alphanumeric()`.
            ("split", [predicate])
                if matches!(argument_type, Some(Ty::Fn { .. } | Ty::FnItem { .. })) =>
            {
                let expected = Ty::Fn {
                    inputs: Box::new([Ty::Char]),
                    output: Box::new(Ty::Bool),
                };
                let mut predicate = predicate.clone();
                self.coerce_expr(&expected, &mut predicate)?;
                let pieces = self.prelude_op(
                    PreludeOp::StrSplit,
                    [value.rendered_source(), predicate.rendered_source()],
                );
                let pieces = self.operator_expr(
                    pieces,
                    Ty::Array {
                        element: Box::new(Ty::Str),
                        kind: sequence::Kind::Vec,
                    },
                    expression,
                );
                return Ok(self.array_iterator(&pieces, Ty::Str, end));
            }
            ("lines" | "split_whitespace", []) | ("split", [_])
                if member.as_str() != "split"
                    || matches!(argument_type, Some(Ty::String | Ty::Str | Ty::Char)) =>
            {
                let op = match member.as_str() {
                    "lines" => PreludeOp::StrLines,
                    "split_whitespace" => PreludeOp::StrSplitWhitespace,
                    _ => PreludeOp::StrSplit,
                };
                let operands = std::iter::once(value.rendered_source())
                    .chain(arguments.iter().map(ParsedExpr::rendered_source))
                    .collect::<Vec<_>>();
                let pieces = self.prelude_op(op, operands);
                let pieces = self.operator_expr(
                    pieces,
                    Ty::Array {
                        element: Box::new(Ty::Str),
                        kind: sequence::Kind::Vec,
                    },
                    expression,
                );
                return Ok(self.array_iterator(&pieces, Ty::Str, end));
            }
            ("to_lowercase", []) => (receiver.surrounded("", ".to_lower()"), Ty::String),
            ("to_owned", []) => (
                self.prelude_op(PreludeOp::ValueClone, [receiver]),
                Ty::String,
            ),
            // `Cow<str>::into_owned`: an imported `Cow<'_, str>` is Rawr's
            // string (D558 slice 2).
            ("into_owned", []) => (receiver, Ty::String),
            (name, _)
                if let Some(code) = STR_METHODS.iter().position(|(method, ..)| *method == name) =>
            {
                let (_, count, output) = STR_METHODS[code];
                if arguments.len() != count {
                    return Err(Error::argument_count(
                        Callee::Method,
                        rawr_resolve::Qualified("str", &member).to_string(),
                        count,
                        arguments.len(),
                        span(member_span.start(), end),
                    ));
                }
                let mut operands = vec![value.rendered_source(), code.to_string().into()];
                for (index, argument) in arguments.iter_mut().enumerate() {
                    let expected = match (name, index, self.inference.resolve(&argument.ty)) {
                        ("repeat" | "is_char_boundary", ..) | ("replacen", 2, _) => {
                            Ty::Int(Int::Usize)
                        }
                        ("replacen", 1, _) => Ty::Str,
                        (.., Ty::Char) => Ty::Char,
                        _ => Ty::Str,
                    };
                    self.coerce_expr(&expected, argument)?;
                    operands.push(argument.rendered_source());
                }
                operands.resize_with(5, || "()".into());
                // The trims borrow from the receiver; the others make a
                // new `String`.
                let ty = match output {
                    's' if name.starts_with("trim") => Ty::Str,
                    's' => Ty::String,
                    'b' => Ty::Bool,
                    'f' => Ty::Option(Box::new(Ty::Int(Int::Usize))),
                    'o' => Ty::Option(Box::new(Ty::Str)),
                    _ => Ty::Option(Box::new(Ty::Tuple(Box::new([Ty::Str, Ty::Str])))),
                };
                (self.prelude_op(PreludeOp::StrMethod, operands), ty)
            }
            ("contains" | "starts_with" | "ends_with", [argument])
                if matches!(argument_type, Some(Ty::String | Ty::Str | Ty::Char)) =>
            {
                let mut call = receiver;
                call.push_text(format!(".{member}("));
                call.push(argument.rendered_source());
                call.push_text(")");
                (call, Ty::Bool)
            }
            // A `String` changed in place, by bytes, with Rust's panics.
            ("pop" | "clear" | "make_ascii_uppercase" | "make_ascii_lowercase", [])
            | ("insert" | "insert_str", [_, _])
            | ("remove" | "truncate" | "split_off", [_]) => {
                let code = STR_CHANGES
                    .iter()
                    .position(|name| *name == member.as_str())
                    .expect("a listed `String` method");
                let mut operands = vec![origin::Fragment::from(code.to_string())];
                for (index, argument) in arguments.iter_mut().enumerate() {
                    let expected = match (member.as_str(), index) {
                        ("insert", 1) => Ty::Char,
                        ("insert_str", 1) => Ty::Str,
                        _ => Ty::Int(Int::Usize),
                    };
                    self.coerce_expr(&expected, argument)?;
                    operands.push(argument.rendered_source());
                }
                operands.resize(3, "()".into());
                let helper = self.push_op(Op::Prelude(PreludeOp::StrChange));
                let source = self.mutation_call(&value, &helper, operands)?;
                let ty = match member.as_str() {
                    "pop" => Ty::Option(Box::new(Ty::Char)),
                    "remove" => Ty::Char,
                    "split_off" => Ty::String,
                    _ => Ty::Unit,
                };
                (source, ty)
            }
            // `bytes()`, `char_indices()`, `splitn(n, pattern)` and `rsplitn(n, pattern)`: iterators
            // over the string's pieces; `as_bytes()` a `&[u8]` and
            // `into_bytes()` a `Vec<u8>`.
            ("bytes" | "char_indices" | "as_bytes" | "into_bytes", [])
            | ("splitn" | "rsplitn", [_, _])
            | ("matches" | "match_indices", [_])
                if !matches!(member.as_str(), "matches" | "match_indices")
                    || matches!(argument_type, Some(Ty::String | Ty::Str | Ty::Char)) =>
            {
                let code = STR_PIECES
                    .iter()
                    .position(|name| *name == member.as_str())
                    .unwrap_or(0);
                let mut operands = vec![value.rendered_source(), code.to_string().into()];
                if let [count, pattern] = arguments.as_mut_slice() {
                    self.coerce_expr(&Ty::Int(Int::Usize), count)?;
                    let expected = match self.inference.resolve(&pattern.ty) {
                        Ty::Char => Ty::Char,
                        _ => Ty::Str,
                    };
                    self.coerce_expr(&expected, pattern)?;
                    operands.push(count.rendered_source());
                    operands.push(pattern.rendered_source());
                }
                if let [pattern] = arguments.as_mut_slice() {
                    let expected = match self.inference.resolve(&pattern.ty) {
                        Ty::Char => Ty::Char,
                        _ => Ty::Str,
                    };
                    self.coerce_expr(&expected, pattern)?;
                    operands.push(pattern.rendered_source());
                }
                operands.resize(4, "()".into());
                let pieces = self.prelude_op(PreludeOp::StrPieces, operands);
                let item = match member.as_str() {
                    "bytes" | "as_bytes" | "into_bytes" => Ty::Int(Int::U8),
                    "char_indices" => Ty::Tuple(Box::new([Ty::Int(Int::Usize), Ty::Char])),
                    "match_indices" => Ty::Tuple(Box::new([Ty::Int(Int::Usize), Ty::Str])),
                    _ => Ty::Str,
                };
                let array = Ty::Array {
                    element: Box::new(item.clone()),
                    kind: sequence::Kind::Vec,
                };
                if member.as_str() == "into_bytes" {
                    return Ok(self.operator_expr(pieces, array, expression));
                }
                if member.as_str() == "as_bytes" {
                    let slice = Ty::Reference {
                        mutable: false,
                        target: Box::new(Ty::sequence(sequence::Kind::Slice, item)),
                    };
                    return Ok(self.operator_expr(pieces, slice, expression));
                }
                let pieces = self.operator_expr(pieces, array, expression);
                return Ok(self.array_iterator(&pieces, item, end));
            }
            ("push_str" | "push", [_]) => {
                let expected = if member.as_str() == "push" {
                    Ty::Char
                } else {
                    Ty::Str
                };
                self.coerce_expr(&expected, &mut arguments[0])?;
                let argument = &arguments[0];
                let Some(Lvalue::Binding { binding, .. }) = &value.lvalue else {
                    // A field, an element or a nested place: changed in
                    // place and stored back like the other `String` changes.
                    let code = STR_CHANGES
                        .iter()
                        .position(|name| *name == member.as_str())
                        .expect("a listed `String` method");
                    let operands = vec![
                        origin::Fragment::from(code.to_string()),
                        "()".into(),
                        argument.rendered_source(),
                    ];
                    let helper = self.push_op(Op::Prelude(PreludeOp::StrChange));
                    let source = self.mutation_call(&value, &helper, operands)?;
                    return Ok(self.operator_expr(source, Ty::Unit, expression));
                };
                let Some(local) = self.bindings.get(binding) else {
                    return Err(self.unsupported("assignment through an unknown binding"));
                };
                if !local.mutable {
                    return Err(Error::borrow_immutable(binding, value.span));
                }
                self.mutable_use(&value, expression);
                let mut call = origin::Fragment::plain(format!("{{ {binding} += "));
                call.push(argument.rendered_source());
                call.push_text("; }");
                (call, Ty::Unit)
            }
            _ => {
                return Err(Error::UnknownMember {
                    owner: "String".into(),
                    member,
                    reference: member_span,
                })
            }
        };
        Ok(self.operator_expr(rendered, ty, expression))
    }

    /// `s.drain(range)`, the removed bytes' chars as an iterator, and
    /// `s.replace_range(range, with)`, which puts `with` in their place.
    /// The range is std's `RangeBounds<usize>`, read as `v.drain` reads it.
    fn parse_string_range_change(
        &mut self,
        value: ParsedExpr,
        member: &str,
    ) -> Result<ParsedExpr, Error> {
        let open = self.expect(Token::LeftParen, "'(' after the method")?;
        let (bounds, first) = postfix::parse_range_argument(self, &value)?;
        let replacement = if member == "replace_range" {
            self.expect(Token::Comma, "',' after `replace_range`'s range")?;
            let mut with = self.parse_expr()?;
            self.strip_string_reference(&mut with);
            self.coerce_expr(&Ty::Str, &mut with)?;
            Some(with)
        } else {
            None
        };
        let end = self.close_arguments("')' after the method's arguments")?;
        postfix::range_operand(self, open, end);
        let Err((low, high, inclusive)) = bounds else {
            return Err(self.unsupported("a `String` range of something other than a range"));
        };
        let bound = |this: &mut Self, bound: Option<ParsedExpr>, open: &str| {
            Ok::<_, Error>(match bound {
                Some(bound) => {
                    this.require_type(&Ty::Int(Int::Usize), &bound.ty, bound.span)?;
                    bound.rendered_source()
                }
                None => open.into(),
            })
        };
        let low = bound(self, low, "0")?;
        let mut window = vec![bound(self, high, "-1")?, inclusive.to_string().into()];
        window.extend(replacement.as_ref().map(ParsedExpr::rendered_source));
        let code = STR_CHANGES
            .iter()
            .position(|name| *name == member)
            .expect("a listed `String` method");
        let operands = vec![
            origin::Fragment::from(code.to_string()),
            low,
            origin::Fragment::join(window, ", ").surrounded("[", "]"),
        ];
        let helper = self.push_op(Op::Prelude(PreludeOp::StrChange));
        let source = self.mutation_call(&value, &helper, operands)?;
        let source = postfix::after_statement(first, source);
        let ty = match replacement {
            Some(_) => Ty::Unit,
            None => Ty::iter(Ty::Char),
        };
        Ok(self.operator_expr(source, ty, span(value.span.start(), end)))
    }

    /// The `Option` methods Rust code reaches for, as Rust names them. Each
    /// composes the runtime primitives; arguments are evaluated once, after
    /// the receiver.
    pub(super) fn parse_option_method(
        &mut self,
        mut value: ParsedExpr,
        element: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let owner = Ty::Option(Box::new(element.clone()));
        let keeps_place = matches!(member.as_str(), "unwrap" | "expect")
            && matches!(
                self.inference.resolve(&element),
                Ty::Reference { mutable: true, .. }
            );
        let reference = Ty::Reference {
            mutable: false,
            target: Box::new(element.clone()),
        };
        self.script_callables = true;
        let (mut arguments, end) =
            self.parse_std_arguments(&owner, &member, "`Option` method arguments")?;
        self.builtin_enum_receiver(&mut value, None, &member, &arguments, member_span)?;
        let expression = span(value.span.start(), end);
        let arity = |expected: usize, arguments: &[ParsedExpr]| {
            if arguments.len() == expected {
                Ok(())
            } else {
                Err(Error::argument_count(
                    Callee::Method,
                    rawr_resolve::Qualified("Option", &member).to_string(),
                    expected,
                    arguments.len(),
                    span(member_span.start(), end),
                ))
            }
        };
        let o = self.temporary("option");
        // `o.as_mut().unwrap()`'s place: the payload of `o`'s.
        let mut payload_place = None;
        // `o.as_mut()` lends `o`'s place, unless the call stores what it
        // gives instead.
        let mut lent = true;
        let is = |this: &mut Self| this.prelude_op(PreludeOp::IsSome, [o.as_str().into()]);
        let unwrap = |this: &mut Self| this.prelude_op(PreludeOp::Unwrap, [o.as_str().into()]);
        let mut source = origin::Fragment::plain(format!("{{ let {o} = "));
        source.push(value.rendered_source());
        source.push_text("; ");
        let ty = match member.as_str() {
            "is_some" | "is_none" => {
                arity(0, &arguments)?;
                if member.as_str() == "is_none" {
                    source.push_text("!");
                }
                let test = is(self);
                source.push(test);
                Ty::Bool
            }
            "unwrap" => {
                arity(0, &arguments)?;
                let unwrapped = unwrap(self);
                source.push(unwrapped);
                element
            }
            "expect" => {
                arity(1, &arguments)?;
                self.coerce_expr(&Ty::Str, &mut arguments[0])?;
                let expected = self.prelude_op(
                    PreludeOp::Expect,
                    [o.as_str().into(), arguments[0].rendered_source()],
                );
                source.push(expected);
                element
            }
            "unwrap_or" => {
                arity(1, &arguments)?;
                self.coerce_expr(&element, &mut arguments[0])?;
                // The default, unused, drops.
                if self.needs_drop(&element, member_span)? {
                    self.move_local(&mut arguments[0])?;
                }
                source.push_text("let __rawr_or = ");
                source.push(arguments[0].rendered_source());
                source.push_text("; if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                if self.needs_drop(&element, member_span)? {
                    source.push_text(drops::glue_call("__rawr_or", &self.drop_shape(&element)));
                    source.push_text(" ");
                }
                let unwrapped = unwrap(self);
                source.push(unwrapped);
                source.push_text(" } else { __rawr_or }");
                element
            }
            "unwrap_or_default" => {
                arity(0, &arguments)?;
                let default = self.default_source(&element, member_span)?;
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                let unwrapped = unwrap(self);
                source.push(unwrapped);
                source.push_text(" } else { ");
                source.push(default);
                source.push_text(" }");
                element
            }
            "unwrap_or_else" => {
                arity(1, &arguments)?;
                let call = self.callable_call(&mut arguments[0], &[], &element, Vec::new())?;
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                let unwrapped = unwrap(self);
                source.push(unwrapped);
                source.push_text(" } else { ");
                source.push(call);
                source.push_text(" }");
                element
            }
            "map" | "and_then" => {
                arity(1, &arguments)?;
                let output = if member.as_str() == "map" {
                    self.inference.fresh()
                } else {
                    Ty::Option(Box::new(self.inference.fresh()))
                };
                let unwrapped = unwrap(self);
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&element),
                    &output,
                    vec![unwrapped],
                )?;
                let output = self.inference.resolve(&output);
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                let result = if member.as_str() == "map" {
                    self.prelude_op(PreludeOp::Some, [call])
                } else {
                    call
                };
                source.push(result);
                source.push_text(" } else { ");
                let none = self.prelude_op(PreludeOp::None, []);
                source.push(none);
                source.push_text(" }");
                if member.as_str() == "map" {
                    Ty::Option(Box::new(output))
                } else {
                    output
                }
            }
            "map_or" => {
                arity(2, &arguments)?;
                let output = self.inference.resolve(&arguments[0].ty);
                let unwrapped = unwrap(self);
                let call = self.callable_call(
                    &mut arguments[1],
                    std::slice::from_ref(&element),
                    &output,
                    vec![unwrapped],
                )?;
                source.push_text("let __rawr_or = ");
                source.push(arguments[0].rendered_source());
                source.push_text("; if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                source.push(call);
                source.push_text(" } else { __rawr_or }");
                self.inference.resolve(&output)
            }
            "is_some_and" | "is_none_or" => {
                arity(1, &arguments)?;
                let unwrapped = unwrap(self);
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&element),
                    &Ty::Bool,
                    vec![unwrapped],
                )?;
                let test = is(self);
                if member.as_str() == "is_none_or" {
                    source.push_text("!");
                    source.push(test);
                    source.push_text(" || ");
                } else {
                    source.push(test);
                    source.push_text(" && ");
                }
                source.push(call);
                Ty::Bool
            }
            "filter" => {
                arity(1, &arguments)?;
                let unwrapped = unwrap(self);
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&reference),
                    &Ty::Bool,
                    vec![unwrapped],
                )?;
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(" && ");
                source.push(call);
                source.push_text(format!(" {{ {o} }} else {{ "));
                let none = self.prelude_op(PreludeOp::None, []);
                source.push(none);
                source.push_text(" }");
                owner
            }
            "or" | "xor" => {
                arity(1, &arguments)?;
                self.coerce_expr(&owner, &mut arguments[0])?;
                source.push_text("let __rawr_or = ");
                source.push(arguments[0].rendered_source());
                source.push_text("; ");
                let test = is(self);
                if member.as_str() == "or" {
                    source.push_text("if ");
                    source.push(test);
                    source.push_text(format!(" {{ {o} }} else {{ __rawr_or }}"));
                } else {
                    let other = self.prelude_op(PreludeOp::IsSome, ["__rawr_or".into()]);
                    let none = self.prelude_op(PreludeOp::None, []);
                    source.push_text("if ");
                    source.push(test.clone());
                    source.push_text(" && !");
                    source.push(other.clone());
                    source.push_text(format!(" {{ {o} }} else if !"));
                    source.push(test);
                    source.push_text(" && ");
                    source.push(other);
                    source.push_text(" { __rawr_or } else { ");
                    source.push(none);
                    source.push_text(" }");
                }
                owner
            }
            // `impl<T> Option<Option<T>>`'s `flatten`: the inner option, or
            // `None`. rustc finds no `flatten` on an option of anything
            // else.
            "flatten" => {
                arity(0, &arguments)?;
                let nested = Ty::Option(Box::new(self.inference.fresh()));
                if !self.unify_type(&nested, &element) {
                    return Err(Error::UnknownMember {
                        owner: owner.name(&self.models),
                        member,
                        reference: member_span,
                    });
                }
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                let unwrapped = unwrap(self);
                source.push(unwrapped);
                source.push_text(" } else { ");
                let none = self.prelude_op(PreludeOp::None, []);
                source.push(none);
                source.push_text(" }");
                self.inference.resolve(&nested)
            }
            "or_else" => {
                arity(1, &arguments)?;
                let call = self.callable_call(&mut arguments[0], &[], &owner, Vec::new())?;
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(format!(" {{ {o} }} else {{ "));
                source.push(call);
                source.push_text(" }");
                owner
            }
            "and" => {
                arity(1, &arguments)?;
                let other = Ty::Option(Box::new(self.inference.fresh()));
                self.coerce_expr(&other, &mut arguments[0])?;
                source.push_text("let __rawr_and = ");
                source.push(arguments[0].rendered_source());
                source.push_text("; if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { __rawr_and } else { ");
                let none = self.prelude_op(PreludeOp::None, []);
                source.push(none);
                source.push_text(" }");
                self.inference.resolve(&other)
            }
            "zip" => {
                arity(1, &arguments)?;
                let other_element = self.inference.fresh();
                let other = Ty::Option(Box::new(other_element.clone()));
                self.coerce_expr(&other, &mut arguments[0])?;
                source.push_text("let __rawr_zip = ");
                source.push(arguments[0].rendered_source());
                source.push_text("; if ");
                let test = is(self);
                source.push(test);
                source.push_text(" && ");
                let other_test = self.prelude_op(PreludeOp::IsSome, ["__rawr_zip".into()]);
                source.push(other_test);
                source.push_text(" { ");
                let left = unwrap(self);
                let right = self.prelude_op(PreludeOp::Unwrap, ["__rawr_zip".into()]);
                let mut pair = origin::Fragment::plain("[");
                pair.push(left);
                pair.push_text(", ");
                pair.push(right);
                pair.push_text("]");
                let some = self.prelude_op(PreludeOp::Some, [pair]);
                source.push(some);
                source.push_text(" } else { ");
                let none = self.prelude_op(PreludeOp::None, []);
                source.push(none);
                source.push_text(" }");
                Ty::Option(Box::new(Ty::Tuple(Box::new([
                    element,
                    self.inference.resolve(&other_element),
                ]))))
            }
            // `Some(v)` is `Ok(v)`; `None` is `Err` of the argument.
            "ok_or" | "ok_or_else" => {
                arity(1, &arguments)?;
                let error = self.inference.fresh();
                let produced = if member.as_str() == "ok_or" {
                    self.coerce_expr(&error, &mut arguments[0])?;
                    arguments[0].rendered_source()
                } else {
                    self.callable_call(&mut arguments[0], &[], &error, Vec::new())?
                };
                // `ok_or` evaluates its argument eagerly, as Rust does.
                let eager = member.as_str() == "ok_or";
                if eager {
                    source.push_text("let __rawr_or = ");
                    source.push(produced.clone());
                    source.push_text("; ");
                }
                source.push_text("if ");
                let test = is(self);
                source.push(test);
                source.push_text(" { ");
                let unwrapped = unwrap(self);
                let ok = self.prelude_op(PreludeOp::Ok, [unwrapped]);
                source.push(ok);
                source.push_text(" } else { ");
                let err = self.prelude_op(
                    PreludeOp::Err,
                    [if eager { "__rawr_or".into() } else { produced }],
                );
                source.push(err);
                source.push_text(" }");
                Ty::Result(Box::new(element), Box::new(self.inference.resolve(&error)))
            }
            "iter" | "into_iter" => {
                arity(0, &arguments)?;
                let item = self.held_item(&value.ty, &member, element);
                let parts = [is(self), unwrap(self)];
                return Ok(self.held_iterator(source, parts, item, expression));
            }
            "as_ref" | "as_mut" => {
                arity(0, &arguments)?;
                source.push_text(o.as_str());
                if member.as_str() == "as_mut" && self.unwrap_ahead() {
                    payload_place = self.option_payload_place(&value, &element);
                }
                Ty::Option(Box::new(Ty::Reference {
                    mutable: member.as_str() == "as_mut",
                    target: Box::new(element),
                }))
            }
            // `as_deref` borrows through `Deref` (D711 step 3):
            // `Option<String>` gives `Option<&str>`, `Option<Vec<u8>>`
            // `Option<&[u8]>`, `Option<Box<T>>` `Option<&T>`.
            "as_deref" | "as_deref_mut" => {
                arity(0, &arguments)?;
                let mutable = member.as_str() == "as_deref_mut";
                let reference = Ty::Reference {
                    mutable,
                    target: Box::new(self.inference.resolve(&element)),
                };
                let deref = self.deref_reference(&reference, false);
                let payload = match &deref {
                    Some((_, std_impl::DerefCall::Program(_))) if mutable => {
                        self.payload_deref_mut(&value, &element, member_span)?
                    }
                    _ => None,
                };
                match deref {
                    Some((target, std_impl::DerefCall::Value)) => {
                        source.push_text(o.as_str());
                        Ty::Option(Box::new(target))
                    }
                    // A program's `deref_mut` runs on the payload where it
                    // is, and its `&mut` is stored in the `Some`.
                    Some((target, std_impl::DerefCall::Program(_)))
                        if let Some(payload) = payload =>
                    {
                        source.push_text("if ");
                        let test = is(self);
                        source.push(test);
                        source.push_text(" { ");
                        let some = self.prelude_op(PreludeOp::Some, [payload]);
                        source.push(some);
                        source.push_text(" } else { ");
                        let none = self.prelude_op(PreludeOp::None, []);
                        source.push(none);
                        source.push_text(" }");
                        lent = false;
                        Ty::Option(Box::new(target))
                    }
                    // A program's `deref` runs on the value inside.
                    Some((target, std_impl::DerefCall::Program(call))) if !mutable => {
                        source.push_text("if ");
                        let test = is(self);
                        source.push(test);
                        source.push_text(" { ");
                        let unwrapped = unwrap(self);
                        let dereferenced = Self::std_call(&call, unwrapped, &[]);
                        let some = self.prelude_op(PreludeOp::Some, [dereferenced]);
                        source.push(some);
                        source.push_text(" } else { ");
                        let none = self.prelude_op(PreludeOp::None, []);
                        source.push(none);
                        source.push_text(" }");
                        Ty::Option(Box::new(target))
                    }
                    Some(_) => {
                        return Err(Error::NotYet {
                            path: format!("Option::{member}").into(),
                            reference: member_span,
                        });
                    }
                    None => {
                        return Err(Error::UnknownMember {
                            owner: owner.name(&self.models),
                            member,
                            reference: member_span,
                        });
                    }
                }
            }
            "copied" | "cloned" => {
                arity(0, &arguments)?;
                let Ty::Reference { target, .. } = self.inference.resolve(&element) else {
                    return Err(Error::UnknownMember {
                        owner: owner.name(&self.models),
                        member,
                        reference: member_span,
                    });
                };
                if member.as_str() == "copied"
                    && !self.type_provides(&target, capability::Kind::Copy)
                {
                    return Err(Error::MissingCapability {
                        owner: target.name(&self.models),
                        capability: "Copy".into(),
                        operation: member_span,
                        derive: matches!(target.as_ref(), Ty::Script(..)),
                        declared: self.declared_name(target.as_ref()),
                        required_by: None,
                        formatted: None,
                        chain: rawr_resolve::Chain::default(),
                    });
                }
                source.push_text(o.as_str());
                Ty::Option(target)
            }
            "clone" => {
                arity(0, &arguments)?;
                source.push_text(o.as_str());
                owner
            }
            "take" | "replace" => {
                arity(usize::from(member.as_str() == "replace"), &arguments)?;
                let Some(lvalue) = value.lvalue.clone() else {
                    return Err(
                        self.unsupported("`take` or `replace` on a value that is not a place")
                    );
                };
                // `Option::take(&mut self)` borrows its receiver for the call.
                self.mutable_use(&value, member_span);
                let replacement = match arguments.first_mut() {
                    Some(argument) => {
                        self.coerce_expr(&element, argument)?;
                        let argument = argument.rendered_source();
                        self.prelude_op(PreludeOp::Some, [argument])
                    }
                    None => self.prelude_op(PreludeOp::None, []),
                };
                let assignment = self.assign_place(&lvalue, replacement, value.span)?;
                source.push(assignment);
                source.push_text(format!(" {o}"));
                owner
            }
            // `&mut self -> &mut T`: the payload's place, after the
            // receiver is given a value: always by `insert`, when it is
            // `None` by the others.
            "insert" | "get_or_insert" | "get_or_insert_with" | "get_or_insert_default" => {
                let given = matches!(member.as_str(), "insert" | "get_or_insert");
                arity(
                    usize::from(given) + usize::from(member.as_str() == "get_or_insert_with"),
                    &arguments,
                )?;
                let Some(lvalue) = value.lvalue.clone() else {
                    return Err(self.unsupported(
                        "an `Option` method giving `&mut` of its payload on a value that is not \
                         a place",
                    ));
                };
                self.mutable_use(&value, member_span);
                let produced = match member.as_str() {
                    "get_or_insert_with" => {
                        self.callable_call(&mut arguments[0], &[], &element, Vec::new())?
                    }
                    "get_or_insert_default" => self.default_source(&element, member_span)?,
                    _ => {
                        self.coerce_expr(&element, &mut arguments[0])?;
                        arguments[0].rendered_source()
                    }
                };
                let some = self.prelude_op(PreludeOp::Some, [produced]);
                let assignment = self.assign_place(&lvalue, some, value.span)?;
                let mut setup = origin::Fragment::default();
                if member.as_str() == "insert" {
                    setup.push(assignment);
                } else {
                    let test = self.prelude_op(PreludeOp::IsSome, [value.rendered_source()]);
                    setup.push_text("if !");
                    setup.push(test);
                    setup.push_text(" { ");
                    setup.push(assignment);
                    setup.push_text(" }");
                }
                source.push(setup.clone());
                source.push_text(" ");
                let payload = self.prelude_op(PreludeOp::Unwrap, [value.rendered_source()]);
                source.push(payload);
                payload_place = self.option_payload_place(&value, &element).map(|place| {
                    let mut nested = places::as_nested(&place);
                    nested.steps.insert(0, PlaceStep::Setup(setup));
                    Lvalue::Nested(Box::new(nested))
                });
                Ty::Reference {
                    mutable: true,
                    target: Box::new(element),
                }
            }
            _ => {
                return Err(Error::UnknownMember {
                    owner: owner.name(&self.models),
                    member,
                    reference: member_span,
                })
            }
        };
        source.push_text(" }");
        // A block is not an `if` condition in the legacy parser.
        let source = source.surrounded("(", ")");
        // `v.get_mut(i).unwrap()` is the element's place, which the
        // `Option` locates: it is evaluated, panicking on `None`, each time
        // the place is reached.
        // `o.unwrap()` of an `Option` that holds a stored `&mut` is the
        // reference, moved out (`stored.rs`).
        let stored = keeps_place && (self.holds_stored(&value) || self.stored_temporary(&value));
        let place = match &value.lvalue {
            Some(lvalue) if keeps_place && !stored && !matches!(lvalue, Lvalue::Slice(_)) => {
                let mut nested = places::as_nested(lvalue);
                let mut setup = source.clone();
                setup.push_text(";");
                nested.steps.insert(0, PlaceStep::Setup(setup));
                Some(Lvalue::Nested(Box::new(nested)))
            }
            _ => payload_place,
        };
        if lent
            && matches!(
                member.as_str(),
                "as_mut"
                    | "as_deref_mut"
                    | "insert"
                    | "get_or_insert"
                    | "get_or_insert_with"
                    | "get_or_insert_default"
            )
        {
            self.lend_place(&value, expression);
        }
        let mut parsed = self.operator_expr(source, ty, expression);
        if stored {
            return Ok(self.through_stored(parsed));
        }
        if place.is_some() {
            parsed.lvalue = place;
        }
        Ok(parsed)
    }

    /// Whether `.unwrap()` or `.expect(..)` comes next.
    fn unwrap_ahead(&self) -> bool {
        let mut ahead = self.input.clone();
        let mut next = || ahead.next().map_or(Token::EOF, |(token, _)| token);
        next() == Token::Period
            && matches!(next(), Token::Identifier(name) if matches!(name.as_str(), "unwrap" | "expect"))
            && matches!(next(), Token::Unit | Token::LeftParen)
    }

    /// The place of the payload of `value`, an `Option` of `element` that
    /// is a place: read as its `Some`'s value, stored as `Some` of the
    /// value stored, as `*o.as_mut().unwrap() += 1` changes it (#1001).
    fn option_payload_place(&mut self, value: &ParsedExpr, element: &Ty) -> Option<Lvalue> {
        let lvalue = value.lvalue.as_ref()?;
        let place = self.temporary("place");
        let stored = self.temporary("stored");
        let read = self.prelude_op(PreludeOp::Unwrap, [origin::Fragment::plain(place.clone())]);
        let store = self.prelude_op(PreludeOp::Some, [origin::Fragment::plain(stored.clone())]);
        let step = PlaceStep::Accessor {
            place,
            stored,
            read,
            store: lvalue::Store::Written(store),
        };
        Some(match lvalue {
            Lvalue::Binding { binding, .. } => Lvalue::Nested(Box::new(lvalue::Nested {
                binding: binding.clone(),
                base: origin::Fragment::plain(binding.to_string()),
                steps: vec![step],
                ty: element.clone(),
            })),
            Lvalue::Slice(_) => return None,
            lvalue => lvalue::nested_step(lvalue, step, element.clone()),
        })
    }

    /// `o.as_deref_mut()`'s payload, of the place `value` of an
    /// `Option<element>` whose type has the program's `DerefMut`: the
    /// reference its `deref_mut` gives, called on the payload where it is,
    /// as a `&mut` stored in a value is (`store_borrow`). `None` for a
    /// value that is no place, or a type without `DerefMut`.
    fn payload_deref_mut(
        &mut self,
        value: &ParsedExpr,
        element: &Ty,
        member_span: Span,
    ) -> Result<Option<origin::Fragment>, Error> {
        let Some(lvalue) = value
            .lvalue
            .as_ref()
            .filter(|lvalue| !matches!(lvalue, Lvalue::Slice(_)))
        else {
            return Ok(None);
        };
        let element = self.inference.resolve(element);
        let Ty::Script(id, _) = element else {
            return Ok(None);
        };
        if !matches!(
            self.deref_target(&element, true),
            Some((_, std_impl::DerefCall::Program(_)))
        ) {
            return Ok(None);
        }
        // An option's `Some` value is the step `0` of a place's path.
        let step = PlaceStep::Path {
            path: "0".into(),
            call: None,
        };
        let place = places::place_step(lvalue, step, element.clone());
        let read = self.prelude_op(PreludeOp::Unwrap, [value.rendered_source()]);
        let mut payload = self.operator_expr(read, element, value.span);
        payload.lvalue = Some(place);
        let name = self.models.definition(id).name().into();
        let called = postfix::call_owner_method(
            self,
            payload,
            id,
            name,
            &"deref_mut".into(),
            member_span,
            Vec::new(),
            member_span.end(),
        )?;
        let Ok(mut dereferenced) = called else {
            unreachable!("`DerefMut` has `deref_mut`");
        };
        self.store_borrow(&mut dereferenced)?;
        Ok(Some(dereferenced.rendered_source()))
    }

    /// `b.then_some(v)` (`v` evaluated eagerly, as Rust does) and
    /// `b.then(|| v)`: `Some(v)` when `b`, else `None`.
    pub(super) fn parse_bool_method(
        &mut self,
        value: ParsedExpr,
        member: ImmutableString,
    ) -> Result<ParsedExpr, Error> {
        let (mut arguments, end) =
            self.parse_std_arguments(&Ty::Bool, &member, "`bool` method arguments")?;
        let expression = span(value.span.start(), end);
        let [argument] = arguments.as_mut_slice() else {
            return Err(Error::argument_count(
                Callee::Method,
                rawr_resolve::Qualified("bool", &member).to_string(),
                1,
                arguments.len(),
                expression,
            ));
        };
        let element = self.inference.fresh();
        let produced = if member.as_str() == "then_some" {
            self.coerce_expr(&element, argument)?;
            argument.rendered_source()
        } else {
            self.callable_call(argument, &[], &element, Vec::new())?
        };
        let b = self.temporary("bool");
        let mut source = origin::Fragment::plain(format!("{{ let {b} = "));
        source.push(value.rendered_source());
        source.push_text("; ");
        let eager = member.as_str() == "then_some";
        if eager {
            source.push_text("let __rawr_some = ");
            source.push(produced.clone());
            source.push_text("; ");
        }
        source.push_text(format!("if {b} {{ "));
        let some = self.prelude_op(
            PreludeOp::Some,
            [if eager {
                "__rawr_some".into()
            } else {
                produced
            }],
        );
        source.push(some);
        source.push_text(" } else { ");
        let none = self.prelude_op(PreludeOp::None, []);
        source.push(none);
        source.push_text(" } }");
        let ty = Ty::Option(Box::new(self.inference.resolve(&element)));
        Ok(self.operator_expr(source.surrounded("(", ")"), ty, expression))
    }

    /// The `Result` methods Rust code reaches for, as Rust names them.
    /// Each composes the runtime primitives; arguments are evaluated once,
    /// after the receiver.
    pub(super) fn parse_result_method(
        &mut self,
        mut value: ParsedExpr,
        ok: Ty,
        err: Ty,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let owner = Ty::Result(Box::new(ok.clone()), Box::new(err.clone()));
        self.script_callables = true;
        // The error type of a `try_into()` whose target is known, which
        // `unwrap` and `expect` show.
        if matches!(self.inference.resolve(&err), Ty::Infer(_)) {
            self.settle_try_from_errors();
        }
        let (mut arguments, end) =
            self.parse_std_arguments(&owner, &member, "`Result` method arguments")?;
        self.builtin_enum_receiver(
            &mut value,
            Some((&ok, &err)),
            &member,
            &arguments,
            member_span,
        )?;
        let expression = span(value.span.start(), end);
        let arity = |expected: usize, arguments: &[ParsedExpr]| {
            if arguments.len() == expected {
                Ok(())
            } else {
                Err(Error::argument_count(
                    Callee::Method,
                    rawr_resolve::Qualified("Result", &member).to_string(),
                    expected,
                    arguments.len(),
                    span(member_span.start(), end),
                ))
            }
        };
        // `unwrap` and `expect` show the other variant's value, so it must be
        // `Debug`, as in Rust.
        let debug = |this: &mut Self, ty: &Ty| {
            // A `parse` whose target is still open: each error it can have
            // is `Debug`. A closure's error its `?` converts into is settled
            // when the body ends, and is rustc's E0282 if nothing fixes it.
            let open = this.inference.resolve(ty);
            let pending = matches!(open, Ty::Infer(_))
                && (this
                    .pending_parses
                    .iter()
                    .any(|(_, error, ..)| this.inference.resolve(error) == open)
                    || this.pending_conversions.iter().any(|conversion| {
                        conversion.try_error && this.inference.resolve(&conversion.target) == open
                    }));
            // A `try_into()` whose target is still open: its error is the
            // selected `TryFrom` impl's, whose `Debug` is proved once the
            // impl is chosen, as rustc's obligation waits for it.
            let selected = matches!(open, Ty::Infer(_))
                && this.pending_conversions.iter().any(|conversion| {
                    conversion
                        .try_from
                        .as_ref()
                        .is_some_and(|try_into| this.inference.resolve(&try_into.error) == open)
                });
            if selected {
                this.pending_bounds
                    .push((open, capability::Kind::Debug, member_span, None));
                return Ok(());
            }
            if pending || this.type_provides(ty, capability::Kind::Debug) {
                Ok(())
            } else {
                Err(Error::MissingCapability {
                    owner: this.inference.resolve(ty).name(&this.models),
                    capability: "Debug".into(),
                    operation: member_span,
                    derive: matches!(this.inference.resolve(ty), Ty::Script(..)),
                    declared: this.declared_name(&this.inference.resolve(ty)),
                    required_by: None,
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                })
            }
        };
        let r = self.temporary("result");
        let is = |this: &mut Self| this.prelude_op(PreludeOp::IsOk, [r.as_str().into()]);
        let value_of = |this: &mut Self| this.prelude_op(PreludeOp::UnwrapOk, [r.as_str().into()]);
        let error_of = |this: &mut Self| this.prelude_op(PreludeOp::UnwrapErr, [r.as_str().into()]);
        let mut source = origin::Fragment::plain(format!("{{ let {r} = "));
        source.push(value.rendered_source());
        source.push_text("; ");
        // `if is_ok { then } else { otherwise }`.
        let branch = |source: &mut origin::Fragment,
                      test: origin::Fragment,
                      then: origin::Fragment,
                      otherwise: origin::Fragment| {
            source.push_text("if ");
            source.push(test);
            source.push_text(" { ");
            source.push(then);
            source.push_text(" } else { ");
            source.push(otherwise);
            source.push_text(" }");
        };
        let ty = match member.as_str() {
            "is_ok" | "is_err" => {
                arity(0, &arguments)?;
                if member.as_str() == "is_err" {
                    source.push_text("!");
                }
                let test = is(self);
                source.push(test);
                Ty::Bool
            }
            "is_ok_and" | "is_err_and" => {
                arity(1, &arguments)?;
                let (input, operand, negate) = if member.as_str() == "is_ok_and" {
                    (ok.clone(), value_of(self), "")
                } else {
                    (err.clone(), error_of(self), "!")
                };
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&input),
                    &Ty::Bool,
                    vec![operand],
                )?;
                let test = is(self);
                source.push_text(negate);
                source.push(test);
                source.push_text(" && ");
                source.push(call);
                Ty::Bool
            }
            "ok" | "err" => {
                arity(0, &arguments)?;
                let test = is(self);
                let none = self.prelude_op(PreludeOp::None, []);
                if member.as_str() == "ok" {
                    let inner = value_of(self);
                    let some = self.prelude_op(PreludeOp::Some, [inner]);
                    branch(&mut source, test, some, none);
                    Ty::Option(Box::new(ok))
                } else {
                    let inner = error_of(self);
                    let some = self.prelude_op(PreludeOp::Some, [inner]);
                    branch(&mut source, test, none, some);
                    Ty::Option(Box::new(err))
                }
            }
            "unwrap" | "unwrap_err" => {
                arity(0, &arguments)?;
                if member.as_str() == "unwrap" {
                    debug(self, &err)?;
                    let unwrapped = value_of(self);
                    source.push(unwrapped);
                    ok
                } else {
                    debug(self, &ok)?;
                    let unwrapped = error_of(self);
                    source.push(unwrapped);
                    err
                }
            }
            "expect" | "expect_err" => {
                arity(1, &arguments)?;
                self.coerce_expr(&Ty::Str, &mut arguments[0])?;
                let (op, other, ty) = if member.as_str() == "expect" {
                    (PreludeOp::ExpectOk, &err, ok.clone())
                } else {
                    (PreludeOp::ExpectErr, &ok, err.clone())
                };
                debug(self, other)?;
                let expected =
                    self.prelude_op(op, [r.as_str().into(), arguments[0].rendered_source()]);
                source.push(expected);
                ty
            }
            "unwrap_or" => {
                arity(1, &arguments)?;
                self.coerce_expr(&ok, &mut arguments[0])?;
                source.push_text("let __rawr_or = ");
                source.push(arguments[0].rendered_source());
                source.push_text("; ");
                let test = is(self);
                let unwrapped = value_of(self);
                branch(&mut source, test, unwrapped, "__rawr_or".into());
                ok
            }
            "unwrap_or_default" => {
                arity(0, &arguments)?;
                let default = self.default_source(&ok, member_span)?;
                let test = is(self);
                let unwrapped = value_of(self);
                branch(&mut source, test, unwrapped, default);
                ok
            }
            "unwrap_or_else" => {
                arity(1, &arguments)?;
                let error = error_of(self);
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&err),
                    &ok,
                    vec![error],
                )?;
                let test = is(self);
                let unwrapped = value_of(self);
                branch(&mut source, test, unwrapped, call);
                ok
            }
            // `Err` passes through `map` and `and_then` unchanged, and `Ok`
            // through `map_err` and `or_else`: at runtime it is the receiver.
            "map" | "and_then" => {
                arity(1, &arguments)?;
                let output = self.inference.fresh();
                let expected = if member.as_str() == "map" {
                    output.clone()
                } else {
                    Ty::Result(Box::new(output.clone()), Box::new(err.clone()))
                };
                let operand = value_of(self);
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&ok),
                    &expected,
                    vec![operand],
                )?;
                let produced = if member.as_str() == "map" {
                    self.prelude_op(PreludeOp::Ok, [call])
                } else {
                    call
                };
                let test = is(self);
                branch(&mut source, test, produced, r.as_str().into());
                Ty::Result(Box::new(self.inference.resolve(&output)), Box::new(err))
            }
            "map_err" | "or_else" => {
                arity(1, &arguments)?;
                let output = self.inference.fresh();
                let expected = if member.as_str() == "map_err" {
                    output.clone()
                } else {
                    Ty::Result(Box::new(ok.clone()), Box::new(output.clone()))
                };
                let operand = error_of(self);
                let call = self.callable_call(
                    &mut arguments[0],
                    std::slice::from_ref(&err),
                    &expected,
                    vec![operand],
                )?;
                let produced = if member.as_str() == "map_err" {
                    self.prelude_op(PreludeOp::Err, [call])
                } else {
                    call
                };
                let test = is(self);
                branch(&mut source, test, r.as_str().into(), produced);
                Ty::Result(Box::new(ok), Box::new(self.inference.resolve(&output)))
            }
            "iter" | "into_iter" => {
                arity(0, &arguments)?;
                let item = self.held_item(&value.ty, &member, ok);
                let parts = [is(self), value_of(self)];
                return Ok(self.held_iterator(source, parts, item, expression));
            }
            "as_ref" | "as_mut" => {
                arity(0, &arguments)?;
                source.push_text(r.as_str());
                let mutable = member.as_str() == "as_mut";
                Ty::Result(
                    Box::new(Ty::Reference {
                        mutable,
                        target: Box::new(ok),
                    }),
                    Box::new(Ty::Reference {
                        mutable,
                        target: Box::new(err),
                    }),
                )
            }
            // `as_deref` borrows the `Ok` value through `Deref`, as
            // `Option`'s does: `Result<String, E>` gives `Result<&str, &E>`.
            "as_deref" | "as_deref_mut" => {
                arity(0, &arguments)?;
                let mutable = member.as_str() == "as_deref_mut";
                let reference = Ty::Reference {
                    mutable,
                    target: Box::new(self.inference.resolve(&ok)),
                };
                let err = Box::new(Ty::Reference {
                    mutable,
                    target: Box::new(err),
                });
                match self.deref_reference(&reference, false) {
                    Some((target, std_impl::DerefCall::Value)) => {
                        source.push_text(r.as_str());
                        Ty::Result(Box::new(target), err)
                    }
                    // A program's `deref` runs on the `Ok` value.
                    Some((target, std_impl::DerefCall::Program(call))) if !mutable => {
                        let test = is(self);
                        let unwrapped = value_of(self);
                        let dereferenced = Self::std_call(&call, unwrapped, &[]);
                        let produced = self.prelude_op(PreludeOp::Ok, [dereferenced]);
                        branch(&mut source, test, produced, r.as_str().into());
                        Ty::Result(Box::new(target), err)
                    }
                    Some(_) => {
                        return Err(Error::NotYet {
                            path: format!("Result::{member}").into(),
                            reference: member_span,
                        });
                    }
                    None => {
                        return Err(Error::UnknownMember {
                            owner: owner.name(&self.models),
                            member,
                            reference: member_span,
                        });
                    }
                }
            }
            "clone" => {
                arity(0, &arguments)?;
                source.push_text(r.as_str());
                owner
            }
            _ => {
                return Err(Error::UnknownMember {
                    owner: owner.name(&self.models),
                    member,
                    reference: member_span,
                })
            }
        };
        source.push_text(" }");
        if matches!(member.as_str(), "as_mut" | "as_deref_mut") {
            self.lend_place(&value, expression);
        }
        // A block is not an `if` condition in the legacy parser.
        Ok(self.operator_expr(source.surrounded("(", ")"), ty, expression))
    }

    /// `o.as_mut()` of a place `o`: the value at `expression` lends `&mut`
    /// to the place's parts, which a pattern binds as `Some(x)` of
    /// `&mut o` does (`pattern_place`).
    pub(super) fn lend_place(&mut self, value: &ParsedExpr, expression: Span) {
        if let Some(lvalue) = &value.lvalue
            && !matches!(lvalue, Lvalue::Slice(_))
        {
            self.lent_places.insert(expression, lvalue.clone());
        }
    }

    /// A call of the closure or `fn` argument `callable` with `operands`,
    /// checked as `fn(inputs) -> output`.
    pub(super) fn callable_call(
        &mut self,
        callable: &mut ParsedExpr,
        inputs: &[Ty],
        output: &Ty,
        operands: Vec<origin::Fragment>,
    ) -> Result<origin::Fragment, Error> {
        let expected = Ty::Fn {
            inputs: inputs.into(),
            output: Box::new(output.clone()),
        };
        self.coerce_expr(&expected, callable)?;
        let mut call = callable.rendered_source().surrounded("(", ")");
        call.push_text(".__rawr_call(");
        call.push(origin::Fragment::join(operands, ", "));
        call.push_text(")");
        Ok(call)
    }

    /// The value of `T::default()`, for `unwrap_or_default`.
    pub(super) fn default_source(
        &mut self,
        ty: &Ty,
        span: Span,
    ) -> Result<origin::Fragment, Error> {
        let ty = self.inference.resolve(ty);
        Ok(match &ty {
            Ty::Unit => "()".into(),
            Ty::Bool => "false".into(),
            Ty::Char => "'\\0'".into(),
            Ty::Int(_) => "0".into(),
            Ty::Float(_) => "0.0".into(),
            Ty::String | Ty::Str => "\"\"".into(),
            Ty::Array {
                kind: sequence::Kind::Vec | sequence::Kind::Deque,
                ..
            }
            | Ty::Keyed(..) => "[]".into(),
            Ty::Array {
                element,
                kind: sequence::Kind::Array(sequence::Length::Fixed(length)),
            } => {
                let element = self.default_source(element, span)?;
                origin::Fragment::join(vec![element; *length], ", ").surrounded("[", "]")
            }
            Ty::Option(_) => self.prelude_op(PreludeOp::None, []),
            // A generic parameter's, as a derived `Default`'s field of type
            // `T` gives: the default dispatcher run with its witness.
            Ty::Param(name, _) if self.type_provides(&ty, capability::Kind::Default) => {
                self.capture_witnesses();
                format!("{DEFAULT_DISPATCHER}({})", witness_variable(name)).into()
            }
            // `Range<T>`'s derived `Default`, `T`'s default at both ends,
            // and `RangeFull`.
            Ty::Range(element) => {
                let bound = self.default_source(element, span)?;
                match self.inference.resolve(element) {
                    Ty::Char => self.prelude_op(
                        PreludeOp::RangeNew,
                        [
                            rawr_runtime::std_value::range::CHAR_RANGE
                                .to_string()
                                .into(),
                            bound.clone(),
                            bound,
                        ],
                    ),
                    _ => {
                        let mut value = bound.clone().surrounded("(", ")");
                        value.push_text(" .. ");
                        value.push(bound.surrounded("(", ")"));
                        value.surrounded("(", ")")
                    }
                }
            }
            Ty::OpenRange(rawr_runtime::std_value::range::Open::Full, _) => self.prelude_op(
                PreludeOp::RangeNew,
                [
                    rawr_runtime::std_value::range::Open::Full
                        .code()
                        .to_string()
                        .into(),
                    "()".into(),
                    "()".into(),
                ],
            ),
            Ty::Time(Time::Duration) => self.prelude_op(
                PreludeOp::Time,
                [
                    "()".into(),
                    time_code("ZERO").to_string().into(),
                    "()".into(),
                ],
            ),
            Ty::Boxed(target) => self.default_source(target, span)?,
            // `Rc::default()`: a new allocation of the value's default, and
            // `Weak::new()`.
            Ty::Counted(_, target) => {
                let value = self.default_source(target, span)?;
                self.prelude_op(PreludeOp::CountedNew, [value])
            }
            Ty::Weak(..) => self.prelude_op(PreludeOp::WeakNew, []),
            Ty::Reverse(inner) => {
                let value = self.default_source(inner, span)?;
                self.prelude_op(PreludeOp::ReverseWrap, [value])
            }
            Ty::Cell(kind, inner) => {
                let value = self.default_source(inner, span)?;
                self.prelude_op(kind.new_op(), [value])
            }
            Ty::Tuple(members) => {
                let members = members
                    .iter()
                    .map(|member| self.default_source(member, span))
                    .collect::<Result<Vec<_>, _>>()?;
                origin::Fragment::join(members, ", ").surrounded("[", "]")
            }
            Ty::Script(id, arguments) => {
                let model = self.models.definition(*id).clone();
                self.require_capability(&model, capability::Kind::Default, span)?;
                // A hand-written `impl Default` runs.
                if let Some(definition) = self
                    .models
                    .std_impl_at(*id, arguments, "Default", "default")
                    .cloned()
                {
                    // An impl compiled per instantiation, as native code's
                    // mention of `Content<grid::Message>` makes `impl<'a,
                    // Message> Default for Content<'a, Message>` (D869), runs
                    // its instance at the type's arguments (D629).
                    #[cfg(feature = "rust-import")]
                    let definition = {
                        let substitution =
                            self.method_substitution(&definition, Some(&ty), span)?;
                        self.bind_method_instance(definition, &substitution, span)?
                    };
                    return Ok(origin::Fragment::call(method_name(&definition), []));
                }
                // A derived `Default` with a field whose `Default` runs code
                // is the struct of each field's `Default`, built each time.
                // So is a generic struct's with a field whose `Default` is
                // its argument's, as `content: T` of `Preedit<T>`, at the
                // type's arguments.
                if let Nominal::Struct { definition, item } = &model
                    && if item.generics.is_empty() {
                        !self.models.default_folds(&ty, &mut Vec::new())
                    } else {
                        default_value(&model, &self.models, &mut Vec::new()).is_none()
                    }
                {
                    // Reused only while its fields are as they were (#1885).
                    #[cfg(feature = "rust-import")]
                    self.read_fields(definition);
                    let fields = self
                        .field_types(*id, arguments)
                        .iter()
                        .map(|field| self.default_source(field, span))
                        .collect::<Result<Vec<_>, _>>()?;
                    let helper = self.push_op(Op::Struct {
                        definition: definition.clone(),
                        item: Box::new(item.clone()),
                    });
                    return Ok(origin::Fragment::call(&helper, fields));
                }
                let value =
                    default_value(&model, &self.models, &mut Vec::new()).ok_or_else(|| {
                        Error::MissingCapability {
                            owner: model.name().into(),
                            capability: "Default".into(),
                            operation: span,
                            derive: true,
                            declared: None,
                            required_by: None,
                            formatted: None,
                            chain: rawr_resolve::Chain::default(),
                        }
                    })?;
                let helper = self.push_op(Op::Default {
                    value,
                    definition: model.definition().clone(),
                });
                origin::Fragment::call(&helper, [])
            }
            // A library type's own `Default`: `T::default()`, which for an
            // imported Rust type calls `<T as Default>::default()`.
            // A generic one's is the impl's at the written arguments.
            Ty::Host { proof, arguments }
                if proof
                    .definition
                    .capabilities()
                    .contains(capability::Kind::Default) =>
            {
                let owner = proof.definition.path().to_string();
                // A type only a crate's alias names, as iced's `canvas::Cache`
                // names `geometry::Cache`, has its `default` under the alias.
                #[cfg(feature = "rust-import")]
                let owner = match proof
                    .definition
                    .identity()
                    .imported()
                    .and_then(|identity| self.models.host.passing_alias(identity))
                {
                    Some(alias)
                        if self
                            .models
                            .host_items(&format!("{owner}::default"))
                            .is_none() =>
                    {
                        alias.path().to_string()
                    }
                    _ => owner,
                };
                let path = format!("{owner}::default");
                // `Default`'s `default` beside a crate trait's own of that
                // name, as a theme's `Catalog::default`: two impls' members
                // the registry holds as one path's family, of which the
                // call is the one whose trait is std's `Default`.
                #[cfg(feature = "rust-import")]
                let held = self
                    .models
                    .host_items(&path)
                    .map(<[_]>::to_vec)
                    .or_else(|| self.default_of_family(&path).map(|item| vec![item]));
                #[cfg(not(feature = "rust-import"))]
                let held = self.models.host_items(&path).map(<[_]>::to_vec);
                let Some(items) = held else {
                    if proof.definition.native_identity().is_some() {
                        return Err(Error::MissingCapability {
                            owner: ty.name(&self.models),
                            capability: "Default".into(),
                            operation: span,
                            derive: matches!(ty, Ty::Script(..)),
                            declared: self.declared_name(&ty),
                            required_by: None,
                            formatted: None,
                            chain: rawr_resolve::Chain::default(),
                        });
                    }
                    // An imported type's `default` comes from its crate's
                    // `impl Default`, demanded as `Type::default`: a native
                    // miss, which a resident check prepares for.
                    #[cfg(feature = "rust-import")]
                    return Err(self.demanded_member(owner.into(), "default", span));
                    #[cfg(not(feature = "rust-import"))]
                    return Err(Error::UnknownMember {
                        owner: owner.into(),
                        member: "default".into(),
                        reference: span,
                    });
                };
                let item_owner = self.models.item_owner(&path).cloned();
                let value = self.call_host_function(&items, item_owner, Vec::new(), span)?;
                if !arguments.is_empty() {
                    self.require_type(&ty, &value.ty, span)?;
                }
                value.rendered_source()
            }
            // A projection its bounds give `Default` and no parameter stands
            // for (`<T::A as Program>::State`): a template's instances read
            // it at their types, and its erased body is a gap (D1138.4).
            Ty::Projection(..) if self.type_provides(&ty, capability::Kind::Default) => {
                self.gap(Error::UnsupportedNominalSyntax {
                    construct: rawr_resolve::Unsupported::said(format!(
                        "`Default::default()` of `{}` in generic code",
                        ty.name(&self.models)
                    )),
                    source: span,
                })?;
                "()".into()
            }
            _ => {
                return Err(Error::MissingCapability {
                    owner: ty.name(&self.models),
                    capability: "Default".into(),
                    operation: span,
                    derive: matches!(ty, Ty::Script(..)),
                    declared: self.declared_name(&ty),
                    required_by: None,
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                })
            }
        })
    }
}

/// rustc's size in bytes of a value of `ty`, for a type whose layout Rust
/// fixes: a number, `bool`, `char`, `()` or an array of them.
pub(super) fn primitive_size(ty: &Ty) -> Option<u64> {
    Some(match ty {
        Ty::Unit => 0,
        Ty::Bool => 1,
        Ty::Char => 4,
        // An integer literal's type defaults to `i32`.
        Ty::Int(Int::Var(_)) => 4,
        Ty::Int(kind) => u64::from(kind.bits() / 8),
        Ty::Float(Float::F32) => 4,
        Ty::Float(_) => 8,
        Ty::Array {
            element,
            kind: sequence::Kind::Array(sequence::Length::Fixed(length)),
        } => primitive_size(element)?.checked_mul(u64::try_from(*length).ok()?)?,
        _ => return None,
    })
}

/// The slice methods `SliceChunks` runs, by code: each gives the slices.
pub(super) const SLICE_CHUNKS: &[&str] = &[
    "chunks",
    "windows",
    "chunks_exact",
    "rchunks",
    "rchunks_exact",
];

/// The `Vec` methods `VecMethod` runs in place, by code.
pub(super) const VEC_METHODS: &[&str] = &[
    "insert",
    "remove",
    "swap",
    "dedup",
    "drain",
    "pop",
    "store",
    "fill",
    "copy_from_slice",
    "split_off",
    "swap_remove",
    "pop_front",
    "with_capacity",
    "push",
    "clear",
    "truncate",
    "reverse",
    "append",
    "resize",
    "resize_with",
    "retain",
    "sort_by",
    "sort_unstable_by",
    "sort",
    "sort_unstable",
    "extend_move",
    "extend_copy",
    "extend_clone",
    "deque_remove",
    "swap_remove_back",
    "swap_remove_front",
    "rotate_left",
    "rotate_right",
    "reserve",
    "reserve_exact",
];

/// The `VecDeque` methods rawr runs, each as the `Vec` method of an array
/// whose back is its end, or as an operation of the deque's own (`remove`'s
/// `Option`, `range`, `as_slices`). std's others are not run yet (D712.1).
pub(super) const DEQUE_METHODS: &[(&str, &str)] = &[
    ("push_back", "push"),
    ("pop_back", "pop"),
    ("push_front", "push_front"),
    ("pop_front", "pop_front"),
    ("front", "first"),
    ("back", "last"),
    ("front_mut", "first_mut"),
    ("back_mut", "last_mut"),
    ("len", "len"),
    ("is_empty", "is_empty"),
    ("iter", "iter"),
    ("iter_mut", "iter_mut"),
    ("into_iter", "into_iter"),
    ("get", "get"),
    ("get_mut", "get_mut"),
    ("contains", "contains"),
    ("insert", "insert"),
    ("swap", "swap"),
    ("clear", "clear"),
    ("truncate", "truncate"),
    ("retain", "retain"),
    ("extend", "extend"),
    ("append", "append"),
    ("split_off", "split_off"),
    ("drain", "drain"),
    ("resize", "resize"),
    ("resize_with", "resize_with"),
    ("clone", "clone"),
    ("remove", "deque_remove"),
    ("swap_remove_back", "swap_remove_back"),
    ("swap_remove_front", "swap_remove_front"),
    ("rotate_left", "rotate_left"),
    ("rotate_right", "rotate_right"),
    ("range", "range"),
    ("as_slices", "as_slices"),
    ("make_contiguous", "as_mut_slice"),
];

/// A `VEC_METHODS` code by name.
pub(super) fn vec_method_code(name: &str) -> usize {
    VEC_METHODS
        .iter()
        .position(|method| *method == name)
        .expect("a listed `Vec` method")
}

/// `insert(i, x)`, `remove(i)`, `swap_remove(i)`, `swap(a, b)`, `dedup()` and
/// `drain(low, high, inclusive)` (`high` `-1` for an open end) on the array
/// taken by reference, with Rust's panics.
pub(super) fn vec_method(
    context: Option<&NativeCallContext<'_>>,
    args: &mut FnCallArgs,
) -> RawrResult {
    let fail = |message: String| -> RawrResult {
        Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
    };
    let code = args[1].as_int().unwrap_or(-1);
    let at = |value: &Dynamic| usize::try_from(value.as_int().unwrap_or(-1)).unwrap_or(usize::MAX);
    if let Some(place) = rawr_runtime::place::get(args[0]) {
        use rawr_runtime::place::Operation;
        let name = VEC_METHODS
            .get(usize::try_from(code).unwrap_or(usize::MAX))
            .copied();
        let (operation, indexes): (Operation, &[usize]) = match name {
            Some("insert") => (Operation::Insert, &[2, 3]),
            Some("remove") => (Operation::Remove, &[2]),
            Some("swap_remove") => (Operation::SwapRemove, &[2]),
            Some("swap") => (Operation::Swap, &[2, 3]),
            Some("pop") => (Operation::Pop, &[]),
            Some("fill") => (Operation::Fill, &[3]),
            Some("dedup") => (Operation::Dedup, &[]),
            Some("drain") => (Operation::Drain, &[2, 3, 4]),
            Some("copy_from_slice") => (Operation::CopyFromSlice, &[3]),
            Some("split_off") => (Operation::SplitOff, &[2]),
            Some("push") => (Operation::Push, &[2]),
            Some("clear") => (Operation::Clear, &[]),
            Some("truncate") => (Operation::Truncate, &[2]),
            Some("reserve") => (Operation::Reserve { exact: false }, &[2]),
            Some("reserve_exact") => (Operation::Reserve { exact: true }, &[2]),
            Some("reverse") => (Operation::Reverse, &[]),
            Some("append") => (Operation::Append, &[2]),
            Some("extend_move") => (
                Operation::Extend(rawr_runtime::place::ExtendMode::Move),
                &[2],
            ),
            Some("extend_copy") => (
                Operation::Extend(rawr_runtime::place::ExtendMode::Copy),
                &[2],
            ),
            Some("extend_clone") => (
                Operation::Extend(rawr_runtime::place::ExtendMode::Clone),
                &[2],
            ),
            Some("resize") => (Operation::Resize, &[2, 3]),
            Some("resize_with") => (Operation::ResizeWith, &[2, 3]),
            Some("retain") => (Operation::Retain, &[2]),
            Some("sort") => (Operation::Sort { stable: true }, &[]),
            Some("sort_unstable") => (Operation::Sort { stable: false }, &[]),
            Some("sort_by") => (Operation::SortBy { stable: true }, &[2]),
            Some("sort_unstable_by") => (Operation::SortBy { stable: false }, &[2]),
            _ => return Err(invariant("native sequence operation has no typed dispatch")),
        };
        let mut operands = indexes
            .iter()
            .map(|index| args[*index].take())
            .collect::<Vec<_>>();
        return match context {
            Some(context) => place.invoke_in(context, operation, &mut operands),
            None => place.invoke(operation, &mut operands),
        };
    }
    let (a, b) = (at(args[2]), at(args[3]));
    // The operands move in, as Rust's `push(x)` and `insert(i, x)` do.
    let first = args[2].take();
    let value = args[3].take();
    let inclusive = args[4].as_bool().unwrap_or(false);
    let mut array = args[0]
        .as_array_mut()
        .map_err(|_| invariant("a `Vec` is not an array at runtime"))?;
    let len = array.len();
    match VEC_METHODS
        .get(usize::try_from(code).unwrap_or(usize::MAX))
        .copied()
    {
        Some("extend_move" | "extend_copy" | "extend_clone") => {
            array.extend(
                first
                    .into_array()
                    .map_err(|_| invariant("an extend source is not an array"))?,
            );
            Ok(Dynamic::UNIT)
        }
        Some("push") => {
            array.push(first);
            Ok(Dynamic::UNIT)
        }
        Some("clear") => {
            array.clear();
            Ok(Dynamic::UNIT)
        }
        Some("truncate") => {
            array.truncate(a);
            Ok(Dynamic::UNIT)
        }
        Some("reserve") => {
            array.reserve(a);
            Ok(Dynamic::UNIT)
        }
        Some("reserve_exact") => {
            array.reserve_exact(a);
            Ok(Dynamic::UNIT)
        }
        Some("reverse") => {
            array.reverse();
            Ok(Dynamic::UNIT)
        }
        Some("append") => {
            let mut incoming = first
                .into_array()
                .map_err(|_| invariant("an append operand is not an array"))?;
            array.append(&mut incoming);
            Ok(Dynamic::UNIT)
        }
        Some("insert") if a > len => fail(format!(
            "insertion index (is {a}) should be <= len (is {len})"
        )),
        Some("insert") => {
            array.insert(a, value);
            Ok(Dynamic::UNIT)
        }
        Some("remove") if a >= len => {
            fail(format!("removal index (is {a}) should be < len (is {len})"))
        }
        Some("remove") => Ok(array.remove(a)),
        Some("swap_remove") if a >= len => fail(format!(
            "swap_remove index (is {a}) should be < len (is {len})"
        )),
        Some("swap_remove") => Ok(array.swap_remove(a)),
        // A new `Vec` with room for `a` items, as `VecCapacity` reads it
        // back; it grows by doubling from 4, as Rust's does.
        Some("with_capacity") => Ok(Dynamic::from_array(rawr_runtime::Array::with_capacity(a))),
        Some("swap") => match [a, b].into_iter().find(|index| *index >= len) {
            Some(index) => fail(format!(
                "index out of bounds: the len is {len} but the index is {index}"
            )),
            None => {
                array.swap(a, b);
                Ok(Dynamic::UNIT)
            }
        },
        Some("dedup") => {
            array.dedup_by(|later, earlier| equal_value(earlier, later));
            Ok(Dynamic::UNIT)
        }
        Some("pop") => Ok(match array.pop() {
            Some(last) => rawr_runtime::option::some(last),
            None => rawr_runtime::option::none(),
        }),
        // A deque's removals, `None` past its end.
        Some("deque_remove" | "swap_remove_back" | "swap_remove_front") if a >= len => {
            Ok(rawr_runtime::option::none())
        }
        Some("deque_remove") => Ok(rawr_runtime::option::some(array.remove(a))),
        Some("swap_remove_back") => Ok(rawr_runtime::option::some(array.swap_remove(a))),
        Some("swap_remove_front") => {
            array.swap(0, a);
            Ok(rawr_runtime::option::some(array.remove(0)))
        }
        Some("rotate_left" | "rotate_right") if a > len => {
            fail("assertion failed: n <= self.len()".into())
        }
        Some("rotate_left") => {
            array.rotate_left(a);
            Ok(Dynamic::UNIT)
        }
        Some("rotate_right") => {
            array.rotate_right(a);
            Ok(Dynamic::UNIT)
        }
        Some("pop_front") if array.is_empty() => Ok(rawr_runtime::option::none()),
        Some("pop_front") => Ok(rawr_runtime::option::some(array.remove(0))),
        // A changed copy of `array[a..]` stored back over it.
        Some("store") => {
            let copy = value.into_array().unwrap_or_default();
            for (slot, element) in array.iter_mut().skip(a).zip(copy) {
                *slot = element;
            }
            Ok(Dynamic::UNIT)
        }
        Some("fill") => {
            array.fill(value);
            Ok(Dynamic::UNIT)
        }
        Some("split_off") if a > len => fail(format!(
            "`at` split index (is {a}) should be <= len (is {len})"
        )),
        Some("split_off") => Ok(Dynamic::from_array(array.split_off(a))),
        Some("copy_from_slice") => {
            let source = value.into_array().unwrap_or_default();
            if source.len() != len {
                return fail(format!(
                    "source slice length ({}) does not match destination slice length ({len})",
                    source.len()
                ));
            }
            *array = source;
            Ok(Dynamic::UNIT)
        }
        Some("drain") => {
            let high = (b != usize::MAX).then_some(b);
            match drain_window(a, high, inclusive, len) {
                Ok((low, high)) => Ok(Dynamic::from_array(array.drain(low..high).collect())),
                Err(message) => fail(message),
            }
        }
        _ => Err(invariant("an unknown `Vec` method")),
    }
}

/// The `String` methods `StrChange` runs in place, by code.
/// Whether `member` is a method Rawr's string has, as `str` or `String`
/// does (`parse_string_method`).
#[cfg(feature = "rust-import")]
pub(super) fn is_string_method(member: &str) -> bool {
    STR_CHANGES.contains(&member)
        || STR_PIECES.contains(&member)
        || STR_METHODS.iter().any(|(name, ..)| *name == member)
        || matches!(
            member,
            "parse" | "as_mut_str" | "drain" | "replace_range" | "to_string" | "clone"
        )
}

pub(super) const STR_CHANGES: &[&str] = &[
    "pop",
    "clear",
    "insert",
    "insert_str",
    "remove",
    "truncate",
    "split_off",
    "push",
    "push_str",
    "retain",
    "drain",
    "replace_range",
    "make_ascii_uppercase",
    "make_ascii_lowercase",
];

/// `STR_CHANGES`' `code` on the string taken by reference, by bytes and
/// with Rust's panics.
pub(super) fn str_change(
    context: Option<&NativeCallContext<'_>>,
    args: &mut FnCallArgs,
) -> RawrResult {
    let fail = |message: String| -> RawrResult {
        Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
    };
    let code = usize::try_from(args[1].as_int().unwrap_or(-1)).unwrap_or(usize::MAX);
    let at = usize::try_from(args[2].as_int().unwrap_or(-1)).unwrap_or(usize::MAX);
    let operand = args[3].clone();
    let name = STR_CHANGES.get(code).copied().unwrap_or_default();
    if matches!(name, "drain" | "replace_range") {
        return str_range_change(context, args[0], name, at, operand);
    }
    // `str`'s own changes in place, which a `String` reaches through its
    // `DerefMut`.
    if let Some(change) = match name {
        "make_ascii_uppercase" => Some(str::make_ascii_uppercase as fn(&mut str)),
        "make_ascii_lowercase" => Some(str::make_ascii_lowercase as fn(&mut str)),
        _ => None,
    } {
        if let Some(place) = rawr_runtime::place::get(args[0]) {
            let mut text = rawr_runtime::place::text::copied(args[0])?;
            change(&mut text);
            let mut operands = [Dynamic::from(ImmutableString::from(text))];
            return match context {
                Some(context) => place.invoke_in(
                    context,
                    rawr_runtime::place::Operation::Store,
                    &mut operands,
                ),
                None => place.invoke(rawr_runtime::place::Operation::Store, &mut operands),
            };
        }
        let mut text = args[0]
            .write_lock::<ImmutableString>()
            .ok_or_else(|| invariant("a `String` is not a string at runtime"))?;
        change(text.make_mut());
        return Ok(Dynamic::UNIT);
    }
    if let Some(place) = rawr_runtime::place::get(args[0]) {
        use rawr_runtime::place::Operation;
        let (operation, indexes): (Operation, &[usize]) = match STR_CHANGES.get(code).copied() {
            Some("pop") => (Operation::Pop, &[]),
            Some("clear") => (Operation::Clear, &[]),
            Some("truncate") => (Operation::Truncate, &[2]),
            Some("push") => (Operation::Push, &[3]),
            Some("push_str") => (Operation::PushStr, &[3]),
            Some("insert") => (Operation::Insert, &[2, 3]),
            Some("insert_str") => (Operation::InsertStr, &[2, 3]),
            Some("remove") => (Operation::Remove, &[2]),
            Some("split_off") => (Operation::SplitOff, &[2]),
            Some("retain") => (Operation::Retain, &[3]),
            _ => return Err(invariant("native String operation has no typed dispatch")),
        };
        let mut operands = indexes
            .iter()
            .map(|index| args[*index].take())
            .collect::<Vec<_>>();
        return match context {
            Some(context) => place.invoke_in(context, operation, &mut operands),
            None => place.invoke(operation, &mut operands),
        };
    }
    let mut text = args[0]
        .write_lock::<ImmutableString>()
        .ok_or_else(|| invariant("a `String` is not a string at runtime"))?;
    // Rust asserts a char boundary before changing the string there.
    let boundary = |text: &str, at: usize, what: &str| -> Result<(), Box<EvalAltResult>> {
        if text.is_char_boundary(at) {
            Ok(())
        } else {
            Err(EvalAltResult::ErrorRuntime(
                format!("assertion failed: self.is_char_boundary({what})").into(),
                Position::NONE,
            )
            .into())
        }
    };
    match name {
        "retain" => rawr_runtime::place::text::retain_with(
            context.ok_or_else(|| invariant("String::retain requires its script call context"))?,
            operand,
            |predicate| text.make_mut().retain(predicate),
        ),
        "pop" => Ok(match text.make_mut().pop() {
            Some(c) => rawr_runtime::option::some(c.into()),
            None => rawr_runtime::option::none(),
        }),
        "clear" => {
            *text = ImmutableString::new();
            Ok(Dynamic::UNIT)
        }
        "insert" | "insert_str" => {
            boundary(&text, at, "idx")?;
            match operand.as_char() {
                Ok(c) => text.make_mut().insert(at, c),
                Err(_) => {
                    let piece = rawr_runtime::place::text::copied(&operand)?;
                    text.make_mut().insert_str(at, &piece);
                }
            }
            Ok(Dynamic::UNIT)
        }
        "remove" => {
            let len = text.len();
            if at > len {
                return fail(format!(
                    "start byte index {at} is out of bounds for string of length {len}"
                ));
            }
            if !text.is_char_boundary(at) {
                let start = (0..at)
                    .rev()
                    .find(|index| text.is_char_boundary(*index))
                    .unwrap_or(0);
                let inside = text[start..].chars().next().unwrap_or_default();
                let end = start + inside.len_utf8();
                return fail(format!(
                    "start byte index {at} is not a char boundary; it is inside {inside:?} \
                     (bytes {start}..{end} of string)"
                ));
            }
            match text[at..].chars().next() {
                Some(c) => {
                    text.make_mut().remove(at);
                    Ok(c.into())
                }
                None => fail("cannot remove a char from the end of a string".into()),
            }
        }
        "truncate" => {
            if at <= text.len() {
                boundary(&text, at, "new_len")?;
                text.make_mut().truncate(at);
            }
            Ok(Dynamic::UNIT)
        }
        "split_off" => {
            boundary(&text, at, "at")?;
            let rest = text.make_mut().split_off(at);
            Ok(Dynamic::from(ImmutableString::from(rest.as_str())))
        }
        "push" | "push_str" => {
            match operand.as_char() {
                Ok(c) => text.make_mut().push(c),
                // A native `String` place is text too, as a crate's
                // `to_string` gives at a type parameter.
                Err(_) => {
                    let piece = rawr_runtime::place::text::copied(&operand)?;
                    text.make_mut().push_str(&piece);
                }
            }
            Ok(Dynamic::UNIT)
        }
        _ => Err(invariant("an unknown `String` method")),
    }
}

/// `String::drain` and `String::replace_range` (`name`) of the bytes from
/// `low` to the end `window` gives (`[high, inclusive]`, `-1` for an open
/// end), and the replacement after it: the drained chars, or `()`. They
/// panic as std's do, for a range out of bounds or off a char boundary.
fn str_range_change(
    context: Option<&NativeCallContext<'_>>,
    receiver: &mut Dynamic,
    name: &str,
    low: usize,
    window: Dynamic,
) -> RawrResult {
    let window = window
        .into_array()
        .map_err(|_| invariant("a `String` range's end is an array"))?;
    let high = window
        .first()
        .and_then(|high| high.as_int().ok())
        .unwrap_or(-1);
    let high = usize::try_from(high).ok();
    let inclusive = window
        .get(1)
        .is_some_and(|inclusive| inclusive.as_bool().unwrap_or(false));
    let replacement = window
        .get(2)
        .map(|with| with.clone_cast::<ImmutableString>());
    let panic = |message: String| -> RawrResult {
        Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
    };
    let checked = |text: &str| -> Result<(usize, usize), String> {
        let (low, high) = drain_window(low, high, inclusive, text.len())?;
        for (at, what) in [(low, "start"), (high, "end")] {
            if !text.is_char_boundary(at) {
                let what = if name == "drain" { what } else { "n" };
                return Err(format!("assertion failed: self.is_char_boundary({what})"));
            }
        }
        Ok((low, high))
    };
    if let Some(place) = rawr_runtime::place::get(receiver) {
        use rawr_runtime::place::Operation;
        let text = rawr_runtime::place::text::copied(receiver)?;
        let (low, high) = match checked(&text) {
            Ok(window) => window,
            Err(message) => return panic(message),
        };
        let invoke = |operation, operands: &mut [Dynamic]| match context {
            Some(context) => place.invoke_in(context, operation, operands),
            None => place.invoke(operation, operands),
        };
        let drained = invoke(
            Operation::Drain,
            &mut [(low as INT).into(), (high as INT).into()],
        )?;
        return match replacement {
            Some(with) => invoke(
                Operation::InsertStr,
                &mut [(low as INT).into(), with.into()],
            ),
            None => Ok(drained),
        };
    }
    let mut text = receiver
        .write_lock::<ImmutableString>()
        .ok_or_else(|| invariant("a `String` is not a string at runtime"))?;
    let (low, high) = match checked(&text) {
        Ok(window) => window,
        Err(message) => return panic(message),
    };
    Ok(match replacement {
        Some(with) => {
            text.make_mut().replace_range(low..high, &with);
            Dynamic::UNIT
        }
        None => Dynamic::from_array(
            text.make_mut()
                .drain(low..high)
                .map(Dynamic::from)
                .collect(),
        ),
    })
}

/// The string methods `StrPieces` runs, by code: each gives an array.
/// `from_utf8` gives a `Result` of the text or its error's `Debug` text,
/// `utf8_display` that error's message from its `Debug` text, and `debug`
/// a string's or a char's `Debug` text.
pub(super) const STR_PIECES: &[&str] = &[
    "bytes",
    "char_indices",
    "splitn",
    "from_utf8",
    "debug",
    "utf8_display",
    "rsplitn",
    "matches",
    "match_indices",
    "from_utf8_lossy",
];

pub(super) fn str_pieces(args: &mut FnCallArgs) -> RawrResult {
    let code = usize::try_from(args[1].as_int().unwrap_or(-1)).unwrap_or(usize::MAX);
    let name = STR_PIECES.get(code).copied().unwrap_or_default();
    if name == "from_utf8_lossy" {
        let bytes: Vec<u8> = args[0]
            .as_array_ref()
            .map_err(|_| invariant("a `&[u8]` is not an array at runtime"))?
            .iter()
            .map(|byte| u8::try_from(byte.as_int().unwrap_or_default()).unwrap_or_default())
            .collect();
        let text = Dynamic::from(ImmutableString::from(
            String::from_utf8_lossy(&bytes).as_ref(),
        ));
        return Ok(Dynamic::from(match std::str::from_utf8(&bytes) {
            Ok(_) => rawr_runtime::std_value::cow::Value::Borrowed(text),
            Err(_) => rawr_runtime::std_value::cow::Value::Owned(text),
        }));
    }
    if name == "from_utf8" {
        let bytes: Vec<u8> = args[0]
            .as_array_ref()
            .map_err(|_| invariant("a `Vec<u8>` is not an array at runtime"))?
            .iter()
            .map(|byte| u8::try_from(byte.as_int().unwrap_or_default()).unwrap_or_default())
            .collect();
        return Ok(match String::from_utf8(bytes) {
            Ok(text) => rawr_runtime::result::ok(Dynamic::from(ImmutableString::from(text))),
            Err(error) => rawr_runtime::result::err(Dynamic::from(ImmutableString::from(format!(
                "{error:?}"
            )))),
        });
    }
    // `FromUtf8Error { bytes: [..], error: Utf8Error { valid_up_to: 0,
    // error_len: Some(1) } }`: std's `Display` of that `Utf8Error`.
    if name == "utf8_display" {
        let debug = args[0].clone_cast::<ImmutableString>();
        let number = |key: &str| {
            let rest = debug.rsplit_once(key)?.1;
            let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
            digits.parse::<usize>().ok()
        };
        let valid_up_to = number("valid_up_to: ").unwrap_or_default();
        let text = match number("error_len: Some(") {
            Some(length) => {
                format!("invalid utf-8 sequence of {length} bytes from index {valid_up_to}")
            }
            None => format!("incomplete utf-8 byte sequence from index {valid_up_to}"),
        };
        return Ok(Dynamic::from(ImmutableString::from(text)));
    }
    if name == "debug" {
        if let Some(place) = rawr_runtime::place::get(args[0]) {
            return place.invoke(rawr_runtime::place::Operation::Debug, &mut []);
        }
        let text = match args[0].as_char() {
            Ok(c) => format!("{c:?}"),
            Err(_) => format!("{:?}", args[0].clone_cast::<ImmutableString>().as_str()),
        };
        return Ok(Dynamic::from(ImmutableString::from(text)));
    }
    let text = args[0].clone_cast::<ImmutableString>();
    let string = |piece: &str| Dynamic::from(ImmutableString::from(piece));
    let pieces: rawr_runtime::Array = match name {
        "bytes" => text
            .bytes()
            .map(|byte| Dynamic::from(rawr_runtime::INT::from(byte)))
            .collect(),
        "char_indices" => text
            .char_indices()
            .map(|(index, c)| {
                Dynamic::from_array(vec![(index as rawr_runtime::INT).into(), c.into()])
            })
            .collect(),
        "splitn" => {
            let count = usize::try_from(args[2].as_int().unwrap_or_default()).unwrap_or(0);
            match args[3].as_char() {
                Ok(c) => text.splitn(count, c).map(string).collect(),
                Err(_) => {
                    let pattern = args[3].clone_cast::<ImmutableString>();
                    text.splitn(count, pattern.as_str()).map(string).collect()
                }
            }
        }
        "rsplitn" => {
            let count = usize::try_from(args[2].as_int().unwrap_or_default()).unwrap_or(0);
            match args[3].as_char() {
                Ok(c) => text.rsplitn(count, c).map(string).collect(),
                Err(_) => {
                    let pattern = args[3].clone_cast::<ImmutableString>();
                    text.rsplitn(count, pattern.as_str()).map(string).collect()
                }
            }
        }
        "matches" | "match_indices" => {
            let pattern = match args[2].as_char() {
                Ok(c) => c.to_string(),
                Err(_) => args[2].clone_cast::<ImmutableString>().to_string(),
            };
            let found = text.match_indices(pattern.as_str());
            if name == "matches" {
                found.map(|(_, piece)| string(piece)).collect()
            } else {
                found
                    .map(|(index, piece)| {
                        Dynamic::from_array(vec![
                            (index as rawr_runtime::INT).into(),
                            string(piece),
                        ])
                    })
                    .collect()
            }
        }
        _ => return Err(invariant("an unknown string method")),
    };
    Ok(Dynamic::from_array(pieces))
}

/// `char`'s methods by name and result (`c` a `char`, `b` a `bool`, `u` a
/// `usize`, `o` an `Option<u32>`): the code `CharMethod` runs.
/// The `str` methods `StrMethod` runs, by code, each with its arguments'
/// count and its output: `s` a `String`, `b` a `bool`, `f` an
/// `Option<usize>`, `o` an `Option<&str>`, `p` an `Option<(&str, &str)>`.
pub(super) const STR_METHODS: &[(&str, usize, char)] = &[
    ("trim", 0, 's'),
    ("trim_start", 0, 's'),
    ("trim_end", 0, 's'),
    ("to_ascii_uppercase", 0, 's'),
    ("to_ascii_lowercase", 0, 's'),
    ("replace", 2, 's'),
    ("replacen", 3, 's'),
    ("repeat", 1, 's'),
    ("find", 1, 'f'),
    ("rfind", 1, 'f'),
    ("strip_prefix", 1, 'o'),
    ("strip_suffix", 1, 'o'),
    ("split_once", 1, 'p'),
    ("rsplit_once", 1, 'p'),
    ("eq_ignore_ascii_case", 1, 'b'),
    ("is_char_boundary", 1, 'b'),
    ("trim_matches", 1, 's'),
    ("trim_start_matches", 1, 's'),
    ("trim_end_matches", 1, 's'),
];

/// `STR_METHODS`' `code` on `text`, with Rust's results; a pattern is a
/// `char` or a string.
pub(super) fn str_method(
    text: &str,
    code: usize,
    [a, b, c]: [&Dynamic; 3],
) -> Result<Dynamic, Box<EvalAltResult>> {
    let string = |value: &str| Dynamic::from(ImmutableString::from(value));
    let pattern = |value: &Dynamic| match value.as_char() {
        Ok(c) => c.to_string(),
        Err(_) => value.clone_cast::<ImmutableString>().to_string(),
    };
    let option = |value: Option<Dynamic>| match value {
        Some(value) => rawr_runtime::option::some(value),
        None => rawr_runtime::option::none(),
    };
    let name = STR_METHODS.get(code).map_or("", |(name, ..)| *name);
    Ok(match name {
        "trim" => string(text.trim()),
        "trim_start" => string(text.trim_start()),
        "trim_end" => string(text.trim_end()),
        "to_ascii_uppercase" => string(&text.to_ascii_uppercase()),
        "to_ascii_lowercase" => string(&text.to_ascii_lowercase()),
        "replace" => string(&text.replace(&pattern(a), &pattern(b))),
        "replacen" => {
            let count = usize::try_from(c.as_int().unwrap_or(0)).unwrap_or(0);
            string(&text.replacen(&pattern(a), &pattern(b), count))
        }
        "repeat" => string(&text.repeat(usize::try_from(a.as_int().unwrap_or(0)).unwrap_or(0))),
        "find" => option(text.find(&pattern(a)).map(|at| Dynamic::from(at as INT))),
        "rfind" => option(text.rfind(&pattern(a)).map(|at| Dynamic::from(at as INT))),
        "strip_prefix" => option(text.strip_prefix(&pattern(a)).map(string)),
        "strip_suffix" => option(text.strip_suffix(&pattern(a)).map(string)),
        // rustc takes only a `char` here; a string trims as both ends do.
        "trim_matches" => match a.as_char() {
            Ok(c) => string(text.trim_matches(c)),
            Err(_) => {
                let pattern = pattern(a);
                string(
                    text.trim_start_matches(pattern.as_str())
                        .trim_end_matches(pattern.as_str()),
                )
            }
        },
        "trim_start_matches" => string(text.trim_start_matches(pattern(a).as_str())),
        "trim_end_matches" => string(text.trim_end_matches(pattern(a).as_str())),
        "split_once" | "rsplit_once" => {
            let separator = pattern(a);
            let split = if name == "split_once" {
                text.split_once(separator.as_str())
            } else {
                text.rsplit_once(separator.as_str())
            };
            option(
                split.map(|(left, right)| Dynamic::from_array(vec![string(left), string(right)])),
            )
        }
        "eq_ignore_ascii_case" => text.eq_ignore_ascii_case(&pattern(a)).into(),
        "is_char_boundary" => text
            .is_char_boundary(usize::try_from(a.as_int().unwrap_or(0)).unwrap_or(0))
            .into(),
        _ => Dynamic::UNIT,
    })
}

pub(super) const CHAR_METHODS: &[(&str, char)] = &[
    ("to_ascii_uppercase", 'c'),
    ("to_ascii_lowercase", 'c'),
    ("is_alphabetic", 'b'),
    ("is_numeric", 'b'),
    ("is_alphanumeric", 'b'),
    ("is_whitespace", 'b'),
    ("is_uppercase", 'b'),
    ("is_lowercase", 'b'),
    ("is_control", 'b'),
    ("is_ascii", 'b'),
    ("is_ascii_digit", 'b'),
    ("is_ascii_alphabetic", 'b'),
    ("is_ascii_alphanumeric", 'b'),
    ("is_ascii_uppercase", 'b'),
    ("is_ascii_lowercase", 'b'),
    ("is_ascii_whitespace", 'b'),
    ("is_ascii_punctuation", 'b'),
    ("is_ascii_hexdigit", 'b'),
    ("is_digit", 'b'),
    ("eq_ignore_ascii_case", 'b'),
    ("to_digit", 'o'),
    ("len_utf8", 'u'),
];

pub(super) fn char_method(c: char, name: &str, argument: &Dynamic) -> Dynamic {
    let radix = || u32::try_from(argument.as_int().unwrap_or(10)).unwrap_or(10);
    match name {
        "to_ascii_uppercase" => c.to_ascii_uppercase().into(),
        "to_ascii_lowercase" => c.to_ascii_lowercase().into(),
        "to_digit" => match c.to_digit(radix()) {
            Some(digit) => rawr_runtime::option::some(INT::from(digit).into()),
            None => rawr_runtime::option::none(),
        },
        "len_utf8" => (c.len_utf8() as INT).into(),
        name => match name {
            "is_alphabetic" => c.is_alphabetic(),
            "is_numeric" => c.is_numeric(),
            "is_alphanumeric" => c.is_alphanumeric(),
            "is_whitespace" => c.is_whitespace(),
            "is_uppercase" => c.is_uppercase(),
            "is_lowercase" => c.is_lowercase(),
            "is_control" => c.is_control(),
            "is_ascii" => c.is_ascii(),
            "is_ascii_digit" => c.is_ascii_digit(),
            "is_ascii_alphabetic" => c.is_ascii_alphabetic(),
            "is_ascii_alphanumeric" => c.is_ascii_alphanumeric(),
            "is_ascii_uppercase" => c.is_ascii_uppercase(),
            "is_ascii_lowercase" => c.is_ascii_lowercase(),
            "is_ascii_whitespace" => c.is_ascii_whitespace(),
            "is_ascii_punctuation" => c.is_ascii_punctuation(),
            "is_ascii_hexdigit" => c.is_ascii_hexdigit(),
            "is_digit" => c.is_digit(radix()),
            _ => argument
                .as_char()
                .is_ok_and(|other| c.eq_ignore_ascii_case(&other)),
        }
        .into(),
    }
}

/// `Slice` (`v[low..high]`) and `SplitAt` (`v.split_at(mid)`) of an array
/// or a string, a copy of the range, with Rust's panics for a range out of
/// bounds or a string index off a `char` boundary. `SliceGetRange`
/// (`v.get(low..high)`) is `None` where `Slice` panics, and `Some` of the
/// copy.
pub(super) fn slice_value(op: PreludeOp, args: &mut FnCallArgs) -> RawrResult {
    let checked = op == PreludeOp::SliceGetRange;
    let fail = |message: String| -> RawrResult {
        if checked {
            return Ok(rawr_runtime::option::none());
        }
        Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
    };
    let found = |value: Dynamic| -> RawrResult {
        Ok(if checked {
            rawr_runtime::option::some(value)
        } else {
            value
        })
    };
    // A native slice, as a marked page's `&BLOCKS[1..2]` (#1291), is cut
    // where it is: the range borrows its elements, as Rust's does.
    let place = rawr_runtime::place::get(args[0]);
    let text = args[0].clone().into_immutable_string().ok();
    let len = match (&place, &text, args[0].as_array_ref()) {
        (Some(place), ..) => place
            .invoke(rawr_runtime::place::Operation::Len, &mut [])?
            .as_int()
            .ok()
            .and_then(|len| usize::try_from(len).ok())
            .ok_or_else(|| invariant("a native slice's length is not a usize"))?,
        (None, Some(text), _) => text.len(),
        (None, None, Ok(array)) => array.len(),
        (None, None, Err(_)) => {
            return Err(invariant("a slice is not an array or a string at runtime"))
        }
    };
    let at = |value: &Dynamic| usize::try_from(value.as_int().unwrap_or_default()).ok();
    let (low, high) = if op == PreludeOp::SplitAt {
        let mid = at(args[1]).filter(|mid| *mid <= len);
        let Some(mid) = mid else {
            return fail("mid > len".into());
        };
        (mid, mid)
    } else {
        let low = at(args[1]).unwrap_or(usize::MAX);
        let high = match args[2].as_int().unwrap_or(-1) {
            -1 => None,
            high => Some(usize::try_from(high).unwrap_or(usize::MAX)),
        };
        match slice_window(low, high, args[3].as_bool().unwrap_or(false), len) {
            Ok(window) => window,
            Err(message) => return fail(message),
        }
    };
    if let Some(place) = place {
        let window = |range: std::ops::Range<usize>| {
            place
                .window(range)
                .unwrap_or_else(|| Err(invariant("a native slice that can't be cut")))
        };
        if op == PreludeOp::SplitAt {
            return Ok(Dynamic::from_array(vec![
                window(0..low)?,
                window(low..len)?,
            ]));
        }
        return window(low..high).and_then(found);
    }
    let pieces: Vec<Dynamic> = match (&text, args[0].as_array_ref()) {
        (Some(text), _) => {
            for index in [low, high] {
                if !text.is_char_boundary(index) {
                    return fail(format!("byte index {index} is not a char boundary"));
                }
            }
            if op == PreludeOp::SplitAt {
                let (left, right) = text.split_at(low);
                vec![left.into(), right.into()]
            } else {
                return found(Dynamic::from(ImmutableString::from(&text[low..high])));
            }
        }
        (None, Ok(array)) => {
            if op == PreludeOp::SplitAt {
                vec![
                    Dynamic::from_array(array[..low].to_vec()),
                    Dynamic::from_array(array[low..].to_vec()),
                ]
            } else {
                return found(Dynamic::from_array(array[low..high].to_vec()));
            }
        }
        (None, Err(_)) => return Err(invariant("a slice is not an array at runtime")),
    };
    Ok(Dynamic::from_array(pieces))
}

/// Rust's integer methods (`checked_*`, `wrapping_*`, `saturating_*`,
/// `overflowing_*`, bit counts, rotations, Euclidean division) and the bit
/// operators `<<`, `>>` and `!`, by code: `(name, operand, output)`, the
/// operand `n` none, `s` the same kind, `u` a `u32`; the output `o` an
/// `Option`, `t` the kind, `p` a `(value, overflowed)` pair, `u` a `u32`,
/// `b` a `bool`, `a` the unsigned kind, `r` a `Result`, `y` the kind's
/// bytes, a `[u8; N]`.
pub(super) const INT_METHODS: &[(&str, char, char)] = &[
    ("checked_add", 's', 'o'),
    ("checked_sub", 's', 'o'),
    ("checked_mul", 's', 'o'),
    ("checked_div", 's', 'o'),
    ("checked_rem", 's', 'o'),
    ("checked_neg", 'n', 'o'),
    ("checked_pow", 'u', 'o'),
    ("wrapping_add", 's', 't'),
    ("wrapping_sub", 's', 't'),
    ("wrapping_mul", 's', 't'),
    ("wrapping_div", 's', 't'),
    ("wrapping_rem", 's', 't'),
    ("wrapping_neg", 'n', 't'),
    ("wrapping_pow", 'u', 't'),
    ("saturating_add", 's', 't'),
    ("saturating_sub", 's', 't'),
    ("saturating_mul", 's', 't'),
    ("saturating_div", 's', 't'),
    ("saturating_pow", 'u', 't'),
    ("overflowing_add", 's', 'p'),
    ("overflowing_sub", 's', 'p'),
    ("overflowing_mul", 's', 'p'),
    ("overflowing_div", 's', 'p'),
    ("overflowing_rem", 's', 'p'),
    ("overflowing_neg", 'n', 'p'),
    ("overflowing_pow", 'u', 'p'),
    ("count_ones", 'n', 'u'),
    ("count_zeros", 'n', 'u'),
    ("leading_zeros", 'n', 'u'),
    ("trailing_zeros", 'n', 'u'),
    ("rotate_left", 'u', 't'),
    ("rotate_right", 'u', 't'),
    ("rem_euclid", 's', 't'),
    ("div_euclid", 's', 't'),
    ("abs_diff", 's', 'a'),
    ("is_power_of_two", 'n', 'b'),
    ("ilog2", 'n', 'u'),
    ("ilog10", 'n', 'u'),
    ("to_ne_bytes", 'n', 'y'),
    ("to_le_bytes", 'n', 'y'),
    ("to_be_bytes", 'n', 'y'),
    // The operators, not spellable as methods.
    ("<<", 'x', 't'),
    (">>", 'x', 't'),
    ("!", 'n', 't'),
    ("try_from", 'x', 'r'),
    // A `u64`'s and a `usize`'s arithmetic, with Rust's overflow panics.
    ("+", 'x', 't'),
    ("-", 'x', 't'),
    ("*", 'x', 't'),
    ("/", 'x', 't'),
    ("%", 'x', 't'),
    ("**", 'x', 't'),
    // An `i128`'s and a `u128`'s operators, which the runtime's `i64` ones
    // do not compute past `i64`.
    ("neg", 'x', 't'),
    ("&", 'x', 't'),
    ("|", 'x', 't'),
    ("^", 'x', 't'),
    ("<", 'x', 'b'),
    (">", 'x', 'b'),
    ("<=", 'x', 'b'),
    (">=", 'x', 'b'),
    ("==", 'x', 'b'),
    ("!=", 'x', 'b'),
    // Methods of the signed kinds; `abs` and `signum` of the narrower ones
    // are the runtime's.
    ("abs", 'n', 't'),
    ("signum", 'n', 't'),
    ("unsigned_abs", 'n', 'a'),
    ("is_negative", 'n', 'b'),
    ("is_positive", 'n', 'b'),
];

/// The `INT_METHODS` only a signed kind has.
pub(super) const SIGNED_INT_METHODS: &[&str] = &[
    "abs",
    "signum",
    "unsigned_abs",
    "is_negative",
    "is_positive",
];

/// An `INT_METHODS` entry by name, for a method call.
pub(super) fn int_method_code(name: &str) -> Option<usize> {
    INT_METHODS
        .iter()
        .position(|(method, operand, _)| *method == name && *operand != 'x' && *method != "!")
}

/// The elements `Vec::drain` takes of a `Vec` of `len`, or std's panic,
/// which checks the range's end before its start.
pub(super) fn drain_window(
    low: usize,
    high: Option<usize>,
    inclusive: bool,
    len: usize,
) -> Result<(usize, usize), String> {
    let end = match high {
        None => len,
        Some(high) if inclusive && high >= len || !inclusive && high > len => {
            return Err(slice_index_fail(0, high, len));
        }
        Some(high) if inclusive => high + 1,
        Some(high) => high,
    };
    if low > end {
        Err(slice_index_fail(low, end, len))
    } else {
        Ok((low, end))
    }
}

/// The bytes of `value` of `kind` in the order `name` asks for:
/// `to_le_bytes`, `to_be_bytes`, or `to_ne_bytes` in the target's.
fn int_bytes(kind: Int, value: &Dynamic, name: &str) -> Dynamic {
    let bits = match kind_value(value, kind.kind()) {
        Wide::Unsigned(bits) => bits,
        // A narrower kind's value sign-extends, and its bytes are the low
        // ones.
        Wide::Signed(value) => value as u128,
    };
    let width = kind.bits() as usize / 8;
    let mut bytes = bits.to_le_bytes()[..width].to_vec();
    let big = match name {
        "to_be_bytes" => true,
        "to_le_bytes" => false,
        _ => cfg!(target_endian = "big"),
    };
    if big {
        bytes.reverse();
    }
    Dynamic::from_array(
        bytes
            .into_iter()
            .map(|byte| INT::from(byte).into())
            .collect(),
    )
}

/// `INT_METHODS[code]` on `value` of the kind `kinds[0]` (a kind code),
/// its operand of the kind `kinds[1]`, as debug Rust computes it:
/// in `i128`, a `u64`/`usize` read from its bits, the result truncated to
/// the kind; `try_from` converts from `kinds[1]` to `kinds[0]`.
pub(super) fn int_method(kinds: [INT; 2], args: &mut FnCallArgs) -> RawrResult {
    let panic = |message: &str| -> RawrResult {
        Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
    };
    let kind = |code: INT| Int::from_code(code).unwrap_or(Int::I64);
    let (kind, mut operand_kind) = (kind(kinds[0]), kind(kinds[1]));
    let code = usize::try_from(args[1].as_int().unwrap_or_default()).unwrap_or(0);
    let (name, operand_type, output) = INT_METHODS.get(code).copied().unwrap_or(("", 'n', 't'));
    if output == 'y' {
        return Ok(int_bytes(kind, args[0], name));
    }
    if kind.wide() || operand_kind.wide() && name == "try_from" {
        return wide_method(kind, operand_kind, args);
    }
    // A shift by an `i128` or a `u128`: an amount past `i64` overflows.
    let operand = if operand_kind.wide() {
        operand_kind = Int::I64;
        let amount = wide_value(args[2]).map_or(0, Wide::signed);
        INT::try_from(amount.max(-1)).unwrap_or(INT::MAX)
    } else {
        args[2].as_int().unwrap_or_default()
    };
    let bits = kind.bits();
    let mask = u128::MAX >> (128 - bits);
    let (low, high) = kind.full_range();
    let value = args[0].as_int().unwrap_or_default();
    if name == "try_from" {
        let source = operand_kind.widen(value);
        // `TryFromIntError`'s `Debug`, its runtime value.
        return Ok(if (low..=high).contains(&source) {
            rawr_runtime::result::ok(kind.store(source).into())
        } else if source > high {
            rawr_runtime::result::err(ImmutableString::from("TryFromIntError(PosOverflow)").into())
        } else {
            rawr_runtime::result::err(ImmutableString::from("TryFromIntError(NegOverflow)").into())
        });
    }
    let a = kind.widen(value);
    let b = if operand_type == 's' {
        kind.widen(operand)
    } else {
        operand_kind.widen(operand)
    };
    let wrap = |x: u128| -> INT { kind.store(kind.sign((x & mask) as i128)) };
    let overflow_division = kind.signed() && a == low && b == -1;
    let operation = match name {
        "+" => "add",
        "-" => "sub",
        "*" => "mul",
        "/" => "div",
        "%" => "rem",
        "**" => "pow",
        _ => name.rsplit('_').next().unwrap_or(name),
    };
    // The exact result, `None` past `i128`, and the wrapped one.
    let (exact, wrapped) = match operation {
        "add" => (a.checked_add(b), wrap((a as u128).wrapping_add(b as u128))),
        "sub" => (a.checked_sub(b), wrap((a as u128).wrapping_sub(b as u128))),
        "mul" => (a.checked_mul(b), wrap((a as u128).wrapping_mul(b as u128))),
        "neg" => (Some(-a), wrap(0u128.wrapping_sub(a as u128))),
        "pow" => {
            let exponent = u32::try_from(b).unwrap_or(u32::MAX);
            (
                a.checked_pow(exponent),
                wrap((a as u128).wrapping_pow(exponent)),
            )
        }
        "div" | "rem" | "euclid" if b == 0 => {
            if name.starts_with("checked") {
                return Ok(rawr_runtime::option::none());
            }
            return panic(if operation == "rem" || name == "rem_euclid" {
                "attempt to calculate the remainder with a divisor of zero"
            } else {
                "attempt to divide by zero"
            });
        }
        "div" => (Some(a / b), wrap((a / b) as u128)),
        "rem" if overflow_division => (None, 0),
        "rem" => (Some(a % b), wrap((a % b) as u128)),
        _ => (None, 0),
    };
    let in_range = exact.filter(|exact| (low..=high).contains(exact));
    let result: Dynamic = match output {
        'o' => match in_range {
            Some(exact) => rawr_runtime::option::some(kind.store(exact).into()),
            None => rawr_runtime::option::none(),
        },
        'p' => Dynamic::from_array(vec![wrapped.into(), in_range.is_none().into()]),
        't' if name.len() <= 2 && name != "<<" && name != ">>" && name != "!" => match in_range {
            Some(exact) => kind.store(exact).into(),
            None => {
                let verb = match operation {
                    "add" => "add",
                    "sub" => "subtract",
                    "div" => "divide",
                    "rem" => "calculate the remainder",
                    "pow" => "exponentiate",
                    _ => "multiply",
                };
                return panic(&format!("attempt to {verb} with overflow"));
            }
        },
        't' if name.starts_with("wrapping") => wrapped.into(),
        't' if name.starts_with("saturating") => {
            let negative = match operation {
                "add" => b < 0,
                "sub" => b > 0,
                "mul" | "div" => (a < 0) != (b < 0),
                _ => a < 0 && b % 2 == 1,
            };
            kind.store(in_range.unwrap_or(if negative { low } else { high }))
                .into()
        }
        _ => {
            let pattern = (a as u128) & mask;
            let ones = pattern.count_ones() as INT;
            match name {
                "count_ones" => ones,
                "count_zeros" => INT::from(bits) - ones,
                "leading_zeros" => INT::from(pattern.leading_zeros()) - (128 - INT::from(bits)),
                "trailing_zeros" => INT::from(pattern.trailing_zeros().min(bits)),
                "rotate_left" | "rotate_right" => {
                    let turn = b.rem_euclid(i128::from(bits)) as u32;
                    let turn = if name == "rotate_left" {
                        turn
                    } else {
                        (bits - turn) % bits
                    };
                    match turn {
                        0 => wrap(pattern),
                        _ => wrap((pattern << turn) | (pattern >> (bits - turn))),
                    }
                }
                "rem_euclid" | "div_euclid" if overflow_division => {
                    return panic(if name == "rem_euclid" {
                        "attempt to calculate the remainder with overflow"
                    } else {
                        "attempt to divide with overflow"
                    })
                }
                "rem_euclid" => kind.store(a.rem_euclid(b)),
                "div_euclid" => kind.store(a.div_euclid(b)),
                "abs_diff" => kind.unsigned().store((a - b).abs()),
                "unsigned_abs" => kind.unsigned().store(a.abs()),
                "is_negative" => return Ok((a < 0).into()),
                "is_positive" => return Ok((a > 0).into()),
                "is_power_of_two" => return Ok((a > 0 && a & (a - 1) == 0).into()),
                "ilog2" | "ilog10" if a <= 0 => {
                    return panic("argument of integer logarithm must be positive")
                }
                "ilog2" => INT::from(a.ilog2()),
                "ilog10" => INT::from(a.ilog10()),
                "<<" | ">>" if !(0..i128::from(bits)).contains(&b) => {
                    return panic(if name == "<<" {
                        "attempt to shift left with overflow"
                    } else {
                        "attempt to shift right with overflow"
                    })
                }
                "<<" => wrap(pattern << b as u32),
                ">>" => wrap((a >> b) as u128),
                "!" => wrap(!(a as u128)),
                _ => return Err(invariant("an unknown integer method at runtime")),
            }
            .into()
        }
    };
    Ok(result)
}

pub(super) fn default_value(
    model: &Nominal,
    models: &Models,
    _stack: &mut Vec<type_def::Id>,
) -> Option<Dynamic> {
    let definition = model.definition();
    let identity = type_def::Identity::Script(definition.key().clone());
    models
        .runtime
        .materialize_default(&identity, definition.schema())
        .ok()
}

impl Parser<'_> {
    /// `Default`'s member of the family of impls' `default`s at `path`, a
    /// path two traits' impls both give (`host::family`), as a theme's
    /// `Default::default` beside its `Catalog::default`: the member whose
    /// trait is std's `Default`.
    #[cfg(feature = "rust-import")]
    fn default_of_family(&self, path: &str) -> Option<rawr_runtime::host::item::Definition> {
        let family = self.models.host.pending_family(path)?;
        family
            .methods()
            .iter()
            .find(|method| method.std_trait() == Some("core::default::Default"))
            .cloned()
    }
}
