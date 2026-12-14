//! The impl of a crate trait for a type no path names that a call of its
//! member selects (D1197.2): the impl's self type as its header writes it,
//! `&'a str`, `[T]` or `(u8, u8)`, matched against the call's type as
//! rustc's impl selection matches a concrete type, each of the impl's own
//! parameters standing for one type wherever it is written.

use std::collections::BTreeMap;
use std::ops::Range;

use rawr_resolve::project::polyglot::{placed, Token};

/// A type as written, its lifetimes left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `&T` or `&mut T`.
    Reference { mutable: bool, target: Box<Shape> },
    /// `*const T` or `*mut T`.
    Pointer { mutable: bool, target: Box<Shape> },
    /// `[T]`.
    Slice(Box<Shape>),
    /// `[T; N]`, its length as written.
    Array(Box<Shape>, String),
    /// `(A, B)`, and `()` with none.
    Tuple(Vec<Shape>),
    /// `!`.
    Never,
    /// `_`: any type.
    Inferred,
    /// One of the impl's own type parameters.
    Parameter(String),
    /// A path's last segment and its type arguments: `str`, `u8`,
    /// `Vec<T>`. Two paths to one type end in its name.
    Path { name: String, arguments: Vec<Shape> },
}

impl Shape {
    /// The type `text` writes, `parameters` the impl's own type
    /// parameters. `None` when it writes something else, or a `dyn` or
    /// `impl` type, which no concrete type is.
    pub(crate) fn of(text: &str, parameters: &[String]) -> Option<Self> {
        let tokens = placed(text);
        let mut reading = Reading {
            text,
            tokens: &tokens,
            at: 0,
            parameters,
        };
        let shape = reading.shape()?;
        (reading.at == tokens.len()).then_some(shape)
    }

    /// Whether `self`, an impl's self type, is `ty`, a type the call
    /// fixes, with each of the impl's parameters one type wherever it is
    /// written, as rustc unifies an impl's header with the type.
    pub(crate) fn selects(&self, ty: &Self) -> bool {
        self.binds(ty, &mut BTreeMap::new())
    }

    fn binds<'s>(&'s self, ty: &'s Self, bound: &mut BTreeMap<&'s str, &'s Self>) -> bool {
        match (self, ty) {
            (Self::Inferred, _) | (_, Self::Inferred) => true,
            (Self::Parameter(name), _) => match bound.get(name.as_str()) {
                Some(earlier) => *earlier == ty,
                None => {
                    bound.insert(name, ty);
                    true
                }
            },
            (
                Self::Reference { mutable, target },
                Self::Reference {
                    mutable: other,
                    target: other_target,
                },
            )
            | (
                Self::Pointer { mutable, target },
                Self::Pointer {
                    mutable: other,
                    target: other_target,
                },
            ) => mutable == other && target.binds(other_target, bound),
            (Self::Slice(element), Self::Slice(other)) => element.binds(other, bound),
            (Self::Array(element, length), Self::Array(other, other_length)) => {
                (length == other_length || !length.bytes().all(|byte| byte.is_ascii_digit()))
                    && element.binds(other, bound)
            }
            (Self::Tuple(members), Self::Tuple(others)) => {
                members.len() == others.len()
                    && members
                        .iter()
                        .zip(others)
                        .all(|(member, other)| member.binds(other, bound))
            }
            (Self::Never, Self::Never) => true,
            (
                Self::Path { name, arguments },
                Self::Path {
                    name: other,
                    arguments: others,
                },
            ) => {
                name == other
                    && arguments
                        .iter()
                        .zip(others)
                        .all(|(argument, other)| argument.binds(other, bound))
            }
            _ => false,
        }
    }
}

/// A walk over a type's tokens.
struct Reading<'r, 't> {
    text: &'t str,
    tokens: &'r [(Token<'t>, usize)],
    at: usize,
    parameters: &'r [String],
}

impl Reading<'_, '_> {
    fn peek(&self) -> Option<Token<'_>> {
        self.tokens.get(self.at).map(|(token, _)| *token)
    }

    fn punct(&self, byte: u8) -> bool {
        self.peek() == Some(Token::Punct(byte))
    }

    /// Whether the token at `at` is a lifetime's name: the tokens leave
    /// out its `'`.
    fn lifetime(&self, at: usize) -> bool {
        self.tokens.get(at).is_some_and(|(token, place)| {
            matches!(token, Token::Ident(..))
                && *place > 0
                && self.text.as_bytes()[place - 1] == b'\''
        })
    }

    fn shape(&mut self) -> Option<Shape> {
        match self.peek()? {
            Token::Punct(b'&') => {
                self.at += 1;
                if self.lifetime(self.at) {
                    self.at += 1;
                }
                let mutable = self.word("mut");
                if mutable {
                    self.at += 1;
                }
                let target = Box::new(self.shape()?);
                Some(Shape::Reference { mutable, target })
            }
            Token::Punct(b'*') => {
                self.at += 1;
                let mutable = self.word("mut");
                if !mutable && !self.word("const") {
                    return None;
                }
                self.at += 1;
                let target = Box::new(self.shape()?);
                Some(Shape::Pointer { mutable, target })
            }
            Token::Punct(b'!') => {
                self.at += 1;
                Some(Shape::Never)
            }
            Token::Punct(b'[') => {
                self.at += 1;
                let element = Box::new(self.shape()?);
                if self.punct(b']') {
                    self.at += 1;
                    return Some(Shape::Slice(element));
                }
                if !self.punct(b';') {
                    return None;
                }
                let start = self.tokens.get(self.at + 1)?.1;
                let mut depth = 0_usize;
                self.at += 1;
                loop {
                    match self.peek()? {
                        Token::Punct(b'[' | b'(' | b'{') => depth += 1,
                        Token::Punct(b']') if depth == 0 => break,
                        Token::Punct(b']' | b')' | b'}') => depth -= 1,
                        _ => {}
                    }
                    self.at += 1;
                }
                let end = self.tokens[self.at].1;
                self.at += 1;
                let length = self.text[start..end]
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .collect::<String>();
                Some(Shape::Array(element, length))
            }
            Token::Punct(b'(') => {
                self.at += 1;
                let mut members = Vec::new();
                while !self.punct(b')') {
                    members.push(self.shape()?);
                    if self.punct(b',') {
                        self.at += 1;
                    } else if !self.punct(b')') {
                        return None;
                    }
                }
                self.at += 1;
                // `(T)` is `T`; `(T,)` is a tuple.
                let single = members.len() == 1
                    && self.tokens.get(self.at - 2).map(|(token, _)| *token)
                        != Some(Token::Punct(b','));
                Some(if single {
                    members.pop()?
                } else {
                    Shape::Tuple(members)
                })
            }
            Token::Ident("dyn" | "impl" | "fn", _) => None,
            Token::Ident("_", _) => {
                self.at += 1;
                Some(Shape::Inferred)
            }
            Token::Ident(..) => self.path(),
            _ => None,
        }
    }

    fn word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Token::Ident(found, _)) if found == word)
    }

    /// A path, `::` first or not, to its last segment and that segment's
    /// type arguments; an impl's parameter when it is one of them alone.
    fn path(&mut self) -> Option<Shape> {
        let mut segments = Vec::new();
        loop {
            let Some(Token::Ident(segment, _)) = self.peek() else {
                return None;
            };
            segments.push(segment.to_owned());
            self.at += 1;
            let mut arguments = Vec::new();
            let turbofish = self.punct(b':')
                && self.tokens.get(self.at + 1).map(|(token, _)| *token)
                    == Some(Token::Punct(b':'))
                && self.tokens.get(self.at + 2).map(|(token, _)| *token)
                    == Some(Token::Punct(b'<'));
            if turbofish {
                self.at += 2;
            }
            if self.punct(b'<') {
                self.at += 1;
                while !self.punct(b'>') {
                    if self.lifetime(self.at) {
                        self.at += 1;
                    } else if matches!(self.peek(), Some(Token::Ident(..)))
                        && self.tokens.get(self.at + 1).map(|(token, _)| *token)
                            == Some(Token::Punct(b'='))
                    {
                        // An associated type's binding, `Item = T`.
                        self.at += 2;
                        self.shape()?;
                    } else {
                        arguments.push(self.shape()?);
                    }
                    if self.punct(b',') {
                        self.at += 1;
                    } else if !self.punct(b'>') {
                        return None;
                    }
                }
                self.at += 1;
            }
            let more = self.punct(b':')
                && self.tokens.get(self.at + 1).map(|(token, _)| *token)
                    == Some(Token::Punct(b':'));
            if !more {
                let name = segments.pop()?;
                if segments.is_empty() && arguments.is_empty() && self.parameters.contains(&name) {
                    return Some(Shape::Parameter(name));
                }
                return Some(Shape::Path { name, arguments });
            }
            self.at += 2;
        }
    }
}

/// The bytes of the self type the trait impl whose header is `header`
/// writes, in `header`: what follows its `for` outside brackets, up to its
/// where-clause or its end. `None` for an inherent impl.
pub(crate) fn self_type_bytes(header: &str) -> Option<Range<usize>> {
    let tokens = placed(header);
    let mut depth = 0_usize;
    let mut start = None;
    let mut end = header.len();
    for (index, (token, at)) in tokens.iter().enumerate() {
        match token {
            Token::Punct(b'>') if index > 0 && tokens[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>' | b')' | b']') => depth = depth.saturating_sub(1),
            // `for<'a>` binds a bound's lifetimes, and the impl's `for` is
            // followed by its self type.
            Token::Ident("for", _)
                if depth == 0
                    && start.is_none()
                    && tokens.get(index + 1).map(|(token, _)| *token)
                        != Some(Token::Punct(b'<')) =>
            {
                start = Some(tokens.get(index + 1)?.1);
            }
            Token::Ident("where", _) if depth == 0 && start.is_some() => {
                end = *at;
                break;
            }
            Token::Punct(b'{') if depth == 0 && start.is_some() => {
                end = *at;
                break;
            }
            _ => {}
        }
    }
    let start = start?;
    let trimmed = header[start..end].trim_end();
    Some(start..start + trimmed.len())
}

#[cfg(test)]
mod tests {
    use super::{self_type_bytes, Shape};

    fn shape(text: &str) -> Shape {
        Shape::of(text, &["T".to_owned()]).expect("a type")
    }

    /// An impl's self type selects a call's type as rustc's impl selection
    /// does: lifetimes left out, each parameter one type wherever it is
    /// written, and a path by its type's name.
    #[test]
    fn a_pathless_self_type_selects_by_its_structure() {
        assert!(shape("&'a str").selects(&shape("&str")));
        assert!(!shape("&'a str").selects(&shape("&mut str")));
        assert!(!shape("&'a str").selects(&shape("&[u8]")));
        assert!(shape("&[u8]").selects(&shape("&[u8]")));
        assert!(shape("(u8, u8)").selects(&shape("(u8, u8)")));
        assert!(!shape("(u8, u8)").selects(&shape("(u8, u16)")));
        assert!(shape("(T, T)").selects(&shape("(u8, u8)")));
        assert!(!shape("(T, T)").selects(&shape("(u8, u16)")));
        assert!(shape("[T; 4]").selects(&shape("[u8; 4]")));
        assert!(!shape("[T; 4]").selects(&shape("[u8; 3]")));
        assert!(shape("&'a [T]").selects(&shape("&[iced_core::Color]")));
        assert!(shape("&'a crate::Color").selects(&shape("&iced_core::Color")));
        assert!(shape("(T,)").selects(&shape("(u8,)")));
        assert!(!shape("(T,)").selects(&shape("u8")));
        assert!(shape("Vec<T>").selects(&shape("std::vec::Vec<u8>")));
        assert_eq!(Shape::of("dyn Fn()", &[]), None);
    }

    /// A trait impl's self type follows its `for`, never a bound's
    /// `for<'a>`, and an inherent impl writes none.
    #[test]
    fn a_trait_impls_self_type_follows_its_for() {
        let header = "impl<'a> IntoFragment<'a> for &'a str where &'a str: Copy";
        let bytes = self_type_bytes(header).expect("a trait impl");
        assert_eq!(&header[bytes], "&'a str");
        let header = "impl<F> Tagged for (F, u8)\nwhere\n    F: for<'a> Fn(&'a u8),\n";
        let bytes = self_type_bytes(header).expect("a trait impl");
        assert_eq!(&header[bytes], "(F, u8)");
        assert_eq!(self_type_bytes("impl<T> Bus<T>"), None);
    }
}
