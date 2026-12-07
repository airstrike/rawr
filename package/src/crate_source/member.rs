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
    /// module file `text`, written as a function over `owner`: `None` when
    /// no inherent impl of `owner` as a concrete type gives one, as an
    /// impl of `Wrapper<T>` doesn't.
    pub(crate) fn of(text: &str, owner: &str, name: &str) -> Option<Self> {
        let tokens = placed(text);
        module_items(text, &tokens)
            .into_iter()
            .filter(|item| item.keyword == "impl" && item.header.end < item.end)
            .find_map(|item| {
                let header = &tokens[item.header.clone()];
                let lifetimes = super::generic::inherent_lifetimes(text, header)?;
                let open = tokens.get(item.header.end)?.1;
                let owner_text = text[header.get(lifetimes.after)?.1..open].trim();
                let written = owner_text.split('<').next().unwrap_or(owner_text).trim();
                if written.rsplit("::").next() != Some(owner) {
                    return None;
                }
                let body = &tokens[item.header.end + 1..item.end];
                let method = module_items(text, body)
                    .into_iter()
                    .find(|method| method.keyword == "fn" && method.name == Some(name))?;
                let function = template(
                    text,
                    body,
                    (&method.header, method.end),
                    owner_text,
                    (&lifetimes.names, &rawr_runtime::naming::member(owner, name)),
                )?;
                Some(Self {
                    function,
                    bytes: method.bytes,
                })
            })
    }
}

/// The function of the member whose header is `header` and last token
/// `end` among `tokens`, over `owner`, its owner as its impl writes it,
/// with its impl's `lifetimes` first among its parameters, named `name`.
fn template(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    (header, end): (&Range<usize>, usize),
    owner: &str,
    (lifetimes, name): (&[&str], &str),
) -> Option<String> {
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
    let wheres = where_at.map_or_else(String::new, |at| written(at + "where".len()..open));
    let wheres = match wheres.trim().trim_end_matches(',') {
        "" => String::new(),
        clause => format!(" where {clause}"),
    };
    let body = written(open..close + 1);
    let generics = lifetimes
        .iter()
        .map(|lifetime| format!("'{lifetime}"))
        .chain(split(own).into_iter().map(str::to_owned))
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
    /// no receiver; a generic owner's impl gives none.
    #[test]
    fn an_inherent_member_is_a_function_over_its_owner() {
        let text = "pub struct Marker;\n\
                    impl Marker {\n\
                    pub fn marked<T: Clone>(&self, value: T) -> T where T: Copy { self.keep(); Self::make(value) }\n\
                    pub fn make<T>(value: T) -> T { value }\n\
                    }\n\
                    impl<T> Wrapper<T> { pub fn wrapped(&self) {} }\n";
        let marked = super::Member::of(text, "Marker", "marked").expect("an inherent method");
        assert_eq!(
            marked.function,
            "pub fn __rawr_member__Marker__marked<T: Clone>(__rawr_self: &Marker, value: T) -> T \
             where T: Copy { __rawr_self.keep(); Marker::make(value) }"
        );
        assert!(text[marked.bytes].starts_with("pub fn marked"));
        let make = super::Member::of(text, "Marker", "make").expect("an associated function");
        assert_eq!(
            make.function,
            "pub fn __rawr_member__Marker__make<T>(value: T) -> T { value }"
        );
        assert!(super::Member::of(text, "Wrapper", "wrapped").is_none());
    }
}
