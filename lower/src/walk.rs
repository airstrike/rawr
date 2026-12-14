//! Rust's shared iteration over a place of a sequence: `for x in &v`,
//! `v.iter()`, `v.iter().enumerate()` and `v.iter().zip(w.iter())`
//! (D1151.2). As `places.rs` walks `&mut v`, the loop walks the indexes
//! and each item is the element's place: its binding reads `v[i]` where
//! it is, so no item is copied. Rust's borrow of `v` holds for the whole
//! loop, as the borrow `&v` makes.

use super::*;

/// A place a shared loop walks: its text, the local owning it and its
/// elements' type.
struct Walked {
    place: String,
    owner: ImmutableString,
    element: Ty,
    /// The place's span, which the loop's borrow starts at.
    span: Span,
    /// The place's type, which the borrow takes.
    ty: Ty,
}

/// The head of a shared loop: the tokens of the place walked, and what
/// the loop yields of each element.
struct Head {
    place: std::ops::Range<usize>,
    yields: Yields,
}

/// What a shared loop yields of each element.
enum Yields {
    /// The element: `&v`, `v.iter()`.
    Element,
    /// Its index and the element: `v.iter().enumerate()`.
    Enumerated,
    /// The element beside the one at its index in a second place, whose
    /// tokens these are: `v.iter().zip(w.iter())`, `.zip(&w)`.
    Zipped(std::ops::Range<usize>),
}

impl Parser<'_> {
    /// `for pattern in head { .. }` of a shared loop over a place of a
    /// sequence (the module's doc), or `None`, reading nothing, for any
    /// other head or pattern.
    pub(super) fn parse_shared_for(
        &mut self,
        name: ImmutableString,
        declaration: Span,
        pattern: Option<&pattern::Syntax>,
        start: Span,
        label: Option<ImmutableString>,
    ) -> Result<Option<ParsedExpr>, Error> {
        let mut ahead = self.input.clone();
        let mut tokens = Vec::new();
        loop {
            match ahead.next() {
                Some((Token::LeftBrace, _)) => break,
                Some((Token::EOF | Token::SemiColon, _)) | None => return Ok(None),
                Some((token, _)) => tokens.push(token),
            }
        }
        let Some(head) = head(&tokens) else {
            return Ok(None);
        };
        let names = match (&head.yields, pattern) {
            (Yields::Element, None) => vec![Some((name.clone(), declaration))],
            (
                Yields::Enumerated | Yields::Zipped(_),
                Some(pattern::Syntax::Tuple { members, .. }),
            ) if members.len() == 2 => {
                let mut names = Vec::new();
                for member in members {
                    match member {
                        pattern::Syntax::Binding {
                            name,
                            span,
                            mutable: false,
                        } => names.push(Some((name.clone(), *span))),
                        pattern::Syntax::Discard { .. } => names.push(None),
                        _ => return Ok(None),
                    }
                }
                names
            }
            _ => return Ok(None),
        };
        let taken = (0..tokens.len()).map(|_| self.next()).collect::<Vec<_>>();
        let end = taken.last().map_or(start.end(), |(_, at)| *at);
        let first = self.walked(&taken[head.place.clone()])?;
        let second = match &head.yields {
            Yields::Zipped(place) => self.walked(&taken[place.clone()])?.map(Some),
            _ => Some(None),
        };
        let (Some(first), Some(second)) = (first, second) else {
            self.splice_tokens(taken);
            return Ok(None);
        };
        let iterator = self.lend_walked(&first, end);
        let beside = second.as_ref().map(|second| self.lend_walked(second, end));
        self.loop_iterator = iterator;
        // Each item holds its place's borrow, as a `for`'s element holds
        // its iterator's. An item the pattern discards is the loop's own.
        let taking = |parser: &mut Self,
                      named: Option<&(ImmutableString, Span)>,
                      iterator: Option<rawr_resolve::borrowck::Local>,
                      walked: &Walked| {
            let (name, declaration) = named.map_or((&name, declaration), |(name, at)| (name, *at));
            let element = parser.flow().local(name, declaration);
            let positions = match iterator {
                Some(_) => parser.element_positions(&Ty::Reference {
                    mutable: false,
                    target: Box::new(walked.ty.clone()),
                }),
                None => Vec::new(),
            };
            (iterator, element, positions)
        };
        let items = match &head.yields {
            Yields::Element => vec![taking(self, names[0].as_ref(), iterator, &first)],
            Yields::Enumerated => vec![taking(self, names[1].as_ref(), iterator, &first)],
            Yields::Zipped(_) => {
                let mut items = vec![taking(self, names[0].as_ref(), iterator, &first)];
                if let (Some(second), Some(beside)) = (&second, beside) {
                    items.push(taking(self, names[1].as_ref(), beside, second));
                }
                items
            }
        };
        let counter = match (&head.yields, &names[0]) {
            (Yields::Enumerated, Some((counter, at))) => vec![self.flow().local(counter, *at)],
            _ => Vec::new(),
        };
        let mut items = items.into_iter();
        if let Some((iterator, element, positions)) = items.next() {
            self.loop_element = Some((iterator, element, positions, counter, items.collect()));
        }

        let index = self.temporary("index");
        let outer = self.bindings.clone();
        let outer_aliases = self.aliases.clone();
        let shared = |ty: Ty| Ty::Reference {
            mutable: false,
            target: Box::new(ty),
        };
        let mut prologue = String::new();
        let alias = |parser: &mut Self, named: Option<(ImmutableString, Span)>, walked: &Walked| {
            if let Some((name, declaration)) = named {
                parser.alias_element(
                    name,
                    declaration,
                    shared(walked.element.clone()),
                    origin::Fragment::plain(format!("{}[{index}]", walked.place)),
                    walked.owner.clone(),
                );
            }
        };
        let mut names = names.into_iter();
        match (&head.yields, &second) {
            (Yields::Element, _) => alias(self, names.next().flatten(), &first),
            (Yields::Enumerated, _) => {
                if let Some((counter, span)) = names.next().flatten() {
                    prologue += &format!("const {counter} = {index}; ");
                    self.bindings.insert(
                        counter,
                        Binding {
                            ty: Ty::Int(Int::Usize),
                            mutable: false,
                            available: true,
                            declaration: span,
                            kind: BindingKind::Local,
                        },
                    );
                }
                alias(self, names.next().flatten(), &first);
            }
            (Yields::Zipped(_), Some(second)) => {
                alias(self, names.next().flatten(), &first);
                alias(self, names.next().flatten(), second);
            }
            (Yields::Zipped(_), None) => unreachable!("a zipped head walks a second place"),
        }
        let length = match &second {
            Some(second) => format!(
                "(if {a}.len() < {b}.len() {{ {a}.len() }} else {{ {b}.len() }})",
                a = first.place,
                b = second.place
            ),
            None => format!("{}.len()", first.place),
        };
        let header = origin::Fragment::plain(format!("for {index} in 0..{length}"));
        let wrap = Some((
            origin::Fragment::plain(prologue),
            origin::Fragment::default(),
        ));
        let looped = self.parse_loop_body(header, start, label, false, wrap, Some(&outer));
        let inner = std::mem::replace(&mut self.bindings, outer);
        self.aliases = outer_aliases;
        self.keep_moves_from(&inner);
        looped.map(Some)
    }

    /// The place `tokens` name, read as an expression, when it is a place
    /// of a sequence whose local no `let` ahead shadows; `None` otherwise.
    fn walked(&mut self, tokens: &[(Token, Position)]) -> Result<Option<Walked>, Error> {
        self.splice_tokens(tokens.to_vec());
        let outer = std::mem::replace(&mut self.no_struct, true);
        let value = postfix::parse_postfix(self);
        self.no_struct = outer;
        let value = value?;
        let (place, owner) = match &value.lvalue {
            Some(Lvalue::Binding { binding, .. }) => (binding.to_string(), binding.clone()),
            Some(Lvalue::Place { binding, place, .. }) => {
                (place.as_str().to_string(), binding.clone())
            }
            Some(Lvalue::Field(field)) => {
                let nested = lvalue::Nested {
                    binding: field.binding.clone(),
                    base: origin::Fragment::plain(field.binding.to_string()),
                    steps: vec![PlaceStep::Field { slot: field.slot }],
                    ty: field.ty.clone(),
                };
                (
                    self.nested_place(&nested)?.as_str().to_string(),
                    field.binding.clone(),
                )
            }
            Some(Lvalue::Nested(nested)) => {
                let nested = (**nested).clone();
                (
                    self.nested_place(&nested)?.as_str().to_string(),
                    nested.binding.clone(),
                )
            }
            _ => return Ok(None),
        };
        if self.in_async_body() || self.root_shadowed_later(&owner) {
            return Ok(None);
        }
        let mut ty = self.inference.resolve(&value.ty);
        while let Ty::Reference { target, .. } = ty {
            ty = self.inference.resolve(&target);
        }
        let Ty::Array { element, .. } = ty else {
            return Ok(None);
        };
        Ok(Some(Walked {
            place,
            owner,
            element: *element,
            span: value.span,
            ty: value.ty,
        }))
    }

    /// Borrow the place `walked` for the loop ending its head at `end`, as
    /// `&place` borrows it, and hold the borrow across the loop.
    fn lend_walked(
        &mut self,
        walked: &Walked,
        end: Position,
    ) -> Option<rawr_resolve::borrowck::Local> {
        let whole = span(walked.span.start(), end);
        let inner = self.may_hold_borrow(&walked.ty);
        let reference = borrows::is_reference(&self.inference.resolve(&walked.ty));
        let loan = self.flow().borrow(
            walked.span.start(),
            walked.span,
            whole,
            false,
            inner,
            reference,
        );
        self.reborrowed(loan);
        self.flow().hold("<iterator>", whole)
    }
}

/// The head `tokens` of a shared loop (the module's doc), up to its body.
fn head(tokens: &[Token]) -> Option<Head> {
    let named = |token: &Token, text: &str| matches!(token, Token::Identifier(name) if name.as_str() == text);
    let iterated = |tokens: &[Token]| match tokens {
        [path @ .., Token::Period, iter, Token::Unit] if named(iter, "iter") && is_place(path) => {
            Some(path.len())
        }
        _ => None,
    };
    if let [Token::Ampersand, path @ ..] = tokens
        && is_place(path)
    {
        return Some(Head {
            place: 1..tokens.len(),
            yields: Yields::Element,
        });
    }
    if let Some(length) = iterated(tokens) {
        return Some(Head {
            place: 0..length,
            yields: Yields::Element,
        });
    }
    if let [walked @ .., Token::Period, enumerate, Token::Unit] = tokens
        && named(enumerate, "enumerate")
    {
        return Some(Head {
            place: 0..iterated(walked)?,
            yields: Yields::Enumerated,
        });
    }
    // `walked.zip(other)`: the `zip` is the first one after the place.
    let [.., Token::RightParen] = tokens else {
        return None;
    };
    let zip = tokens.iter().position(|token| named(token, "zip"))?;
    let (Some(Token::Period), Some(Token::LeftParen)) = (
        zip.checked_sub(1).and_then(|at| tokens.get(at)),
        tokens.get(zip + 1),
    ) else {
        return None;
    };
    let first = iterated(&tokens[..zip - 1])?;
    let start = zip + 2;
    let other = &tokens[start..tokens.len() - 1];
    let second = match other {
        [Token::Ampersand, path @ ..] if is_place(path) => start + 1..start + other.len(),
        _ => start..start + iterated(other)?,
    };
    Some(Head {
        place: 0..first,
        yields: Yields::Zipped(second),
    })
}

/// Whether `tokens` are a local and the fields below it: `v`,
/// `self.children`.
fn is_place(tokens: &[Token]) -> bool {
    tokens.len() % 2 == 1
        && tokens.iter().enumerate().all(|(at, token)| {
            if at == 0 {
                matches!(token, Token::Identifier(_) | Token::SelfValue)
            } else if at % 2 == 0 {
                matches!(token, Token::Identifier(_))
            } else {
                matches!(token, Token::Period)
            }
        })
}
