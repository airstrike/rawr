//! Rust's tokens as rawr's tokenizer reads them, and as `stringify!` prints
//! them.

use super::Token;
use crate::{Engine, Position};

/// `stringify!`'s text of `tokens` (each with where it starts in `text`),
/// which end where `end` closes the macro, as rustc's `print_tts` prints
/// them: each token as written, and a space after one that the source
/// spaces from the next unless `space_between` says no. `None` when a
/// position is not in `text`.
/// The integer literal `source` writes at `position`, when it writes one
/// there whose value is `value`, with its radix and separators: its suffix
/// is the next token's.
fn integer_as_written(source: &str, position: Position, value: crate::INT) -> Option<String> {
    let line = source.split('\n').nth(position.line()?.checked_sub(1)?)?;
    let written = line
        .chars()
        .skip(position.position()?.checked_sub(1)?)
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>();
    // A suffix, as `_u32` of `0xffffff_u32`, is a token of its own after
    // the number, which is printed after it: the number is written
    // without it, so the suffix is never printed twice.
    let start =
        if written.starts_with("0x") || written.starts_with("0o") || written.starts_with("0b") {
            2
        } else {
            0
        };
    let suffixes: &[char] = if start == 0 {
        &['u', 'i', 'f']
    } else {
        &['u', 'i']
    };
    let written = match written[start..].find(suffixes) {
        Some(at) => written[..start + at].trim_end_matches('_').to_owned(),
        None => written,
    };
    let digits = written.replace('_', "");
    let (radix, body) = match digits.get(..2) {
        Some("0x") => (16, &digits[2..]),
        Some("0o") => (8, &digits[2..]),
        Some("0b") => (2, &digits[2..]),
        _ => (10, digits.as_str()),
    };
    let end = body.find(['u', 'i']).unwrap_or(body.len());
    let parsed = u128::from_str_radix(&body[..end], radix).ok()?;
    #[allow(clippy::cast_sign_loss)]
    let wanted = value as u64;
    (u128::from(wanted) == parsed).then_some(written)
}

/// An expression's tokens as Rust's `stringify!` prints them: binary
/// operators spaced, nothing around `.`, `::` and brackets.
pub fn token_text(tokens: &[(Token, Position)]) -> String {
    printed(tokens, None).0
}

/// [`token_text`], each integer literal as `source` writes it at its
/// place, where it does: `0x00ff00` stays `0x00ff00`, as a macro that
/// stringifies it reads it (iced's `color!`), and not its value's digits.
pub fn token_text_in(tokens: &[(Token, Position)], source: Option<&str>) -> String {
    printed(tokens, source).0
}

/// Where the program writes each location call a crate macro call's
/// expansion holds, from the call's input `tokens` as [`token_text_in`]
/// prints them from `source` and where each call reads
/// (rawr-import's `expand::call::Location`): the token that starts the
/// input's own call, or `None` for one the macro wrote, which reads at the
/// call (#2291).
#[cfg(feature = "rust-import")]
pub fn location_origins(
    tokens: &[(Token, Position)],
    source: Option<&str>,
    locations: &[Option<u32>],
) -> Vec<Option<Position>> {
    let starts = printed(tokens, source).1;
    locations
        .iter()
        .map(|location| {
            let at = usize::try_from((*location)?).ok()?;
            let index = starts.binary_search(&at).ok()?;
            Some(tokens[index].1)
        })
        .collect()
}

/// `tokens` as [`token_text_in`] prints them from `source`, and the byte
/// offset in the text each token starts at.
fn printed(tokens: &[(Token, Position)], source: Option<&str>) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut starts = Vec::with_capacity(tokens.len());
    let mut previous: Option<&Token> = None;
    let mut unary = false;
    for (token, position) in tokens {
        let word = match token {
            Token::StringConstant(value) => format!("{:?}", value.as_str()),
            Token::CharConstant(value) => format!("{value:?}"),
            Token::IntegerConstant(value)
                if let Some(written) =
                    source.and_then(|source| integer_as_written(source, *position, *value)) =>
            {
                written
            }
            token => token.to_string(),
        };
        let operand_before = previous.is_some_and(ends_operand);
        let tight_before = matches!(
            token,
            Token::Period
                | Token::Comma
                | Token::RightParen
                | Token::RightBracket
                | Token::SemiColon
                | Token::DoubleColon
                | Token::Unit
        ) || matches!(token, Token::Reserved(word) if word.as_str() == "?")
            || matches!(token, Token::LeftParen | Token::LeftBracket | Token::Bang)
                && operand_before
            || matches!(token, Token::LeftParen | Token::LeftBracket)
                && matches!(previous, Some(Token::Bang));
        let tight_after_previous = unary
            || matches!(
                previous,
                Some(
                    Token::Period
                        | Token::LeftParen
                        | Token::LeftBracket
                        | Token::DoubleColon
                        | Token::Apostrophe
                )
            );
        if previous.is_some() && !tight_before && !tight_after_previous {
            text.push(' ');
        }
        // `-x`, `!x`, `&x`, `*x`: a prefix operator where no operand ends.
        unary = matches!(
            token,
            Token::UnaryMinus | Token::Minus | Token::Bang | Token::Ampersand | Token::Multiply
        ) && !operand_before;
        starts.push(text.len());
        text.push_str(&word);
        previous = Some(token);
    }
    (text, starts)
}

/// Where each call of `line!`, `column!` or `file!` among `tokens` starts:
/// the index of its name, or of the first segment of its path
/// (`core::line!()`).
pub fn location_calls(tokens: &[(Token, Position)]) -> impl Iterator<Item = usize> + '_ {
    tokens.iter().enumerate().filter_map(|(index, (token, _))| {
        let Token::Identifier(name) = token else {
            return None;
        };
        if !matches!(name.as_str(), "line" | "column" | "file")
            || !matches!(tokens.get(index + 1), Some((Token::Bang, _)))
        {
            return None;
        }
        let mut start = index;
        while start >= 2
            && matches!(tokens[start - 1].0, Token::DoubleColon)
            && matches!(tokens[start - 2].0, Token::Identifier(_))
        {
            start -= 2;
        }
        Some(start)
    })
}

/// Whether an operand can end at `token`, so an operator after it is binary.
fn ends_operand(token: &Token) -> bool {
    match token {
        Token::Identifier(_)
        | Token::IntegerConstant(_)
        | Token::StringConstant(_)
        | Token::ByteStringConstant(_)
        | Token::ByteConstant(_)
        | Token::CharConstant(_)
        | Token::True
        | Token::False
        | Token::Unit
        | Token::RightParen
        | Token::RightBracket
        | Token::RightBrace
        | Token::SelfValue => true,
        Token::FloatConstant(_) => true,
        Token::Reserved(word) => word.as_str() == "?",
        _ => false,
    }
}

/// The index of a free function's `&mut` parameter, which is its receiver
/// `this` at runtime: the function changes the caller's place in place,
/// and a call `f(&mut v, x)` is the method call `v.f(x)`.
/// `source` lexed as checked Rawr reads Rust, through its EOF marker.
pub fn lex_rust(engine: &Engine, source: &str) -> Vec<(Token, Position)> {
    let inputs = [source];
    let (mut stream, control) = engine.lex_raw(&inputs, None);
    control.borrow_mut().rust = true;
    let mut tokens = Vec::new();
    loop {
        let token = stream
            .next()
            .expect("token streams always produce their EOF marker");
        let is_eof = token.0 == Token::EOF;
        let token = match token {
            // Rust has no power operator: binary `**` is `*` then a
            // deref (`a * *b`), and `**=` is `*` then `*=`. The untyped
            // script lexer keeps `**`.
            (Token::PowerOf | Token::PowerOfAssign, position) => {
                let second = if token.0 == Token::PowerOf {
                    Token::Multiply
                } else {
                    Token::MultiplyAssign
                };
                let mut next = position;
                next.advance();
                tokens.push((Token::Multiply, position));
                (second, next)
            }
            token => token,
        };
        tokens.push(token);
        if is_eof {
            break;
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    /// A suffixed literal prints its suffix once, as the token after the
    /// number, where a macro's input passes `0xffffff_u32` on.
    #[test]
    fn a_suffixed_literal_prints_its_suffix_once() {
        let source = "f(0xffffff_u32, 50_u8)";
        let tokens = super::lex_rust(&crate::Engine::new_raw(), source)
            .into_iter()
            .filter(|(token, _)| *token != super::Token::EOF)
            .collect::<Vec<_>>();
        let text = super::token_text_in(&tokens, Some(source));
        assert_eq!(text.matches("u32").count(), 1, "{text}");
        assert_eq!(text.matches("u8").count(), 1, "{text}");
        assert!(text.contains("0xffffff"), "{text}");
    }
}
