//! The compiler sidecar's wire form: each id written once, and every value
//! read at whatever depth rustc's types reach.
//!
//! A body names the same definitions over and over: every field, argument
//! and bound of every signature names its type's id, and an id spells its
//! crate in full. So a body leads with `"ids"`, each distinct id in full in
//! the order the body first names it, and names an id everywhere else by
//! its index there (protocol 67). The fragment that holds a body holds its
//! ids, so the publication and the shared document splice fragments as
//! they did.
//!
//! A body names the same files over and over too: every span spells its
//! file's path, some two million spans over some eight thousand files in
//! a large workspace. So after its ids a body writes `"files"`, each
//! distinct path once in the order the body first names it, and a span
//! names its file by its index there (protocol 145). The spans read from
//! one body share each path's one allocation.
//!
//! Depth is rustc's: a long combinator type nests as deep as its source
//! does. serde_json's default recursion limit of 128 is no bound of the
//! protocol, so a document reads with no limit on a stack that grows.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

use serde::de::{self, DeserializeOwned, Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

std::thread_local! {
    /// The ids of the fragment being read: a fragment's `ids` sets them,
    /// and its end clears them.
    static IDS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    /// The files of the fragment being read, as its ids are.
    static FILES: RefCell<Vec<Arc<str>>> = const { RefCell::new(Vec::new()) };
}

/// An id object, as `model::Id` serializes: the only object whose first key
/// is `authority`.
const ID: &[u8] = b"{\"authority\":";

/// The key a span's file is written under, as `model::Span` serializes,
/// and the key that follows the file, which no other object's `file` has.
const FILE: &[u8] = b"\"file\":";
const AFTER_FILE: &[u8] = b",\"byte_start\":";

/// Rewrite a serialized body so it leads with its ids and its files and
/// names each id and each span's file by its index in them. The meaning is
/// the body's: reading an index gives the id or the path written there.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn intern(body: &[u8]) -> Vec<u8> {
    let mut ids = Vec::<&[u8]>::new();
    let mut indices = std::collections::HashMap::<&[u8], usize>::new();
    let mut files = Vec::<&[u8]>::new();
    let mut file_indices = std::collections::HashMap::<&[u8], usize>::new();
    let mut fields = Vec::with_capacity(body.len());
    let mut copied = 0;
    let mut cursor = 0;
    while cursor < body.len() {
        match body[cursor] {
            // A span's file: the path, as it is written, quotes and all.
            b'"' if body[cursor..].starts_with(FILE)
                && body.get(cursor + FILE.len()) == Some(&b'"') =>
            {
                let start = cursor + FILE.len();
                let end = string_end(body, start);
                if body[end.min(body.len())..].starts_with(AFTER_FILE) {
                    let file = &body[start..end];
                    let next = files.len();
                    let index = *file_indices.entry(file).or_insert_with(|| {
                        files.push(file);
                        next
                    });
                    fields.extend_from_slice(&body[copied..start]);
                    fields.extend_from_slice(index.to_string().as_bytes());
                    copied = end;
                }
                cursor = end;
            }
            b'"' => cursor = string_end(body, cursor),
            b'{' if body[cursor..].starts_with(ID) => {
                let end = object_end(body, cursor);
                let id = &body[cursor..end];
                let next = ids.len();
                let index = *indices.entry(id).or_insert_with(|| {
                    ids.push(id);
                    next
                });
                fields.extend_from_slice(&body[copied..cursor]);
                fields.extend_from_slice(index.to_string().as_bytes());
                copied = end;
                cursor = end;
            }
            _ => cursor += 1,
        }
    }
    fields.extend_from_slice(&body[copied..]);
    let written = ids
        .iter()
        .chain(&files)
        .map(|entry| entry.len().saturating_add(1))
        .sum::<usize>();
    let mut interned = Vec::with_capacity(fields.len().saturating_add(written).saturating_add(20));
    interned.extend_from_slice(b"{\"ids\":[");
    for (index, id) in ids.iter().enumerate() {
        if index != 0 {
            interned.push(b',');
        }
        interned.extend_from_slice(id);
    }
    interned.push(b']');
    // A body with no span writes no files.
    if !files.is_empty() {
        interned.extend_from_slice(b",\"files\":[");
        for (index, file) in files.iter().enumerate() {
            if index != 0 {
                interned.push(b',');
            }
            interned.extend_from_slice(file);
        }
        interned.push(b']');
    }
    // The body's own fields, after its opening brace.
    let rest = fields.get(1..).unwrap_or(b"}");
    if rest != b"}" {
        interned.push(b',');
    }
    interned.extend_from_slice(rest);
    interned
}

/// The index just past the string that opens at `start`.
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut cursor = start.saturating_add(1);
    while let Some(&byte) = bytes.get(cursor) {
        match byte {
            b'\\' => cursor = cursor.saturating_add(2),
            b'"' => return cursor.saturating_add(1),
            _ => cursor += 1,
        }
    }
    bytes.len()
}

/// The index just past the object or array that opens at `start`.
fn object_end(bytes: &[u8], start: usize) -> usize {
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
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return cursor.saturating_add(1);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    bytes.len()
}

/// Read a document of fragments whose ids are written once. No fragment's
/// ids outlive the read, whatever it returns.
pub(crate) fn read_fragments<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    forget();
    let read = read(bytes);
    forget();
    read
}

/// Clear the ids and the files of the fragment being read.
fn forget() {
    IDS.with(|ids| ids.borrow_mut().clear());
    FILES.with(|files| files.borrow_mut().clear());
}

/// [`read_fragments`] of a document read from `reader` as it reads, so no
/// copy of its whole text is held.
#[cfg(feature = "rustc-driver")]
pub(crate) fn read_fragments_from<T: DeserializeOwned>(
    reader: impl std::io::Read,
) -> serde_json::Result<T> {
    forget();
    let read = read_seeded_from(reader, PhantomData::<T>);
    forget();
    read
}

/// Read one JSON value at any depth.
#[cfg(feature = "rustc-driver")]
pub(crate) fn read<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    read_borrowed(bytes)
}

/// Read one JSON value at any depth, borrowing from `bytes` where it can.
#[cfg(feature = "rustc-driver")]
pub(crate) fn read_borrowed<'bytes, T: Deserialize<'bytes>>(
    bytes: &'bytes [u8],
) -> serde_json::Result<T> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    deserializer.disable_recursion_limit();
    let value = T::deserialize(serde_stacker::Deserializer::new(&mut deserializer))?;
    deserializer.end()?;
    Ok(value)
}

/// Read one JSON value at any depth as `seed` reads it, from `reader` as
/// it reads: no copy of the whole text is held, so a seed that skips most
/// of a large file holds only what it keeps.
#[cfg(feature = "rustc-driver")]
pub(crate) fn read_seeded_from<'de, R: std::io::Read, S: de::DeserializeSeed<'de>>(
    reader: R,
    seed: S,
) -> serde_json::Result<S::Value> {
    let mut deserializer = serde_json::Deserializer::from_reader(reader);
    deserializer.disable_recursion_limit();
    let value = seed.deserialize(serde_stacker::Deserializer::new(&mut deserializer))?;
    deserializer.end()?;
    Ok(value)
}

/// Without the driver no compiler sidecar is read, so serde_json's own
/// limit stands.
#[cfg(not(feature = "rustc-driver"))]
pub(crate) fn read<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    serde_json::from_slice(bytes)
}

/// A fragment's ids, now the ones its later fields name: written after its
/// handshake and before its body's fields. `close` ends them.
#[derive(Debug, Default)]
pub(crate) struct Opened {
    ids: usize,
}

impl Opened {
    /// End the fragment's ids, so the next fragment names none of them.
    pub(crate) fn close(self) -> usize {
        IDS.with(|ids| ids.borrow_mut().clear());
        self.ids
    }
}

impl<'de> Deserialize<'de> for Opened {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let written = Vec::<Value>::deserialize(deserializer)?;
        let ids = written.len();
        IDS.with(|current| *current.borrow_mut() = written);
        Ok(Self { ids })
    }
}

/// A fragment's files, now the ones its spans name: written after its ids
/// and before its body's fields. `close` ends them.
#[derive(Debug, Default)]
pub(crate) struct Files;

impl Files {
    /// End the fragment's files, so the next fragment names none of them.
    pub(crate) fn close(self) {
        FILES.with(|files| files.borrow_mut().clear());
    }
}

impl<'de> Deserialize<'de> for Files {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let written = Vec::<Box<str>>::deserialize(deserializer)?;
        FILES.with(|current| *current.borrow_mut() = written.into_iter().map(Arc::from).collect());
        Ok(Self)
    }
}

/// Read a span's file written in full, or by its index in its fragment's
/// files: the path, which every span that names the index shares.
pub(crate) fn file<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<str>, D::Error> {
    deserializer.deserialize_any(WrittenFile)
}

/// [`file`], owned.
pub(crate) fn file_owned<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    file(deserializer).map(|file| String::from(&*file))
}

struct WrittenFile;

impl Visitor<'_> for WrittenFile {
    type Value = Arc<str>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a file's path, or its index in its fragment's files")
    }

    fn visit_u64<E: de::Error>(self, index: u64) -> Result<Arc<str>, E> {
        FILES.with(|files| {
            usize::try_from(index)
                .ok()
                .and_then(|index| files.borrow().get(index).cloned())
                .ok_or_else(|| {
                    E::custom(format!("file {index} names none of its fragment's files"))
                })
        })
    }

    fn visit_str<E: de::Error>(self, path: &str) -> Result<Arc<str>, E> {
        Ok(Arc::from(path))
    }
}

/// Read an id written in full, as `T`'s fields, or by its index in its
/// fragment's ids.
pub(crate) fn id<'de, T, D>(deserializer: D) -> Result<T, D::Error>
where
    T: DeserializeOwned,
    D: Deserializer<'de>,
{
    deserializer.deserialize_any(Written(PhantomData))
}

struct Written<T>(PhantomData<T>);

impl<'de, T: DeserializeOwned> Visitor<'de> for Written<T> {
    type Value = T;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("an id, or its index in its fragment's ids")
    }

    fn visit_u64<E: de::Error>(self, index: u64) -> Result<T, E> {
        IDS.with(|ids| {
            let ids = ids.borrow();
            let id = usize::try_from(index)
                .ok()
                .and_then(|index| ids.get(index))
                .ok_or_else(|| E::custom(format!("id {index} names none of its fragment's ids")))?;
            T::deserialize(id).map_err(E::custom)
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(de::value::MapAccessDeserializer::new(map))
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::{intern, read_fragments, Opened};

    const ID: &str = r#"{"authority":{"kind":"compiler","crate_name":"core","stable_crate_id":"0123456789abcdef"},"def_path_hash":"efcdab89674523010000000000000001","namespace":"type"}"#;

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Fields {
        authority: serde_json::Value,
        def_path_hash: String,
        namespace: String,
    }

    #[derive(Debug, PartialEq)]
    struct Id(Fields);

    impl<'de> Deserialize<'de> for Id {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            super::id(deserializer).map(Id)
        }
    }

    /// A fragment as `protocol::Fragment` reads one: its ids end with it.
    #[derive(Debug, Deserialize)]
    #[serde(from = "Part")]
    struct Fragment {
        types: Vec<Type>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Part {
        #[serde(default)]
        ids: Opened,
        types: Vec<Type>,
    }

    impl From<Part> for Fragment {
        fn from(part: Part) -> Self {
            part.ids.close();
            Self { types: part.types }
        }
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Document {
        fragments: Vec<Fragment>,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Type {
        Definition { id: Id, arguments: Vec<Type> },
    }

    /// A type nested `depth` deep, each level naming the same id.
    fn nested(depth: usize) -> String {
        let mut ty = format!(r#"{{"kind":"definition","id":{ID},"arguments":[]}}"#);
        for _ in 0..depth {
            ty = format!(r#"{{"kind":"definition","id":{ID},"arguments":[{ty}]}}"#);
        }
        format!(r#"{{"types":[{ty}]}}"#)
    }

    /// The types a document of one fragment holds.
    fn types(bytes: &[u8]) -> Vec<Type> {
        read_fragments::<Fragment>(bytes).unwrap().types
    }

    /// A body's spans name their files by index in the files it writes
    /// once, and read as they did: two spans of one file share the one
    /// path, and a `file` that is no span's stays as it is written.
    #[test]
    fn a_file_is_written_once_and_the_spans_that_name_it_share_its_path() {
        use std::sync::Arc;

        #[derive(Debug, Deserialize, PartialEq)]
        #[serde(deny_unknown_fields)]
        struct Span {
            #[serde(deserialize_with = "super::file")]
            file: Arc<str>,
            byte_start: u32,
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Part {
            #[serde(default)]
            ids: Opened,
            #[serde(default)]
            files: super::Files,
            spans: Vec<Span>,
            file: String,
        }

        let read = |bytes: &[u8]| {
            let part = read_fragments::<Part>(bytes).unwrap();
            part.ids.close();
            part.files.close();
            (part.spans, part.file)
        };
        let lib = "/work/src/lib.rs";
        let quoted = r#"/work/src/a \"b\".rs"#;
        let span = |file: &str, at: u32| format!(r#"{{"file":"{file}","byte_start":{at}}}"#);
        let body = format!(
            r#"{{"spans":[{},{},{}],"file":"{lib}"}}"#,
            span(lib, 1),
            span(quoted, 2),
            span(lib, 3)
        );
        let interned = intern(body.as_bytes());
        let text = std::str::from_utf8(&interned).unwrap();
        assert_eq!(
            text,
            format!(
                r#"{{"ids":[],"files":["{lib}","{quoted}"],"spans":[{{"file":0,"byte_start":1}},{{"file":1,"byte_start":2}},{{"file":0,"byte_start":3}}],"file":"{lib}"}}"#
            )
        );
        let (spans, plain) = read(&interned);
        assert_eq!(
            (&spans, &plain),
            (&read(body.as_bytes()).0, &lib.to_owned())
        );
        assert_eq!(&*spans[1].file, r#"/work/src/a "b".rs"#);
        assert!(Arc::ptr_eq(&spans[0].file, &spans[2].file));
        // The files end with their fragment.
        assert!(read_fragments::<Span>(br#"{"file":0,"byte_start":1}"#).is_err());
    }

    /// A repeated id is written once, and the body reads as it did.
    #[test]
    fn a_repeated_id_is_written_once() {
        let body = nested(40);
        let interned = intern(body.as_bytes());
        let text = std::str::from_utf8(&interned).unwrap();
        assert_eq!(text.matches("\"authority\"").count(), 1);
        assert!(text.starts_with(&format!(r#"{{"ids":[{ID}],"types":"#)));
        assert!(
            interned.len() * 4 < body.len(),
            "{} of {}",
            interned.len(),
            body.len()
        );
        assert_eq!(types(&interned), types(body.as_bytes()));
    }

    /// A value nested far past serde_json's 128 levels reads, written in
    /// full and with its ids written once.
    #[test]
    fn a_value_deeper_than_128_levels_round_trips() {
        let body = nested(400);
        let interned = intern(body.as_bytes());
        let read = types(&interned);
        assert_eq!(read, types(body.as_bytes()));
        let mut depth = 0;
        let mut ty = &read[0];
        loop {
            let Type::Definition { arguments, .. } = ty;
            let Some(argument) = arguments.first() else {
                break;
            };
            depth += 1;
            ty = argument;
        }
        assert_eq!(depth, 400);
    }

    /// An index no id of its fragment answers is refused, as is one in a
    /// fragment after the one whose ids it would name.
    #[test]
    fn an_index_outside_its_fragments_ids_is_refused() {
        let unknown = r#"{"ids":[],"types":[{"kind":"definition","id":0,"arguments":[]}]}"#;
        assert!(read_fragments::<Fragment>(unknown.as_bytes()).is_err());
        let first = String::from_utf8(intern(nested(1).as_bytes())).unwrap();
        let both = format!(r#"{{"fragments":[{first},{first}]}}"#);
        let read = read_fragments::<Document>(both.as_bytes()).unwrap();
        assert_eq!(read.fragments.len(), 2);
        let after = r#"{"types":[{"kind":"definition","id":0,"arguments":[]}]}"#;
        let stale = format!(r#"{{"fragments":[{first},{after}]}}"#);
        assert!(read_fragments::<Document>(stale.as_bytes()).is_err());
    }

    /// An `authority` key inside a string is text, not an id.
    #[test]
    fn an_id_spelled_inside_a_string_is_text() {
        let body = r#"{"note":"{\"authority\":1}","types":[]}"#;
        let interned = intern(body.as_bytes());
        assert_eq!(
            std::str::from_utf8(&interned).unwrap(),
            r#"{"ids":[],"note":"{\"authority\":1}","types":[]}"#
        );
    }
}
