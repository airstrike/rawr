//! One instance's layout as rustc gave it, and the record file's parse.

use std::collections::HashMap;
use std::path::PathBuf;

use super::family;
use crate::std_value::type_id::Key;

/// The record file's first column, with its format's version.
const HEADER: &str = "rawr.layout/v1";

/// What a value of a type takes in memory, as rustc gives it: its size
/// and alignment in bytes, and whether it needs a drop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    size: usize,
    align: usize,
    needs_drop: bool,
}

impl Shape {
    /// The shape of `T`, as the compiler that built this process gives it.
    #[must_use]
    pub const fn of<T>() -> Self {
        Self {
            size: size_of::<T>(),
            align: align_of::<T>(),
            needs_drop: std::mem::needs_drop::<T>(),
        }
    }

    /// The size, in bytes.
    #[must_use]
    pub const fn size(self) -> usize {
        self.size
    }

    /// The alignment, in bytes, a power of two.
    #[must_use]
    pub const fn align(self) -> usize {
        self.align
    }

    /// Whether dropping a value runs code.
    #[must_use]
    pub const fn needs_drop(self) -> bool {
        self.needs_drop
    }
}

/// What dropping a value of a recorded type runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drops {
    /// Nothing: the type needs no drop.
    None,
    /// Its fields' drops alone.
    Fields,
    /// Its own `Drop`, then its fields'.
    Own,
}

/// One field of a recorded instance.
#[derive(Debug)]
pub struct Slot {
    name: Box<str>,
    /// `Owner.field`, for messages and tokens, kept for the process.
    label: &'static str,
    offset: usize,
    shape: Shape,
    family: family::Key,
}

impl Slot {
    /// The field's name, as `0` or `size`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The place's name for messages, as `Tag.0`.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        self.label
    }

    /// Where the field sits in its struct, in bytes.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }

    /// The field's shape.
    #[must_use]
    pub const fn shape(&self) -> Shape {
        self.shape
    }

    /// The family its frames are keyed by.
    #[must_use]
    pub const fn family(&self) -> &family::Key {
        &self.family
    }
}

/// rustc's layout of one instance of a struct: its shape, what dropping
/// it runs and where each field sits.
#[derive(Debug)]
pub struct Record {
    key: Key,
    family: family::Key,
    name: Box<str>,
    shape: Shape,
    drops: Drops,
    fields: Vec<Slot>,
}

impl Record {
    /// The instance's `TypeId` key (D1191.1).
    #[must_use]
    pub const fn key(&self) -> &Key {
        &self.key
    }

    /// The family its frames are keyed by.
    #[must_use]
    pub const fn family(&self) -> &family::Key {
        &self.family
    }

    /// The type's name, as `core::any::type_name` gives it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The type's shape.
    #[must_use]
    pub const fn shape(&self) -> Shape {
        self.shape
    }

    /// What dropping a value of it runs.
    #[must_use]
    pub const fn drops(&self) -> Drops {
        self.drops
    }

    /// Its fields, in the order rustc declares them.
    #[must_use]
    pub fn fields(&self) -> &[Slot] {
        &self.fields
    }

    /// Its field `name`, with its index among [`Record::fields`].
    #[must_use]
    pub fn field(&self, name: &str) -> Option<(usize, &Slot)> {
        self.fields
            .iter()
            .enumerate()
            .find(|(_, slot)| &*slot.name == name)
    }
}

/// Why a record file was not admitted.
#[derive(Debug)]
#[non_exhaustive]
pub enum Refused {
    /// The file could not be read.
    Read {
        /// The file.
        path: PathBuf,
        /// Why it could not be read.
        source: std::io::Error,
    },
    /// The file was recorded for another floor's build (D1149.3).
    Digest {
        /// The digest the file names.
        recorded: Box<str>,
        /// The running floor's digest.
        floor: Box<str>,
    },
    /// A line is not as rawr's driver writes it.
    Malformed {
        /// The line's number, from 1.
        line: usize,
        /// What is wrong with it.
        reason: Malformed,
    },
}

/// What is wrong with a line of a record file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Malformed {
    /// The first line is not the header.
    Header,
    /// The line has the wrong columns.
    Columns,
    /// A number doesn't parse.
    Number,
    /// An alignment is not a power of two, or a size not a multiple of it.
    Align,
    /// `<drops>` or `<needs drop>` is not one of its words.
    Drops,
    /// A field comes before any type.
    Orphan,
    /// A type's key, or a field's name in its type, comes twice.
    Duplicate,
    /// A field's bytes reach past its struct's, or are misaligned in it.
    Outside,
    /// Two fields' bytes overlap.
    Overlap,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read { path, source } => write!(
                f,
                "rawr: the floor's layout records at {} could not be read: {source}",
                path.display()
            ),
            Self::Digest { recorded, floor } => write!(
                f,
                "rawr: the layout records were recorded for floor {recorded}, and this runner's \
                 floor is {floor}, so they are refused"
            ),
            Self::Malformed { line, reason } => write!(
                f,
                "rawr: line {line} of the floor's layout records is not a record: {reason}"
            ),
        }
    }
}

impl std::error::Error for Refused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::Digest { .. } | Self::Malformed { .. } => None,
        }
    }
}

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Header => "it has no `rawr.layout/v1` header and digest",
            Self::Columns => "it has the wrong columns",
            Self::Number => "a size, alignment or offset is not a number",
            Self::Align => "an alignment is not a power of two that divides its size",
            Self::Drops => "a drop column is not one of its words",
            Self::Orphan => "a field comes before any type",
            Self::Duplicate => "a type or a field comes twice",
            Self::Outside => "a field lies outside its struct or is misaligned in it",
            Self::Overlap => "two fields overlap",
        })
    }
}

/// The records of `text`, when its header names the digest `floor`.
pub(super) fn parse(text: &str, floor: &str) -> Result<HashMap<Key, Record>, Refused> {
    let malformed = |line: usize, reason| Refused::Malformed { line, reason };
    let mut lines = text.lines().enumerate().map(|(at, line)| (at + 1, line));
    let header = lines.next().map_or("", |(_, line)| line);
    let Some((HEADER, recorded)) = header.split_once('\t') else {
        return Err(malformed(1, Malformed::Header));
    };
    if recorded != floor {
        return Err(Refused::Digest {
            recorded: recorded.into(),
            floor: floor.into(),
        });
    }
    let mut records = HashMap::new();
    let mut open: Option<(usize, Record)> = None;
    for (number, line) in lines {
        let columns = line.split('\t').collect::<Vec<_>>();
        match columns.as_slice() {
            ["type", key, family, name, size, align, drops] => {
                if let Some((at, record)) = open.take() {
                    close(&mut records, record).map_err(|reason| malformed(at, reason))?;
                }
                let record = Record {
                    key: Key::new(key),
                    family: family::Key::new(family),
                    name: (*name).into(),
                    drops: drops_of(drops).map_err(|reason| malformed(number, reason))?,
                    shape: shape_of(size, align, *drops != "none")
                        .map_err(|reason| malformed(number, reason))?,
                    fields: Vec::new(),
                };
                open = Some((number, record));
            }
            ["field", name, offset, size, align, needs_drop, family] => {
                let Some((_, record)) = open.as_mut() else {
                    return Err(malformed(number, Malformed::Orphan));
                };
                let slot = slot_of(record, [name, offset, size, align, needs_drop, family])
                    .map_err(|reason| malformed(number, reason))?;
                record.fields.push(slot);
            }
            _ => return Err(malformed(number, Malformed::Columns)),
        }
    }
    if let Some((at, record)) = open {
        close(&mut records, record).map_err(|reason| malformed(at, reason))?;
    }
    Ok(records)
}

/// The field a `field` line's columns give, in `record`.
fn slot_of(record: &Record, columns: [&&str; 6]) -> Result<Slot, Malformed> {
    let [name, offset, size, align, needs_drop, family] = columns;
    if record.field(name).is_some() {
        return Err(Malformed::Duplicate);
    }
    let needs_drop = match *needs_drop {
        "1" => true,
        "0" => false,
        _ => return Err(Malformed::Drops),
    };
    let shape = shape_of(size, align, needs_drop)?;
    let offset = number(offset)?;
    let fits = offset
        .checked_add(shape.size)
        .is_some_and(|end| end <= record.shape.size);
    if !fits || !offset.is_multiple_of(shape.align) || shape.align > record.shape.align {
        return Err(Malformed::Outside);
    }
    let owner = short(&record.name);
    Ok(Slot {
        name: (*name).into(),
        // A token keeps its label for the life of the process, as
        // `field!`'s literal is: one kept text for every equal label.
        label: crate::scope::lasting().text(&format!("{owner}.{name}")),
        offset,
        shape,
        family: family::Key::new(family),
    })
}

/// Admit a finished record, whose fields must not overlap.
fn close(records: &mut HashMap<Key, Record>, record: Record) -> Result<(), Malformed> {
    let mut spans = record
        .fields
        .iter()
        .filter(|slot| slot.shape.size > 0)
        .map(|slot| (slot.offset, slot.offset + slot.shape.size))
        .collect::<Vec<_>>();
    spans.sort_unstable();
    if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(Malformed::Overlap);
    }
    if records.contains_key(&record.key) {
        return Err(Malformed::Duplicate);
    }
    records.insert(record.key.clone(), record);
    Ok(())
}

fn drops_of(text: &str) -> Result<Drops, Malformed> {
    match text {
        "none" => Ok(Drops::None),
        "fields" => Ok(Drops::Fields),
        "own" => Ok(Drops::Own),
        _ => Err(Malformed::Drops),
    }
}

fn shape_of(size: &str, align: &str, needs_drop: bool) -> Result<Shape, Malformed> {
    let (size, align) = (number(size)?, number(align)?);
    if !align.is_power_of_two() || !size.is_multiple_of(align) {
        return Err(Malformed::Align);
    }
    Ok(Shape {
        size,
        align,
        needs_drop,
    })
}

fn number(text: &str) -> Result<usize, Malformed> {
    text.parse().map_err(|_| Malformed::Number)
}

/// A type's name without its path or arguments, as `Tag` of
/// `iced_core::widget::tree::Tag`.
fn short(name: &str) -> &str {
    let bare = name.split_once('<').map_or(name, |(bare, _)| bare);
    bare.rsplit_once("::").map_or(bare, |(_, last)| last)
}
