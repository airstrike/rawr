//! Parse cells: each source file's parse, kept on disk so another process
//! loading the same program reads it instead of parsing the file again.
//!
//! A cell is keyed by the file's path and holds the SHA-256 of the text it
//! was parsed from. A file whose text changed misses its cell and is parsed.
//! Every cell carries [`STAMP`]: the format, the crate version and a digest
//! of the parser's own sources. A cell written by another build of `rawr`
//! is never decoded. The file is parsed again and the miss is counted as
//! stale.
//!
//! Only a file whose items are all of it is kept: its script, the text left
//! outside the items, is empty. A file with top-level statements is parsed
//! by each process that loads it.
//!
//! A live session loads its program again on each save. Its cells also
//! remember each parse in memory (see [`Cells::remember`]), so a reload
//! parses only the files whose text changed and decodes nothing.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest as _, Sha256};

use rawr_runtime::features::Enabled;
use rawr_runtime::item::{self, type_ref};
use rawr_runtime::{parse, source, ImmutableString, Position, Span};

const MAGIC: &[u8; 4] = b"RPCL";

/// Bumped when the encoding below changes.
const FORMAT: u32 = 24;

/// What a cell must have been written by to be read: the format, the crate
/// version, a digest of the parser's sources (see `build.rs`), whether it
/// checks the syntax of what a `#[cfg]` leaves out (the `syntax` feature),
/// and the widths that change what a parse holds.
fn stamp() -> String {
    stamp_checking(cfg!(feature = "syntax"))
}

/// [`stamp`], of a build that checks what a `#[cfg]` leaves out or not.
fn stamp_checking(syntax: bool) -> String {
    format!(
        "{FORMAT}/{}/{}{}/{}.{}",
        env!("CARGO_PKG_VERSION"),
        env!("RAWR_PARSER_DIGEST"),
        if syntax { "+syntax" } else { "" },
        core::mem::size_of::<rawr_runtime::INT>(),
        core::mem::size_of::<rawr_runtime::FLOAT>(),
    )
}

/// Each source's latest parse by its place, with the digest of the text
/// it parsed. Each parse is shared, so a generation that holds the map
/// ([`Parses`]) holds no copy of one.
type Remembered = BTreeMap<Place, ([u8; 32], Arc<parse::Unit>)>;

/// Where a source is: its file, and its module of a package there.
/// Several sources can share a file. An inline module's source is its
/// file's, and so is each inline module of a crate whose modules run from
/// source. A parse is remembered by both, so each of them keeps its parse
/// from one load to the next. By the file alone, each evicted the others'
/// parses and parsed again on every load (#2698).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    file: PathBuf,
    package: ImmutableString,
    module: Box<[ImmutableString]>,
}

impl Place {
    /// The module `module` of `package` in `file`.
    pub(crate) fn new(file: &Path, package: &str, module: &[ImmutableString]) -> Self {
        Self {
            file: file.to_path_buf(),
            package: package.into(),
            module: module.into(),
        }
    }
}

/// The parses a compile of a program read and made, as a generation
/// compiled from them holds them: code a debugger evaluates in the
/// generation reads a source whose text it holds the parse of, parses any
/// other, and keeps nothing. A clone shares them.
#[derive(Clone, Debug)]
pub struct Parses(Arc<Remembered>);

/// The parse cells of one program, in one directory.
#[derive(Debug)]
pub struct Cells {
    directory: PathBuf,
    stamp: String,
    kept: RefCell<BTreeSet<PathBuf>>,
    parsed: Cell<usize>,
    stale: Cell<usize>,
    /// Each source's latest parse by path, when remembering. A
    /// generation's [`Parses`] shares the map; the next load that parses
    /// a source copies the map, not the parses.
    memory: Option<RefCell<Arc<Remembered>>>,
    /// Whether the cells are files in `directory`; cells only in memory
    /// read and write none.
    on_disk: bool,
}

/// What loading a program through [`Cells`] did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    /// Sources read from their cells.
    pub kept: usize,
    /// Sources parsed.
    pub parsed: usize,
    /// Of those parsed, sources whose cell another build of `rawr` wrote.
    pub stale: usize,
}

impl Parses {
    /// The unit parsed from exactly `text` at `place` with `features`
    /// enabled and the program's macros `inherited` in scope, when these
    /// parses hold it.
    pub(crate) fn get(
        &self,
        place: &Place,
        text: &str,
        features: &Enabled,
        inherited: &[ImmutableString],
    ) -> Option<parse::Unit> {
        let (held, unit) = self.0.get(place)?;
        (*held == inheriting(digest(text, features), inherited)).then(|| parse::Unit::clone(unit))
    }
}

impl Cells {
    /// The cells kept in `directory`. Nothing is read or created yet.
    #[must_use]
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            stamp: stamp(),
            kept: RefCell::default(),
            parsed: Cell::new(0),
            stale: Cell::new(0),
            memory: None,
            on_disk: true,
        }
    }

    /// Cells kept only in memory, for a process that compiles the same
    /// program again and again and keeps no files: a runner compiling each
    /// save (#1604). An unchanged source is read from memory.
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            on_disk: false,
            ..Self::new(PathBuf::new()).remember()
        }
    }

    /// Also keep each parse these cells see in memory, for a process that
    /// loads the same program again and again. A later load reads an
    /// unchanged source from memory: no parse and no decode.
    #[must_use]
    pub fn remember(mut self) -> Self {
        self.memory = Some(RefCell::default());
        self
    }

    /// The directory holding the cells.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// What the loads through these cells did so far.
    #[must_use]
    pub fn counts(&self) -> Counts {
        Counts {
            kept: self.kept.borrow().len(),
            parsed: self.parsed.get(),
            stale: self.stale.get(),
        }
    }

    /// Read the cell of each of `sources` ahead of the load that decodes
    /// it, on threads of their own, in order: the load then reads each
    /// from memory the system holds, not from the disk one file at a time.
    /// A source these cells remember is skipped. What is read ahead is only
    /// read, so a load that gets there first reads its cell itself.
    pub(crate) fn read_ahead(&self, sources: impl IntoIterator<Item = PathBuf>) {
        let cells = Arc::new(self.ahead(sources));
        if cells.is_empty() {
            return;
        }
        let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        for _ in 0..threads.min(cells.len()) {
            let (cells, next) = (Arc::clone(&cells), Arc::clone(&next));
            drop(
                std::thread::Builder::new()
                    .name("rawr-cells-ahead".into())
                    .spawn(move || {
                        while let Some(cell) =
                            cells.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                        {
                            drop(fs::read(cell));
                        }
                    }),
            );
        }
    }

    /// The cell files [`Cells::read_ahead`] reads for `sources`: each one's
    /// that these cells keep on disk and don't remember, once.
    fn ahead(&self, sources: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        if !self.on_disk {
            return Vec::new();
        }
        let remembered = self.memory.as_ref().map(|memory| {
            memory
                .borrow()
                .keys()
                .map(|place| place.file.clone())
                .collect::<BTreeSet<_>>()
        });
        let mut seen = BTreeSet::new();
        sources
            .into_iter()
            .filter(|source| {
                remembered
                    .as_ref()
                    .is_none_or(|remembered| !remembered.contains(source))
            })
            .filter(|source| seen.insert(source.clone()))
            .map(|source| self.path(&source))
            .collect()
    }

    /// Write a cell for each source of `graph` that was parsed rather than
    /// read from its cell. Returns how many were written.
    ///
    /// # Errors
    ///
    /// The directory or a cell cannot be written.
    pub fn save(&self, graph: &super::Graph) -> io::Result<usize> {
        if !self.on_disk {
            return Ok(0);
        }
        let kept = self.kept.borrow();
        let features = graph.entry_package().features();
        let mut written = 0;
        for (source, unit) in graph.parsed_units() {
            if kept.contains(source.path()) {
                continue;
            }
            let Some(bytes) = self.encode(source.text(), features, unit) else {
                continue;
            };
            if written == 0 {
                fs::create_dir_all(&self.directory)?;
            }
            let path = self.path(source.path());
            let partial = path.with_extension(format!("{}.partial", std::process::id()));
            fs::write(&partial, bytes)?;
            fs::rename(&partial, &path)?;
            written += 1;
        }
        Ok(written)
    }

    /// The unit parsed earlier from exactly `text` at `place` with
    /// `features` enabled, if a cell of this build holds it: in memory,
    /// or in its file's cell on disk, which holds one of its sources.
    pub(crate) fn get(
        &self,
        place: &Place,
        text: &str,
        features: &Enabled,
        inherited: &[ImmutableString],
    ) -> Option<parse::Unit> {
        let path = place.file.as_path();
        let text_digest = digest(text, features);
        if let Some(memory) = &self.memory
            && let Some((held, unit)) = memory.borrow().get(place)
            && *held == inheriting(text_digest, inherited)
        {
            self.kept.borrow_mut().insert(path.to_path_buf());
            return Some(parse::Unit::clone(unit));
        }
        // A file's cell holds its parse with no macro around it.
        if !self.on_disk || !inherited.is_empty() {
            return None;
        }
        let bytes = fs::read(self.path(path)).ok()?;
        let mut reader = Reader { bytes: &bytes };
        if reader.take(MAGIC.len())? != MAGIC || !self.reads(reader.text()?) {
            self.stale.set(self.stale.get() + 1);
            return None;
        }
        if reader.take(32)? != text_digest.as_slice() {
            return None;
        }
        let unit = decode(&mut reader, text)?;
        self.kept.borrow_mut().insert(path.to_path_buf());
        self.hold(place, text_digest, &unit);
        Some(unit)
    }

    /// Count one source parsed by a load through these cells, and remember
    /// its parse when these cells remember.
    pub(crate) fn parsed(
        &self,
        place: &Place,
        text: &str,
        features: &Enabled,
        inherited: &[ImmutableString],
        unit: &parse::Unit,
    ) {
        self.parsed.set(self.parsed.get() + 1);
        self.hold(place, inheriting(digest(text, features), inherited), unit);
    }

    /// Whether a cell stamped `stamp` holds a parse this build reads: one
    /// it wrote, or, when it doesn't check what a `#[cfg]` leaves out, one a
    /// build that checks it wrote, whose parse is the same. A project's
    /// runner reads the cells `rawr` wrote (#1638).
    fn reads(&self, stamp: &str) -> bool {
        stamp == self.stamp || (!cfg!(feature = "syntax") && stamp == stamp_checking(true))
    }

    fn hold(&self, place: &Place, text_digest: [u8; 32], unit: &parse::Unit) {
        if let Some(memory) = &self.memory {
            Arc::make_mut(&mut memory.borrow_mut())
                .insert(place.clone(), (text_digest, Arc::new(unit.clone())));
        }
    }

    /// The parses these cells remember, shared: what a generation compiled
    /// through them holds. `None` when they remember none.
    #[cfg(feature = "rust-import")]
    pub(crate) fn parses(&self) -> Option<Parses> {
        let memory = self.memory.as_ref()?;
        Some(Parses(Arc::clone(&memory.borrow())))
    }

    fn path(&self, source: &Path) -> PathBuf {
        let key = Sha256::digest(source.as_os_str().as_encoded_bytes());
        let mut name = String::with_capacity(40);
        for byte in &key[..16] {
            name.push_str(&format!("{byte:02x}"));
        }
        name.push_str(".cell");
        self.directory.join(name)
    }

    fn encode(&self, text: &str, features: &Enabled, unit: &parse::Unit) -> Option<Vec<u8>> {
        let (items, statements, script_source) = unit.parts();
        // A cell holds the file's own text. What a program macro's call
        // expands to is laid out after it. A crate macro's call is held as
        // the parse left it, and the graph expands it once the crate's
        // facade is known, as it does a fresh parse's.
        if statements.is_some() || !unit.expansions().is_empty() {
            return None;
        }
        let mut writer = Writer(Vec::with_capacity(text.len() * 2));
        writer.0.extend_from_slice(MAGIC);
        writer.text(&self.stamp);
        writer.0.extend_from_slice(&digest(text, features));
        writer.text(script_source);
        put_all(items, &mut writer);
        put_all(unit.imports(), &mut writer);
        put_all(unit.inner_attributes(), &mut writer);
        put_all(unit.macros(), &mut writer);
        put_all(unit.calls(), &mut writer);
        Some(writer.0)
    }
}

/// What a parse with the program's macros `inherited` in scope, the
/// text of each, was computed from: `digest`'s, with them (D1152.2). A
/// module whose parent defines macros before its `mod` item parses with
/// them, and a save that keeps them and its text keeps its parse.
fn inheriting(digest: [u8; 32], inherited: &[ImmutableString]) -> [u8; 32] {
    if inherited.is_empty() {
        return digest;
    }
    let mut inheriting = Sha256::new();
    inheriting.update(digest);
    for text in inherited {
        inheriting.update(text.len().to_le_bytes());
        inheriting.update(text.as_bytes());
    }
    inheriting.finalize().into()
}

/// What a parse was computed from: the text, and the features and target
/// options its `cfg(..)`s read.
fn digest(text: &str, features: &Enabled) -> [u8; 32] {
    let mut digest = Sha256::new();
    for line in features.lines() {
        digest.update(line.as_bytes());
        digest.update([0]);
    }
    digest.update([0xff]);
    digest.update(text.as_bytes());
    digest.finalize().into()
}

fn decode(reader: &mut Reader, text: &str) -> Option<parse::Unit> {
    let script_source = reader.text()?.to_owned();
    let items = Box::<[item::Parsed]>::get(reader)?;
    let imports = Box::<[item::Use]>::get(reader)?;
    let attributes = Box::<[item::Attribute]>::get(reader)?;
    let macros = Box::<[item::MacroRules]>::get(reader)?;
    let calls = Box::<[item::MacroCall]>::get(reader)?;
    reader.bytes.is_empty().then(|| {
        parse::Unit::new(source::Map::new(text), items, None, script_source)
            .with_scope(imports, attributes)
            .with_macros(macros)
            .with_calls(calls)
    })
}

/// The digest of `items` as a cell encodes them: each field of each item,
/// which a cell decodes back whole, so two lists digest the same when they
/// are equal and otherwise when they differ (#2736).
pub(crate) fn items_digest(items: &[item::Parsed]) -> [u8; 32] {
    let mut writer = Writer(Vec::new());
    put_all(items, &mut writer);
    Sha256::digest(&writer.0).into()
}

struct Writer(Vec<u8>);

impl Writer {
    fn byte(&mut self, byte: u8) {
        self.0.push(byte);
    }

    /// LEB128.
    fn number(&mut self, mut value: u64) {
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                self.0.push(byte);
                return;
            }
            self.0.push(byte | 0x80);
        }
    }

    fn text(&mut self, text: &str) {
        self.number(text.len() as u64);
        self.0.extend_from_slice(text.as_bytes());
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn number(&mut self) -> Option<u64> {
        let mut value = 0_u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    /// A length that cannot be more than the bytes left.
    fn count(&mut self) -> Option<usize> {
        let count = usize::try_from(self.number()?).ok()?;
        (count <= self.bytes.len()).then_some(count)
    }

    fn text(&mut self) -> Option<&'a str> {
        let length = self.count()?;
        std::str::from_utf8(self.take(length)?).ok()
    }
}

/// One encoded value of a parse.
trait Codec: Sized {
    fn put(&self, writer: &mut Writer);
    fn get(reader: &mut Reader) -> Option<Self>;
}

impl Codec for bool {
    fn put(&self, writer: &mut Writer) {
        writer.byte(u8::from(*self));
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        match reader.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl Codec for u32 {
    fn put(&self, writer: &mut Writer) {
        writer.number(u64::from(*self));
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Self::try_from(reader.number()?).ok()
    }
}

impl Codec for rawr_runtime::INT {
    fn put(&self, writer: &mut Writer) {
        writer.number(*self as u64);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(reader.number()? as Self)
    }
}

impl Codec for usize {
    fn put(&self, writer: &mut Writer) {
        writer.number(*self as u64);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Self::try_from(reader.number()?).ok()
    }
}

impl Codec for ImmutableString {
    fn put(&self, writer: &mut Writer) {
        writer.text(self);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        reader.text().map(Into::into)
    }
}

impl Codec for Position {
    fn put(&self, writer: &mut Writer) {
        writer.number(self.line().unwrap_or(0) as u64);
        writer.number(self.position().unwrap_or(0) as u64);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        let line = u32::try_from(reader.number()?).ok()?;
        let column = u32::try_from(reader.number()?).ok()?;
        Some(if line == 0 {
            Self::NONE
        } else {
            Self::new(line, column)
        })
    }
}

impl Codec for Span {
    fn put(&self, writer: &mut Writer) {
        self.start().put(writer);
        self.end().put(writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(Self::new(Position::get(reader)?, Position::get(reader)?))
    }
}

impl<T: Codec> Codec for Option<T> {
    fn put(&self, writer: &mut Writer) {
        match self {
            None => writer.byte(0),
            Some(value) => {
                writer.byte(1);
                value.put(writer);
            }
        }
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        match reader.byte()? {
            0 => Some(None),
            1 => T::get(reader).map(Some),
            _ => None,
        }
    }
}

impl<T: Codec> Codec for Box<T> {
    fn put(&self, writer: &mut Writer) {
        (**self).put(writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        T::get(reader).map(Self::new)
    }
}

impl<T: Codec> Codec for Vec<T> {
    fn put(&self, writer: &mut Writer) {
        put_all(self, writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        // Each value takes a byte at least, so `count` bounds the length.
        let count = reader.count()?;
        let mut values = Self::with_capacity(count);
        for _ in 0..count {
            values.push(T::get(reader)?);
        }
        Some(values)
    }
}

fn put_all<T: Codec>(values: &[T], writer: &mut Writer) {
    writer.number(values.len() as u64);
    for value in values {
        value.put(writer);
    }
}

impl<T: Codec> Codec for Box<[T]> {
    fn put(&self, writer: &mut Writer) {
        put_all(self, writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Vec::get(reader).map(Vec::into_boxed_slice)
    }
}

impl<A: Codec, B: Codec> Codec for (A, B) {
    fn put(&self, writer: &mut Writer) {
        self.0.put(writer);
        self.1.put(writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some((A::get(reader)?, B::get(reader)?))
    }
}

impl<A: Codec, B: Codec, C: Codec> Codec for (A, B, C) {
    fn put(&self, writer: &mut Writer) {
        self.0.put(writer);
        self.1.put(writer);
        self.2.put(writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some((A::get(reader)?, B::get(reader)?, C::get(reader)?))
    }
}

/// A struct encoded as its fields in order.
macro_rules! record {
    ($($type:path { $($field:ident),* $(,)? })*) => {$(
        impl Codec for $type {
            fn put(&self, writer: &mut Writer) {
                $(self.$field.put(writer);)*
            }
            fn get(reader: &mut Reader) -> Option<Self> {
                Some(Self { $($field: Codec::get(reader)?),* })
            }
        }
    )*};
}

record! {
    item::Name { text, span }
    item::Visibility { span, restriction }
    item::Header { attributes, visibility, span, scope }
    item::Attribute { path, arguments, span, text }
    item::Module { header, name, span, inline }
    item::MacroRules { header, name, span }
    item::MacroCall { path, name, group, span, scope, expression }
    item::Use { scope, header, tree, span }
    item::UseMember { name, alias }
    item::GenericParam { name, bounds, projections, default, lifted, constant, fixed }
    item::Struct { header, name, generics, where_bounds, lifetimes, fields, form, span }
    item::Field { name, ty, span, attributes, visibility }
    item::Enum { header, name, generics, where_bounds, lifetimes, variants, span }
    item::Variant {
        name, payload, fields, default, discriminant, span, attributes, field_attributes,
    }
    item::Impl { header, generics, lifetimes, trait_, owner, functions, associated, span }
    item::Trait {
        header, name, functions, provided, associated, associated_bounds, associated_projections,
        supertraits, generics, lifetimes, span,
    }
    item::Function {
        header, name, generics, lifetimes, receiver_lifetime, receiver, parameters, output,
        body_span, body_syntax, constant, static_item, thread_local, asynchronous, sized_self, span,
    }
    item::Lifetimes { params, bounds }
    item::TypeAlias { header, name, generics, lifetimes, target, span }
    item::Parameter { name, ty, span, pattern }
    type_ref::Path { segments, span, global }
    type_ref::Segment { name, arguments, span }
    type_ref::Lifetime { name, span }
}

impl Codec for item::Parsed {
    fn put(&self, writer: &mut Writer) {
        match self {
            Self::Module(item) => (writer.byte(0), item.put(writer)),
            Self::Use(item) => (writer.byte(1), item.put(writer)),
            Self::Struct(item) => (writer.byte(2), item.put(writer)),
            Self::Enum(item) => (writer.byte(3), item.put(writer)),
            Self::Impl(item) => (writer.byte(4), item.put(writer)),
            Self::Trait(item) => (writer.byte(5), item.put(writer)),
            Self::Function(item) => (writer.byte(6), item.put(writer)),
            Self::TypeAlias(item) => (writer.byte(8), item.put(writer)),
        };
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(match reader.byte()? {
            0 => Self::Module(Codec::get(reader)?),
            1 => Self::Use(Codec::get(reader)?),
            2 => Self::Struct(Codec::get(reader)?),
            3 => Self::Enum(Codec::get(reader)?),
            4 => Self::Impl(Codec::get(reader)?),
            5 => Self::Trait(Codec::get(reader)?),
            6 => Self::Function(Codec::get(reader)?),
            8 => Self::TypeAlias(Codec::get(reader)?),
            _ => return None,
        })
    }
}

impl Codec for item::UseTree {
    fn put(&self, writer: &mut Writer) {
        match self {
            Self::Path(path, alias) => {
                writer.byte(0);
                path.put(writer);
                alias.put(writer);
            }
            Self::Group {
                prefix,
                members,
                span,
            } => {
                writer.byte(1);
                prefix.put(writer);
                members.put(writer);
                span.put(writer);
            }
            Self::Glob { prefix, span } => {
                writer.byte(2);
                prefix.put(writer);
                span.put(writer);
            }
        }
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(match reader.byte()? {
            0 => Self::Path(Codec::get(reader)?, Codec::get(reader)?),
            1 => Self::Group {
                prefix: Codec::get(reader)?,
                members: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            2 => Self::Glob {
                prefix: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            _ => return None,
        })
    }
}

impl Codec for item::StructForm {
    fn put(&self, writer: &mut Writer) {
        writer.byte(match self {
            Self::Named => 0,
            Self::Tuple => 1,
            Self::Unit => 2,
        });
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        match reader.byte()? {
            0 => Some(Self::Named),
            1 => Some(Self::Tuple),
            2 => Some(Self::Unit),
            _ => None,
        }
    }
}

impl Codec for item::Receiver {
    fn put(&self, writer: &mut Writer) {
        writer.byte(match self {
            Self::Shared(_) => 0,
            Self::Mutable(_) => 1,
            Self::Owned(_) => 2,
            Self::OwnedMutable(_) => 3,
            Self::Boxed { mutable: false, .. } => 4,
            Self::Boxed { mutable: true, .. } => 5,
        });
        self.span().put(writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        let tag = reader.byte()?;
        let span = Span::get(reader)?;
        match tag {
            0 => Some(Self::Shared(span)),
            1 => Some(Self::Mutable(span)),
            2 => Some(Self::Owned(span)),
            3 => Some(Self::OwnedMutable(span)),
            4 | 5 => Some(Self::Boxed {
                span,
                mutable: tag == 5,
            }),
            _ => None,
        }
    }
}

impl Codec for item::ParameterPattern {
    fn put(&self, writer: &mut Writer) {
        match self {
            Self::Binding { name, mutable } => {
                writer.byte(0);
                name.put(writer);
                mutable.put(writer);
            }
            Self::Discard(span) => {
                writer.byte(1);
                span.put(writer);
            }
            Self::Tuple { members, span } => {
                writer.byte(2);
                members.put(writer);
                span.put(writer);
            }
            Self::Reference {
                mutable,
                pattern,
                span,
            } => {
                writer.byte(3);
                mutable.put(writer);
                pattern.put(writer);
                span.put(writer);
            }
            Self::TupleStruct {
                path,
                members,
                span,
            } => {
                writer.byte(4);
                path.put(writer);
                members.put(writer);
                span.put(writer);
            }
            Self::Struct {
                path,
                fields,
                rest,
                span,
            } => {
                writer.byte(5);
                path.put(writer);
                fields.len().put(writer);
                for (name, pattern) in fields {
                    name.put(writer);
                    pattern.put(writer);
                }
                rest.put(writer);
                span.put(writer);
            }
            Self::Literal { literal, span } => {
                writer.byte(6);
                match literal {
                    item::PatternLiteral::Integer { value, suffix } => {
                        writer.byte(0);
                        value.put(writer);
                        suffix.put(writer);
                    }
                    item::PatternLiteral::Char(value) => {
                        writer.byte(1);
                        u32::from(*value).put(writer);
                    }
                    item::PatternLiteral::Bool(value) => {
                        writer.byte(2);
                        value.put(writer);
                    }
                    item::PatternLiteral::Str(value) => {
                        writer.byte(3);
                        value.put(writer);
                    }
                }
                span.put(writer);
            }
            Self::Slice { members, span } => {
                writer.byte(7);
                members.put(writer);
                span.put(writer);
            }
            Self::Rest { binding, span } => {
                writer.byte(8);
                binding.put(writer);
                span.put(writer);
            }
        }
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(match reader.byte()? {
            0 => Self::Binding {
                name: Codec::get(reader)?,
                mutable: Codec::get(reader)?,
            },
            1 => Self::Discard(Codec::get(reader)?),
            2 => Self::Tuple {
                members: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            3 => Self::Reference {
                mutable: Codec::get(reader)?,
                pattern: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            4 => Self::TupleStruct {
                path: Codec::get(reader)?,
                members: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            5 => {
                let path = Codec::get(reader)?;
                let count: usize = Codec::get(reader)?;
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    fields.push((Codec::get(reader)?, Codec::get(reader)?));
                }
                Self::Struct {
                    path,
                    fields: fields.into_boxed_slice(),
                    rest: Codec::get(reader)?,
                    span: Codec::get(reader)?,
                }
            }
            6 => {
                let literal = match reader.byte()? {
                    0 => item::PatternLiteral::Integer {
                        value: Codec::get(reader)?,
                        suffix: Codec::get(reader)?,
                    },
                    1 => item::PatternLiteral::Char(char::from_u32(Codec::get(reader)?)?),
                    2 => item::PatternLiteral::Bool(Codec::get(reader)?),
                    3 => item::PatternLiteral::Str(Codec::get(reader)?),
                    _ => return None,
                };
                Self::Literal {
                    literal,
                    span: Codec::get(reader)?,
                }
            }
            7 => Self::Slice {
                members: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            8 => Self::Rest {
                binding: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            _ => return None,
        })
    }
}

impl Codec for item::BodySyntax {
    fn put(&self, writer: &mut Writer) {
        put_all(self.tokens(), writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Vec::get(reader).map(Self::new)
    }
}

impl Codec for item::BodyToken {
    fn put(&self, writer: &mut Writer) {
        use item::BodyTokenKind as Kind;
        let tag = match self.kind() {
            Kind::Identifier(name) => {
                writer.byte(0);
                name.put(writer);
                None
            }
            Kind::Integer(value) => {
                writer.byte(1);
                writer.0.extend_from_slice(&value.to_le_bytes());
                None
            }
            Kind::DoubleColon => Some(2),
            Kind::DoubleArrow => Some(3),
            Kind::Match => Some(4),
            Kind::LeftParen => Some(5),
            Kind::RightParen => Some(6),
            Kind::Unit => Some(7),
            Kind::Comma => Some(8),
            Kind::Dot => Some(9),
            Kind::LeftBrace => Some(10),
            Kind::RightBrace => Some(11),
            Kind::LeftBracket => Some(12),
            Kind::RightBracket => Some(13),
            Kind::Semicolon => Some(14),
            Kind::If => Some(15),
            Kind::OrOr => Some(16),
            Kind::Other => Some(17),
            Kind::Bang => Some(18),
            Kind::Star => Some(19),
            Kind::Ampersand => Some(20),
            Kind::AndAnd => Some(21),
            Kind::LessThan => Some(22),
            Kind::GreaterThan => Some(23),
            Kind::As => Some(24),
            Kind::SelfValue => Some(25),
            Kind::Mut => Some(26),
            Kind::StarStar => Some(27),
            Kind::Operator(operator) => {
                writer.byte(28);
                writer.byte(operator.index());
                None
            }
            Kind::Value(value) => {
                writer.byte(29);
                let (kind, payload) = match value {
                    item::constant::Value::Integer(value) => (0, *value),
                    item::constant::Value::Bool(value) => (1, i128::from(*value)),
                    item::constant::Value::Char(value) => (2, i128::from(u32::from(*value))),
                    item::constant::Value::Float(value) => (3, i128::from(value.to_bits())),
                };
                writer.byte(kind);
                writer.0.extend_from_slice(&payload.to_le_bytes());
                None
            }
        };
        if let Some(tag) = tag {
            writer.byte(tag);
        }
        self.span().put(writer);
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        use item::BodyTokenKind as Kind;
        let kind = match reader.byte()? {
            0 => Kind::Identifier(Codec::get(reader)?),
            1 => {
                let bytes = reader.take(core::mem::size_of::<rawr_runtime::INT>())?;
                Kind::Integer(rawr_runtime::INT::from_le_bytes(bytes.try_into().ok()?))
            }
            2 => Kind::DoubleColon,
            3 => Kind::DoubleArrow,
            4 => Kind::Match,
            5 => Kind::LeftParen,
            6 => Kind::RightParen,
            7 => Kind::Unit,
            8 => Kind::Comma,
            9 => Kind::Dot,
            10 => Kind::LeftBrace,
            11 => Kind::RightBrace,
            12 => Kind::LeftBracket,
            13 => Kind::RightBracket,
            14 => Kind::Semicolon,
            15 => Kind::If,
            16 => Kind::OrOr,
            17 => Kind::Other,
            18 => Kind::Bang,
            19 => Kind::Star,
            20 => Kind::Ampersand,
            21 => Kind::AndAnd,
            22 => Kind::LessThan,
            23 => Kind::GreaterThan,
            24 => Kind::As,
            25 => Kind::SelfValue,
            26 => Kind::Mut,
            27 => Kind::StarStar,
            28 => Kind::Operator(item::constant::Operator::from_index(reader.byte()?)?),
            29 => {
                let kind = reader.byte()?;
                let bytes = reader.take(core::mem::size_of::<i128>())?;
                let payload = i128::from_le_bytes(bytes.try_into().ok()?);
                Kind::Value(match kind {
                    0 => item::constant::Value::Integer(payload),
                    1 => item::constant::Value::Bool(payload != 0),
                    2 => item::constant::Value::Char(char::from_u32(u32::try_from(payload).ok()?)?),
                    3 => item::constant::Value::Float(
                        rawr_runtime::FLOAT::from_bits(u64::try_from(payload).ok()?).into(),
                    ),
                    _ => return None,
                })
            }
            _ => return None,
        };
        Some(Self::new(kind, Span::get(reader)?))
    }
}

impl Codec for type_ref::Type {
    fn put(&self, writer: &mut Writer) {
        match self {
            Self::Unit(span) => {
                writer.byte(0);
                span.put(writer);
            }
            Self::Tuple { members, span } => {
                writer.byte(1);
                members.put(writer);
                span.put(writer);
            }
            Self::Path(path) => {
                writer.byte(2);
                path.put(writer);
            }
            Self::Reference {
                mutable,
                lifetime,
                target,
                span,
            } => {
                writer.byte(3);
                mutable.put(writer);
                lifetime.put(writer);
                target.put(writer);
                span.put(writer);
            }
        }
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(match reader.byte()? {
            0 => Self::Unit(Codec::get(reader)?),
            1 => Self::Tuple {
                members: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            2 => Self::Path(Codec::get(reader)?),
            3 => Self::Reference {
                mutable: Codec::get(reader)?,
                lifetime: Codec::get(reader)?,
                target: Codec::get(reader)?,
                span: Codec::get(reader)?,
            },
            _ => return None,
        })
    }
}

impl Codec for type_ref::Argument {
    fn put(&self, writer: &mut Writer) {
        match self {
            Self::Type(ty) => {
                writer.byte(0);
                ty.put(writer);
            }
            Self::Lifetime(lifetime) => {
                writer.byte(1);
                lifetime.put(writer);
            }
        }
    }
    fn get(reader: &mut Reader) -> Option<Self> {
        Some(match reader.byte()? {
            0 => Self::Type(Codec::get(reader)?),
            1 => Self::Lifetime(Codec::get(reader)?),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Cells;

    /// A load reads ahead the cell of each source once, in its order, but
    /// none of a source its cells remember, and cells only in memory read
    /// none.
    #[test]
    fn a_load_reads_ahead_each_cell_it_does_not_remember() {
        let directory = std::env::temp_dir().join("rawr-cells-ahead");
        let cells = Cells::new(&directory).remember();
        let (a, b) = (directory.join("a.rs"), directory.join("b.rs"));
        let unit = rawr_runtime::Engine::new().parse_unit("fn a() {}").unwrap();
        cells.hold(&super::Place::new(&a, "p", &[]), [0; 32], &unit);
        let ahead = cells.ahead([b.clone(), a, b.clone()]);
        assert_eq!(ahead, [cells.path(&b)]);
        assert!(Cells::in_memory().ahead([b]).is_empty());
    }

    #[test]
    fn lexical_imports_and_inner_attributes_survive_parse_cells() {
        let text = "#![allow(dead_code)] fn left() { use dep::Trait; { use dep::Trait; } } fn right() { use dep::Trait; }";
        let unit = rawr_runtime::Engine::new().parse_unit(text).unwrap();
        let cells = Cells::new(std::env::temp_dir().join("rawr-lexical-cell-codec"));
        let features = super::Enabled::default();
        let encoded = cells.encode(text, &features, &unit).unwrap();
        let mut reader = super::Reader { bytes: &encoded };
        assert_eq!(reader.take(super::MAGIC.len()).unwrap(), super::MAGIC);
        assert_eq!(reader.text().unwrap(), cells.stamp);
        assert_eq!(reader.take(32).unwrap(), super::digest(text, &features));
        let kept = super::decode(&mut reader, text).unwrap();
        assert_eq!(unit.items(), kept.items());
        assert_eq!(unit.imports(), kept.imports());
        assert_eq!(unit.inner_attributes(), kept.inner_attributes());
        assert_eq!(kept.imports().len(), 3);
        assert_ne!(kept.imports()[0].scope, kept.imports()[1].scope);
        assert_ne!(kept.imports()[0].scope, kept.imports()[2].scope);
    }

    #[test]
    fn a_program_loaded_through_its_cells_is_the_parsed_program() {
        let root = std::env::temp_dir().join(format!("rawr-parse-cells-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        // Upstream iced's counter, which parses without iced.
        let main = "use iced::Center;
use iced::widget::{Widget, button, column, text};

#[derive(Default)]
struct Counter {
    value: i64,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Increment,
    Decrement,
}

impl Counter {
    fn update(&mut self, message: Message) {
        match message {
            Message::Increment => self.value += 1,
            Message::Decrement => self.value -= 1,
        }
    }

    fn view(&self) -> impl Widget<Message> {
        column![
            button(\"Increment\").on_press(Message::Increment),
            text(self.value).size(50),
            button(\"Decrement\").on_press(Message::Decrement),
        ]
        .padding(20)
        .align_x(Center)
    }
}

pub fn main() -> iced::Result {
    iced::run(Counter::update, Counter::view)
}
";
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"cells\"\n").unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            format!("// rawr\nmod view;\n{main}"),
        )
        .unwrap();
        std::fs::write(
            root.join("src/view.rs"),
            "// rawr\n#[preview(name = \"Wide\", size = (400, 200))]\npub fn wide(n: &(i64, Option<String>)) -> i64 { let x = 3; 0 }\n",
        )
        .unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let engine = rawr_runtime::Engine::new();
        let mut load =
            |cells: &Cells| crate::Graph::load_with_cells(&engine, &target, cells, &mut answers);

        let first = Cells::new(root.join("cells"));
        let parsed = load(&first).unwrap();
        assert_eq!(first.counts().parsed, 2);
        assert_eq!(first.save(&parsed).unwrap(), 2);

        let second = Cells::new(root.join("cells"));
        let kept = load(&second).unwrap();
        assert_eq!(
            second.counts(),
            super::Counts {
                kept: 2,
                parsed: 0,
                stale: 0
            }
        );
        for ((left, a), (right, b)) in parsed.parsed_units().zip(kept.parsed_units()) {
            assert_eq!(left.path(), right.path());
            assert_eq!(a.items(), b.items());
            assert_eq!(a.calls(), b.calls());
            assert_eq!(a.parts().2, b.parts().2);
            assert_eq!(format!("{:?}", a.parts().1), format!("{:?}", b.parts().1));
        }
        // A program loaded from its cells compiles as the parsed one does.
        std::fs::write(
            root.join("cart.rs"),
            include_str!("../../examples/scripts/cart.rs"),
        )
        .unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let cart =
            rawr_resolve::project::Target::discover(root.join("cart.rs"), &mut answers).unwrap();
        let cells = Cells::new(root.join("cart"));
        let parsed = crate::Graph::load_with_cells(&engine, &cart, &cells, &mut answers).unwrap();
        cells.save(&parsed).unwrap();
        let cells = Cells::new(root.join("cart"));
        let kept = crate::Graph::load_with_cells(&engine, &cart, &cells, &mut answers).unwrap();
        assert_eq!(cells.counts().parsed, 0);
        crate::Compiler::new(&engine).compile_package(kept).unwrap();

        // An edit misses its cell; a cell of another build is stale.
        std::fs::write(
            root.join("src/view.rs"),
            "// rawr\npub fn wide() -> i64 { 1 }\n",
        )
        .unwrap();
        let mut other = Cells::new(root.join("cells"));
        other.stamp.push_str("/other");
        load(&other).unwrap();
        assert_eq!(
            other.counts(),
            super::Counts {
                kept: 0,
                parsed: 2,
                stale: 2
            }
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
