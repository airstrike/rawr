//! A crate type's inherent method or associated function that a piece
//! declares (D1187.3): a function of the piece's crate module's program
//! module over the member's owner, as `provided` writes a trait's provided
//! method over its `Self`. The type stays the build's, and a call of the
//! member the verdict runs from source is the function's call, the
//! receiver its first argument (`rawr_runtime::naming::member`).

use std::ops::Range;

use rawr_resolve::project::polyglot::{module_items, placed, Token};

use super::provided::{closing, offset_in, rewritten, split, written_receiver};

/// The function a piece declares for a member of a concrete type's
/// inherent impl, and where the member's own text is in its file, whose
/// words the piece follows to its module's other items (`Closure`).
pub(crate) struct Member {
    pub(crate) function: String,
    pub(crate) bytes: Range<usize>,
}

impl Member {
    /// The member `name` of the type `owner`'s inherent impl in the crate
    /// module file `text`, written as a function over `owner` as its impl
    /// writes it, the impl's parameters the function's too, as rustc
    /// instantiates a member of `impl<'a, M> Shell<'a, M>` at its owner's
    /// arguments. `None` when no inherent impl of `owner` gives one, or
    /// when two do, as `impl Wrapper<u8>` and `impl Wrapper<u16>` may: no
    /// text says which instance the call is of.
    pub(crate) fn of(text: &str, owner: &str, name: &str) -> Option<Self> {
        let tokens = placed(text);
        let mut members = module_items(text, &tokens)
            .into_iter()
            .filter(|item| item.keyword == "impl" && item.header.end < item.end)
            .filter_map(|item| {
                let header = Header::of(text, &tokens, &item.header)?;
                let written = header.owner.split('<').next().unwrap_or(header.owner);
                if written.trim().rsplit("::").next() != Some(owner) {
                    return None;
                }
                let body = &tokens[item.header.end + 1..item.end];
                let method = module_items(text, body)
                    .into_iter()
                    .find(|method| method.keyword == "fn" && method.name == Some(name))?;
                Some((header, body, method))
            });
        let (header, body, method) = members.next()?;
        if members.next().is_some() {
            return None;
        }
        let function = template(
            text,
            body,
            (&method.header, method.end),
            &header,
            &rawr_runtime::naming::member(owner, name),
        )?;
        Some(Self {
            function,
            bytes: method.bytes,
        })
    }
}

impl Member {
    /// The member `name` of the trait impl whose bytes in the crate module
    /// file `text` are `impl_bytes`, for a type no path names, written as
    /// a function over the impl's self type named for `owner`, the
    /// impl's parameters the function's too, as rustc instantiates a
    /// member of `impl<'a> IntoFragment<'a> for &'a str` at its self
    /// type (D1197.2). `None` when the impl writes no such member.
    pub(crate) fn of_impl(
        text: &str,
        impl_bytes: &Range<usize>,
        owner: &str,
        name: &str,
    ) -> Option<Self> {
        let tokens = placed(text);
        let item = module_items(text, &tokens).into_iter().find(|item| {
            item.keyword == "impl"
                && (item.bytes.contains(&impl_bytes.start)
                    || impl_bytes.contains(&item.bytes.start))
        })?;
        if item.header.end >= item.end {
            return None;
        }
        let header = Header::of_trait_impl(text, &tokens, &item.header)?;
        let body = &tokens[item.header.end + 1..item.end];
        let items = module_items(text, body);
        let Some(method) = items
            .iter()
            .find(|method| method.keyword == "fn" && method.name == Some(name))
        else {
            // An associated const is its initializer, evaluated at the
            // impl's instance where it is read, as rustc inlines a const's
            // value at each use: a const has no identity.
            let constant = items
                .into_iter()
                .find(|constant| constant.keyword == "const" && constant.name == Some(name))?;
            let function = constant_template(
                text,
                body,
                &constant.bytes,
                &header,
                &rawr_runtime::naming::member(owner, name),
            )?;
            return Some(Self {
                function,
                bytes: constant.bytes,
            });
        };
        let function = template(
            text,
            body,
            (&method.header, method.end),
            &header,
            &rawr_runtime::naming::member(owner, name),
        )?;
        Some(Self {
            function,
            bytes: method.bytes.clone(),
        })
    }
}

/// What an inherent impl's header says, as a member's function takes it
/// over: the impl's parameters, its owner as it writes it, and its
/// where-clause.
struct Header<'t> {
    /// Its lifetime parameters, each as written with its bounds.
    lifetimes: Vec<&'t str>,
    /// Its type and const parameters, each as written with its bounds.
    parameters: Vec<&'t str>,
    owner: &'t str,
    /// Its where-clause's predicates, empty for none.
    wheres: &'t str,
}

impl<'t> Header<'t> {
    /// The header of the impl whose header tokens are `range` of `tokens`,
    /// in `text`: `None` for a trait's impl.
    fn of(text: &'t str, tokens: &[(Token<'_>, usize)], range: &Range<usize>) -> Option<Self> {
        let header = &tokens[range.clone()];
        let open = tokens.get(range.end)?.1;
        let (generics, after) = match header.first() {
            Some((Token::Punct(b'<'), at)) => {
                let close = closing(header, 0)?;
                (&text[at + 1..header[close].1], close + 1)
            }
            _ => ("", 0),
        };
        let where_at = header[after..]
            .iter()
            .find(|(token, _)| matches!(token, Token::Ident("where", _)))
            .map(|(_, at)| *at);
        let owner_end = where_at.unwrap_or(open);
        // `impl Trait for Owner`: a `for` outside brackets before the
        // where-clause, where `for<'a>` may bound a predicate.
        let mut depth = 0_usize;
        for (token, at) in &header[after..] {
            if *at >= owner_end {
                break;
            }
            match token {
                Token::Punct(b'<' | b'(' | b'[') => depth += 1,
                Token::Punct(b'>' | b')' | b']') => depth = depth.saturating_sub(1),
                Token::Ident("for", _) if depth == 0 => return None,
                _ => {}
            }
        }
        let (lifetimes, parameters) = split(generics)
            .into_iter()
            .partition(|parameter| parameter.starts_with('\''));
        Some(Self {
            lifetimes,
            parameters,
            owner: text[header.get(after)?.1..owner_end].trim(),
            wheres: where_at.map_or("", |at| text[at + "where".len()..open].trim()),
        })
    }
}

impl<'t> Header<'t> {
    /// The header of the trait impl whose header tokens are `range` of
    /// `tokens`, in `text`, its owner the self type its `for` names:
    /// `None` for an inherent impl.
    fn of_trait_impl(
        text: &'t str,
        tokens: &[(Token<'_>, usize)],
        range: &Range<usize>,
    ) -> Option<Self> {
        let header = &tokens[range.clone()];
        let open = tokens.get(range.end)?.1;
        let (generics, after) = match header.first() {
            Some((Token::Punct(b'<'), at)) => {
                let close = closing(header, 0)?;
                (&text[at + 1..header[close].1], close + 1)
            }
            _ => ("", 0),
        };
        let start = header.get(after)?.1;
        let written = &text[start..open];
        let owner = super::impl_member::self_type_bytes(written)?;
        let where_at = header[after..]
            .iter()
            .find(|(token, at)| {
                matches!(token, Token::Ident("where", _)) && *at >= start + owner.end
            })
            .map(|(_, at)| *at);
        let (lifetimes, parameters) = split(generics)
            .into_iter()
            .partition(|parameter| parameter.starts_with('\''));
        Some(Self {
            lifetimes,
            parameters,
            owner: written[owner].trim(),
            wheres: where_at.map_or("", |at| text[at + "where".len()..open].trim()),
        })
    }
}

/// The function of the associated const whose bytes are `bytes` among
/// `tokens`, `const NAME: Type = value;`, over its impl's owner, named
/// `name`: `pub fn name<..>(_: &Owner) -> Type { value }` at the impl's
/// lifetimes and parameters and under its where-clause, `Self` written as
/// the owner, as iced's fallback renderer's `const ICON_FONT: Font =
/// A::ICON_FONT;` is the value at the impl's `A`. The owner it takes, never
/// read, fixes the impl's parameters at the type the read is at, as
/// rustc's selection of the impl does. `None` for a const with no value.
fn constant_template(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    bytes: &Range<usize>,
    owner: &Header<'_>,
    name: &str,
) -> Option<String> {
    let Header {
        lifetimes,
        parameters,
        owner,
        wheres,
    } = owner;
    let (mut depth, mut colon, mut equals, mut end) = (0_usize, None, None, None);
    let inside = tokens.iter().filter(|(_, at)| bytes.contains(at));
    for (token, at) in inside {
        match token {
            Token::Punct(b'<' | b'(' | b'[' | b'{') => depth += 1,
            Token::Punct(b'>' | b')' | b']' | b'}') => depth = depth.saturating_sub(1),
            // The type's colon is the first at the item's depth, before a
            // path's `::` could be.
            Token::Punct(b':') if depth == 0 && colon.is_none() => colon = Some(*at),
            Token::Punct(b'=') if depth == 0 && colon.is_some() && equals.is_none() => {
                equals = Some(*at);
            }
            Token::Punct(b';') if depth == 0 => end = Some(*at),
            _ => {}
        }
    }
    let (colon, equals, end) = (colon?, equals?, end?);
    let written = |range: Range<usize>| rewritten(text, tokens, range, owner);
    let ty = written(colon + 1..equals);
    let value = written(equals + 1..end);
    let wheres = rewritten(wheres, &placed(wheres), 0..wheres.len(), owner);
    let wheres = match wheres.trim().trim_end_matches(',') {
        "" => String::new(),
        clause => format!(" where {clause}"),
    };
    let generics = lifetimes
        .iter()
        .chain(parameters)
        .copied()
        .collect::<Vec<_>>();
    let generics = match generics.as_slice() {
        [] => String::new(),
        _ => format!("<{}>", generics.join(", ")),
    };
    Some(format!(
        "pub fn {name}{generics}(_: &{owner}) -> {}{wheres} {{ {} }}",
        ty.trim(),
        value.trim()
    ))
}

/// The function of the member whose header is `header` and last token
/// `end` among `tokens`, over its impl's owner, named `name`: the impl's
/// lifetimes first among its parameters, then the member's own, then the
/// impl's type and const parameters, so a turbofish of the member's own
/// names them in order.
fn template(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    (header, end): (&Range<usize>, usize),
    owner: &Header<'_>,
    name: &str,
) -> Option<String> {
    let Header {
        lifetimes,
        parameters: impl_parameters,
        owner,
        wheres: impl_wheres,
    } = owner;
    let open = tokens.get(header.end)?.1;
    let close = tokens.get(end)?.1;
    let header = &tokens[header.clone()];
    let (own, inputs_at) = match header.first() {
        Some((Token::Punct(b'<'), at)) => {
            let close = closing(header, 0)?;
            (&text[at + 1..header[close].1], close + 1)
        }
        _ => ("", 0),
    };
    if header.get(inputs_at).map(|(token, _)| *token) != Some(Token::Punct(b'(')) {
        return None;
    }
    let inputs_close = closing(header, inputs_at)?;
    let inputs = split(&text[header[inputs_at].1 + 1..header[inputs_close].1]);
    let written = |range: Range<usize>| rewritten(text, tokens, range, owner);
    let mut parameters = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        match written_receiver(input, owner) {
            Some(receiver) if index == 0 => parameters.push(receiver),
            _ => {
                let start = offset_in(text, input);
                parameters.push(written(start..start + input.len()));
            }
        }
    }
    let rest_start = header[inputs_close].1 + 1;
    let where_at = header[inputs_close..]
        .iter()
        .find(|(token, _)| matches!(token, Token::Ident("where", _)))
        .map(|(_, at)| *at);
    let output = written(rest_start..where_at.unwrap_or(open));
    let own_wheres = where_at.map_or_else(String::new, |at| written(at + "where".len()..open));
    let impl_wheres = rewritten(
        impl_wheres,
        &placed(impl_wheres),
        0..impl_wheres.len(),
        owner,
    );
    let wheres = [impl_wheres.as_str(), own_wheres.as_str()]
        .into_iter()
        .map(|clause| clause.trim().trim_end_matches(','))
        .filter(|clause| !clause.is_empty())
        .collect::<Vec<_>>();
    let wheres = match wheres.as_slice() {
        [] => String::new(),
        clauses => format!(" where {}", clauses.join(", ")),
    };
    let body = written(open..close + 1);
    let generics = lifetimes
        .iter()
        .copied()
        .chain(split(own))
        .chain(impl_parameters.iter().copied())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let generics = match generics.as_slice() {
        [] => String::new(),
        _ => format!("<{}>", generics.join(", ")),
    };
    Some(format!(
        "pub fn {name}{generics}({}) {}{wheres} {body}",
        parameters.join(", "),
        output.trim()
    ))
}

#[cfg(test)]
mod tests {
    /// A concrete type's inherent method is a function over its owner,
    /// its receiver the first input, and an associated function one with
    /// no receiver; a generic owner's impl gives its parameters and
    /// where-clause to the function, after the member's own (#2770).
    #[test]
    fn an_inherent_member_is_a_function_over_its_owner() {
        let text = "pub struct Marker;\n\
                    impl Marker {\n\
                    pub fn marked<T: Clone>(&self, value: T) -> T where T: Copy { self.keep(); Self::make(value) }\n\
                    pub fn make<T>(value: T) -> T { value }\n\
                    }\n\
                    impl<'a, M: Clone> Shell<'a, M> where M: Send {\n\
                    pub fn capture<U>(&mut self, value: U) -> &mut Self { self.status = 1; self }\n\
                    }\n";
        let marked = super::Member::of(text, "Marker", "marked").expect("an inherent method");
        assert_eq!(
            marked.function,
            "pub fn __rawr_member__Marker__marked<T: Clone>(__rawr_receiver: &Marker, value: T) -> T \
             where T: Copy { __rawr_receiver.keep(); Marker::make(value) }"
        );
        assert!(text[marked.bytes].starts_with("pub fn marked"));
        let make = super::Member::of(text, "Marker", "make").expect("an associated function");
        assert_eq!(
            make.function,
            "pub fn __rawr_member__Marker__make<T>(value: T) -> T { value }"
        );
        let capture = super::Member::of(text, "Shell", "capture").expect("a generic owner's");
        assert_eq!(
            capture.function,
            "pub fn __rawr_member__Shell__capture<'a, U, M: Clone>(__rawr_receiver: &mut Shell<'a, M>, \
             value: U) -> &mut Shell<'a, M> where M: Send { __rawr_receiver.status = 1; __rawr_receiver }"
        );
    }

    /// A member of a trait's impl for a type no path names is a function
    /// over the impl's self type, named for its stand-in owner, the impl's
    /// lifetimes and parameters the function's (D1197.2).
    #[test]
    fn a_trait_impls_member_is_a_function_over_its_self_type() {
        let text = "pub trait IntoHint<'a> { fn into_hint(self) -> Hint<'a>; }\n\
                    impl<'a> IntoHint<'a> for &'a str {\n\
                    fn into_hint(self) -> Hint<'a> { Cow::Borrowed(self) }\n\
                    }\n\
                    impl<'a, T: Copy> IntoHint<'a> for (T, T) where T: Display {\n\
                    fn into_hint(self) -> Hint<'a> { let pair: Self = self; Cow::Owned(format!(\"{}\", pair.0)) }\n\
                    }\n";
        let at = |needle: &str| {
            let start = text.find(needle).expect("an impl");
            start..start + needle.len()
        };
        let text_impl = super::Member::of_impl(
            text,
            &at("impl<'a> IntoHint<'a> for &'a str"),
            "IntoHint_impl0",
            "into_hint",
        )
        .expect("a member of the impl for `&str`");
        assert_eq!(
            text_impl.function,
            "pub fn __rawr_member__IntoHint_impl0__into_hint<'a>(__rawr_receiver: &'a str) -> Hint<'a> \
             { Cow::Borrowed(__rawr_receiver) }"
        );
        let pair = super::Member::of_impl(
            text,
            &at("impl<'a, T: Copy>"),
            "IntoHint_impl1",
            "into_hint",
        )
        .expect("a member of the impl for a pair");
        assert_eq!(
            pair.function,
            "pub fn __rawr_member__IntoHint_impl1__into_hint<'a, T: Copy>(__rawr_receiver: (T, T)) -> Hint<'a> \
             where T: Display { let pair: (T, T) = __rawr_receiver; Cow::Owned(format!(\"{}\", pair.0)) }"
        );
    }

    /// An associated const of a trait's impl is a function of the impl's
    /// parameters that gives its value, as rustc inlines a const's value
    /// at each use, and takes the impl's owner, never read, which fixes
    /// those parameters at the type the read is at, as iced's fallback
    /// renderer's `ICON_FONT` is its `A`'s (D1197.2).
    #[test]
    fn a_trait_impls_associated_const_is_a_function_of_the_owner() {
        let text = "impl<A, B> core::text::Renderer for Renderer<A, B>\n\
                    where\n\
                    A: core::text::Renderer,\n\
                    {\n\
                    type Paragraph = A::Paragraph;\n\
                    const ICON_FONT: core::Font = A::ICON_FONT;\n\
                    const CHECKMARK_ICON: char = <Self as Fallback>::MARK;\n\
                    }\n";
        let impl_bytes = 0..text.len();
        let icon = super::Member::of_impl(text, &impl_bytes, "Renderer_impl1", "ICON_FONT")
            .expect("the impl's const");
        assert_eq!(
            icon.function,
            "pub fn __rawr_member__Renderer_impl1__ICON_FONT<A, B>(_: &Renderer<A, B>) -> core::Font \
             where A: core::text::Renderer { A::ICON_FONT }"
        );
        assert_eq!(
            &text[icon.bytes],
            "const ICON_FONT: core::Font = A::ICON_FONT;"
        );
        let mark = super::Member::of_impl(text, &impl_bytes, "Renderer_impl1", "CHECKMARK_ICON")
            .expect("the impl's other const");
        assert!(
            mark.function.ends_with(
                "-> char where A: core::text::Renderer { <Renderer<A, B> as Fallback>::MARK }"
            ),
            "{}",
            mark.function
        );
    }

    /// A generic owner's `Self` that a body's expression names is its type
    /// with a turbofish, as Rust's grammar asks there, and its type
    /// elsewhere; a `mut self` receiver is a mutable parameter whose name
    /// is no closure's capture of `self`, so the body assigns its fields.
    #[test]
    fn a_generic_owners_self_in_an_expression_takes_a_turbofish() {
        let text = "impl<T> Bus<T> {\n\
                    pub fn new() -> Self { Self { messages: Vec::new() } }\n\
                    pub fn edge(mut self, edge: char) -> Self { self.edge = edge; let _: Option<Self> = None; self }\n\
                    }\n";
        let new = super::Member::of(text, "Bus", "new").expect("an associated function");
        assert_eq!(
            new.function,
            "pub fn __rawr_member__Bus__new<T>() -> Bus<T> { Bus::<T> { messages: Vec::new() } }"
        );
        let edge = super::Member::of(text, "Bus", "edge").expect("a method");
        assert_eq!(
            edge.function,
            "pub fn __rawr_member__Bus__edge<T>(mut __rawr_receiver: Bus<T>, edge: char) -> Bus<T> \
             { __rawr_receiver.edge = edge; let _: Option<Bus<T>> = None; __rawr_receiver }"
        );
    }
}
