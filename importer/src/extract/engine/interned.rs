//! A recorded table's objects, each distinct one written once.
//!
//! A table's answers name the same values over and over: every id spells
//! its crate's authority in full, every span its file, and one emission
//! answers many units. So a table leads with `objects`, each distinct
//! object of its answers once, and an answer names an object it holds by
//! its index there, as `{"@":7}`. An object names the objects inside it
//! the same way, always by a smaller index. Reading a reference gives back
//! the object's own text, so an answer expands to exactly the text that
//! was written (table schema 11).
//!
//! An object is named by reference only where the reference is shorter
//! than the object. Arrays, strings and numbers stay where they are.

use std::collections::HashMap;
use std::fmt;

use serde_json::value::RawValue;

/// How a reference opens: an object whose only key is `@`. No serialized
/// Rust value has a field named `@`, and [`Writer::intern`] refuses text
/// that holds such an object anyway.
const REFERENCE_TEXT: &str = "{\"@\":";
const REFERENCE: &[u8] = REFERENCE_TEXT.as_bytes();

/// Text that cannot be recorded: it holds an object whose first key is `@`,
/// which would read back as a reference, or it is not one JSON value. Such
/// a table is not recorded, which costs only a later extraction.
#[derive(Debug)]
pub(crate) struct Unrecordable;

impl fmt::Display for Unrecordable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a recorded answer holds an object keyed `@` or is not one JSON value")
    }
}

/// Writes answers with each distinct object once, for one table.
#[derive(Default)]
pub(crate) struct Writer {
    indices: HashMap<Box<str>, usize>,
    /// One buffer per open object, reused across answers.
    open: Vec<String>,
}

impl Writer {
    /// `text`, one JSON value, with each object longer than its reference
    /// named by that reference.
    pub(crate) fn intern(&mut self, text: &str) -> Result<Box<RawValue>, Unrecordable> {
        let bytes = text.as_bytes();
        let mut depth = 0;
        self.buffer(0).clear();
        let mut cursor = 0;
        while let Some(offset) = bytes[cursor..]
            .iter()
            .position(|byte| matches!(byte, b'"' | b'{' | b'}'))
        {
            let at = cursor + offset;
            self.open[depth].push_str(&text[cursor..at]);
            match bytes[at] {
                b'"' => {
                    let end = string_end(bytes, at);
                    self.open[depth].push_str(&text[at..end]);
                    cursor = end;
                    continue;
                }
                b'{' if bytes[at..].starts_with(REFERENCE) => return Err(Unrecordable),
                b'{' => {
                    depth += 1;
                    let object = self.buffer(depth);
                    object.clear();
                    object.push('{');
                }
                _ if depth == 0 => return Err(Unrecordable),
                _ => {
                    self.open[depth].push('}');
                    let object = std::mem::take(&mut self.open[depth]);
                    depth -= 1;
                    self.name(&object, depth);
                    self.open[depth + 1] = object;
                }
            }
            cursor = at + 1;
        }
        if depth != 0 {
            return Err(Unrecordable);
        }
        self.open[0].push_str(&text[cursor..]);
        RawValue::from_string(std::mem::take(&mut self.open[0])).map_err(|_| Unrecordable)
    }

    /// Every object interned, in index order, as one JSON array.
    pub(crate) fn objects(self) -> Result<Box<RawValue>, Unrecordable> {
        let mut ordered = vec![""; self.indices.len()];
        for (object, &index) in &self.indices {
            ordered[index] = object;
        }
        let length = ordered.iter().map(|object| object.len() + 1).sum::<usize>();
        let mut text = String::with_capacity(length + 2);
        text.push('[');
        for (index, object) in ordered.iter().enumerate() {
            if index != 0 {
                text.push(',');
            }
            text.push_str(object);
        }
        text.push(']');
        RawValue::from_string(text).map_err(|_| Unrecordable)
    }

    fn buffer(&mut self, depth: usize) -> &mut String {
        if self.open.len() <= depth {
            self.open.resize_with(depth + 1, String::new);
        }
        &mut self.open[depth]
    }

    /// Write the closed `object` into the object open at `depth`: by
    /// reference when that is shorter. An object kept once is always
    /// longer than its reference.
    fn name(&mut self, object: &str, depth: usize) {
        let index = match self.indices.get(object) {
            Some(&index) => index,
            None if reference_length(self.indices.len()) < object.len() => {
                let index = self.indices.len();
                self.indices.insert(object.into(), index);
                index
            }
            None => {
                self.open[depth].push_str(object);
                return;
            }
        };
        let parent = &mut self.open[depth];
        parent.push_str(REFERENCE_TEXT);
        parent.push_str(&index.to_string());
        parent.push('}');
    }
}

/// The length of the reference to object `index`.
fn reference_length(index: usize) -> usize {
    REFERENCE.len()
        + index
            .checked_ilog10()
            .map_or(1, |digits| digits as usize + 1)
        + 1
}

/// A table's objects as read: the array's text, and where each object in it
/// starts and ends.
pub(crate) struct Objects {
    text: Box<str>,
    spans: Vec<(usize, usize)>,
}

impl Objects {
    /// The objects of `array`, a JSON array of objects; `None` when it is
    /// not one.
    pub(crate) fn read(array: Box<RawValue>) -> Option<Self> {
        let text = Box::<str>::from(array);
        let bytes = text.as_bytes();
        let mut spans = Vec::new();
        let mut cursor = bytes.iter().position(|byte| *byte == b'[')? + 1;
        loop {
            cursor += whitespace(&bytes[cursor..]);
            match bytes.get(cursor)? {
                b']' => break,
                b',' if !spans.is_empty() => cursor += 1,
                b'{' => {
                    let end = object_end(bytes, cursor)?;
                    spans.push((cursor, end));
                    cursor = end;
                }
                _ => return None,
            }
        }
        Some(Self { text, spans })
    }

    /// `compact`'s full text, each reference replaced by its object's;
    /// `None` when a reference names no object before the one naming it.
    pub(crate) fn expand(&self, compact: &str) -> Option<String> {
        let mut expanded = String::with_capacity(compact.len().saturating_mul(4));
        // Each text being copied, where its copy is, and the objects it may
        // name: any for the answer, only earlier ones for an object.
        let mut stack = vec![(compact, 0, self.spans.len())];
        while let Some((text, cursor, bound)) = stack.last_mut() {
            let bytes = text.as_bytes();
            let Some(offset) = bytes[*cursor..]
                .iter()
                .position(|byte| matches!(byte, b'"' | b'{'))
            else {
                expanded.push_str(&text[*cursor..]);
                stack.pop();
                continue;
            };
            let at = *cursor + offset;
            expanded.push_str(&text[*cursor..at]);
            if bytes[at] == b'"' {
                let end = string_end(bytes, at);
                expanded.push_str(&text[at..end]);
                *cursor = end;
                continue;
            }
            let Some(rest) = bytes[at..].strip_prefix(REFERENCE) else {
                expanded.push('{');
                *cursor = at + 1;
                continue;
            };
            let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
            if rest.get(digits) != Some(&b'}') {
                return None;
            }
            let index = text[at + REFERENCE.len()..][..digits]
                .parse::<usize>()
                .ok()?;
            if index >= *bound {
                return None;
            }
            *cursor = at + REFERENCE.len() + digits + 1;
            let (start, end) = self.spans[index];
            stack.push((&self.text[start..end], 0, index));
        }
        Some(expanded)
    }
}

fn whitespace(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|byte| byte.is_ascii_whitespace())
        .count()
}

/// The index just past the string that opens at `start`.
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start + 1;
    while let Some(&byte) = bytes.get(cursor) {
        match byte {
            b'\\' => cursor += 2,
            b'"' => return cursor + 1,
            _ => cursor += 1,
        }
    }
    bytes.len()
}

/// The index just past the object that opens at `start`, when it closes.
fn object_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let mut cursor = start;
    while let Some(&byte) = bytes.get(cursor) {
        match byte {
            b'"' => {
                cursor = string_end(bytes, cursor);
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(cursor + 1);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{Objects, Writer};

    const ID: &str = r#"{"authority":{"kind":"compiler","crate_name":"serde","stable_crate_id":"d966563fd8a06ffa"},"def_path_hash":"fa6fa0d83f5666d918228e1818b8a0e4","namespace":"type"}"#;

    /// An id named by two answers is written once, its authority with it,
    /// and each answer expands to exactly the text it was written from.
    #[test]
    fn a_repeated_object_is_written_once_and_expands_to_its_text() {
        let first = format!(
            r#"[{{"Definition":{{"id":{ID},"note":"{{\"@\":0}}","owner":{{"kind":"free"}}}}}}]"#
        );
        let second = format!(r#"[{{"Relevance":{{"ids":[{ID},{ID}]}}}},{{"kind":"free"}},[]]"#);
        let mut writer = Writer::default();
        let compact = [&first, &second].map(|text| writer.intern(text).unwrap());
        let objects = writer.objects().unwrap();
        assert_eq!(objects.get().matches("\"authority\"").count(), 1);
        assert_eq!(objects.get().matches("stable_crate_id").count(), 1);
        assert!(compact.iter().all(|text| !text.get().contains("authority")));
        let objects = Objects::read(objects).unwrap();
        assert_eq!(objects.expand(compact[0].get()).unwrap(), first);
        assert_eq!(objects.expand(compact[1].get()).unwrap(), second);
        // A reference to an object past the ones written does not read.
        assert!(objects.expand(r#"[{"@":99}]"#).is_none());
        // Text that already holds a reference's shape is refused.
        assert!(Writer::default().intern(r#"[{"@":0}]"#).is_err());
    }
}
