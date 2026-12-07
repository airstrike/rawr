//! The program's own `macro_rules!` macros and where Rust's textual scope
//! makes each one visible: after its definition in its module and in the
//! modules declared after it there, and, through `#[macro_use]` on a
//! module, after that module in its parent. A `#[macro_export]` macro is
//! also in the crate root's path scope, so the root's code calls it from
//! anywhere.

use std::collections::BTreeMap;

use crate::diagnostic::source::Expansion;
use crate::program::source;
use crate::{item, ImmutableString, Position, Span};

/// rustc's default recursion limit, which bounds how deeply macro calls
/// nest.
const RECURSION_LIMIT: usize = 128;

/// The program's macros.
#[derive(Clone, Debug)]
pub struct Table {
    definitions: Box<[Definition]>,
    /// Each module source's parent, with the span of the `mod` item that
    /// declares it there.
    parents: BTreeMap<source::Id, (source::Id, Span)>,
    limit: usize,
    /// The expansions each source lays out past its file's lines
    /// (`parser::item_macro`).
    expansions: BTreeMap<source::Id, Box<[Expansion]>>,
}

/// One `macro_rules!` definition.
#[derive(Clone, Debug)]
pub struct Definition {
    source: source::Id,
    name: ImmutableString,
    /// Where its name is written.
    name_span: Span,
    span: Span,
    exported: bool,
    /// Where it is in scope: each source from its position on, with the
    /// modules that source declares after the position. The first is its
    /// own module; each next is the parent a `#[macro_use]` module lets it
    /// into.
    frames: Box<[(source::Id, Position)]>,
}

/// What a call of a name finds.
pub enum Lookup<'a> {
    /// The definition in scope, the latest when several are.
    Found(&'a Definition),
    /// None in scope: one of the name is defined later in the same module,
    /// its name at that span.
    Later(Span),
    /// None in scope, though the program defines one of the name elsewhere.
    Elsewhere,
    /// The program defines none of the name.
    Missing,
}

/// One source's part in building the table.
pub struct Module<'a> {
    pub(crate) source: source::Id,
    /// The crate it is a module of.
    pub(crate) package: &'a str,
    /// Its path below the crate root.
    pub(crate) path: &'a [ImmutableString],
    pub(crate) items: &'a [item::Parsed],
    pub(crate) macros: &'a [item::MacroRules],
    pub(crate) inner_attributes: &'a [item::Attribute],
    /// The expansions it lays out past its file's lines.
    pub(crate) expansions: &'a [Expansion],
}

impl<'a> Module<'a> {
    /// One module whose macros expand: its items, macros and attributes.
    pub fn new(
        source: source::Id,
        package: &'a str,
        path: &'a [ImmutableString],
        items: &'a [item::Parsed],
        macros: &'a [item::MacroRules],
        inner_attributes: &'a [item::Attribute],
        expansions: &'a [Expansion],
    ) -> Self {
        Self {
            source,
            package,
            path,
            items,
            macros,
            inner_attributes,
            expansions,
        }
    }
}

/// `at`, then, while it is on the lines of one of `expansions`, the call
/// that expansion is of, where it is written: a name the program reads in
/// an expansion is in the scope of each, as rustc resolves an item's name
/// in an expansion where its call is. The last is on the file's own lines.
pub fn sites(expansions: &[Expansion], at: Span) -> impl Iterator<Item = Span> + '_ {
    std::iter::successors(Some(at), move |at| {
        let line = at.start().line()?;
        expansions
            .iter()
            .find(|expansion| (expansion.lines.0..=expansion.lines.1).contains(&line))
            .map(|expansion| expansion.site)
    })
}

impl Table {
    /// The table of the crates whose modules are `modules`, one source
    /// each, the entry crate's root first.
    pub fn new<'a>(modules: impl IntoIterator<Item = Module<'a>>) -> Self {
        let modules = modules.into_iter().collect::<Vec<_>>();
        let by_path = modules
            .iter()
            .map(|module| ((module.package, module.path), module))
            .collect::<BTreeMap<_, _>>();
        // Each module's parent, with its `mod` item there.
        let mut declarations = BTreeMap::new();
        for module in &modules {
            let Some((name, parent)) = module.path.split_last() else {
                continue;
            };
            let Some(parent) = by_path.get(&(module.package, parent)) else {
                continue;
            };
            let declared = parent.items.iter().find_map(|item| match item {
                item::Parsed::Module(declared) if declared.name.text == *name => Some(declared),
                _ => None,
            });
            if let Some(declared) = declared {
                declarations.insert(module.source, (parent.source, declared));
            }
        }
        let definitions = modules
            .iter()
            .flat_map(|module| {
                module.macros.iter().map(|definition| {
                    let mut frames = vec![(module.source, definition.span.end())];
                    let mut current = module.source;
                    while let Some((parent, declared)) = declarations.get(&current)
                        && declared
                            .header
                            .attributes
                            .iter()
                            .any(|attribute| is(attribute, "macro_use"))
                    {
                        frames.push((*parent, declared.span.end()));
                        current = *parent;
                    }
                    Definition {
                        source: module.source,
                        name: definition.name.text.clone(),
                        name_span: definition.name.span,
                        span: definition.span,
                        exported: definition
                            .header
                            .attributes
                            .iter()
                            .any(|attribute| is(attribute, "macro_export")),
                        frames: frames.into_boxed_slice(),
                    }
                })
            })
            .collect();
        let limit = modules
            .first()
            .filter(|module| module.path.is_empty())
            .and_then(|module| {
                module
                    .inner_attributes
                    .iter()
                    .find_map(|attribute| recursion_limit(&attribute.text))
            })
            .unwrap_or(RECURSION_LIMIT);
        Self {
            definitions,
            parents: declarations
                .into_iter()
                .map(|(child, (parent, declared))| (child, (parent, declared.span)))
                .collect(),
            limit,
            expansions: modules
                .iter()
                .filter(|module| !module.expansions.is_empty())
                .map(|module| (module.source, module.expansions.into()))
                .collect(),
        }
    }

    /// Each expansion `source` lays out past its file's lines.
    pub fn expansions(&self, source: source::Id) -> &[Expansion] {
        self.expansions.get(&source).map_or(&[], AsRef::as_ref)
    }

    /// `at` in `source`, then each place of a call whose expansion it is
    /// on the lines of ([`sites`]).
    pub fn sites(&self, source: source::Id, at: Position) -> impl Iterator<Item = Position> {
        sites(self.expansions(source), Span::new(at, at)).map(|site| site.start())
    }

    /// Where a location macro's call at `at` in `source` is, as rustc reads
    /// `line!()` and `column!()`: a call laid out in an expansion is where
    /// the token that starts it came from, and one an expansion's own
    /// tokens make is at the outermost call the file writes.
    pub fn written(&self, source: source::Id, at: Position) -> Position {
        let expansions = self.expansions(source);
        let mut at = at;
        // Each step reads a token from an expansion laid out before.
        for _ in 0..expansions.len() {
            let Some(origin) = expansions.iter().find_map(|expansion| {
                expansion
                    .locations
                    .iter()
                    .find(|(laid, _)| *laid == at)
                    .map(|(_, origin)| *origin)
            }) else {
                break;
            };
            at = origin;
        }
        self.sites(source, at).last().unwrap_or(at)
    }

    /// Every definition.
    pub fn definitions(&self) -> impl Iterator<Item = &Definition> {
        self.definitions.iter()
    }

    /// How deeply macro calls may nest: rustc's limit, or the crate's
    /// `#![recursion_limit = ".."]`.
    pub const fn limit(&self) -> usize {
        self.limit
    }

    /// The macro `name` names at `at` in `source`: in an expansion, where
    /// its call is written.
    pub fn lookup(&self, name: &str, source: source::Id, at: Position) -> Lookup<'_> {
        let at = self.sites(source, at).last().unwrap_or(at);
        let mut best: Option<(&Definition, (usize, Position))> = None;
        let mut later = None;
        let mut elsewhere = false;
        for definition in self
            .definitions
            .iter()
            .filter(|definition| definition.name == name)
        {
            let Some(rank) = self.visible(definition, source, at) else {
                if definition.source == source && definition.span.start() > at {
                    later = later.or(Some(definition.name_span));
                }
                elsewhere = true;
                continue;
            };
            // The nearer module wins, then the later definition there.
            if best
                .is_none_or(|(_, (hops, from))| rank.0 < hops || (rank.0 == hops && rank.1 >= from))
            {
                best = Some((definition, rank));
            }
        }
        match (best, later) {
            (Some((definition, _)), _) => Lookup::Found(definition),
            (None, Some(span)) => Lookup::Later(span),
            (None, None) if elsewhere => Lookup::Elsewhere,
            (None, None) => Lookup::Missing,
        }
    }

    /// The `#[macro_export]` macro `name` of the crate `source` is in, which
    /// its crate's path names from anywhere in it (`crate::name!`), as an
    /// item of its root: the later definition when there are several.
    pub fn exported(&self, name: &str, source: source::Id) -> Option<&Definition> {
        let root = self.root_of(source);
        self.definitions.iter().rfind(|definition| {
            definition.exported
                && definition.name == name
                && self.root_of(definition.source) == root
        })
    }

    /// Whether `definition` is in scope at `at` in `source`: how many
    /// modules up from `source` the frame it is in scope through is, and
    /// where in that frame's source it is.
    fn visible(
        &self,
        definition: &Definition,
        source: source::Id,
        at: Position,
    ) -> Option<(usize, Position)> {
        for &(frame, from) in &definition.frames {
            let mut current = source;
            let mut position = at;
            let mut hops = 0;
            loop {
                if current == frame {
                    if position >= from {
                        return Some((hops, from));
                    }
                    break;
                }
                let Some((parent, declared)) = self.parents.get(&current) else {
                    break;
                };
                current = *parent;
                position = declared.start();
                hops += 1;
            }
        }
        // A `#[macro_export]` macro is an item of its crate's root.
        let root = self.root_of(definition.source);
        (definition.exported && source == root).then_some((usize::MAX, Position::NONE))
    }

    /// Write what a lookup from `source` reads of the table (`lookup`):
    /// the limit, and the modules it walks up through, `source` and each
    /// ancestor, by `name`, never their places in the program, with which
    /// of the definitions in scope in each ancestor are in scope where its
    /// child is declared. Each definition is written on its own
    /// (`write_definition`), as a declaration a source reaches by its
    /// name, so a declaration a save adds before a definition, or a module
    /// a save opens elsewhere, writes nothing new here (#1730, D1167.3).
    #[cfg(feature = "rust-import")]
    pub fn write_lookup<'n>(
        &self,
        source: source::Id,
        name: impl Fn(source::Id) -> &'n str,
        out: &mut impl std::fmt::Write,
    ) -> std::fmt::Result {
        write!(out, "{}|{}", self.limit, name(source))?;
        let mut current = source;
        while let Some((parent, declared)) = self.parents.get(&current) {
            // Which of the definitions in scope in the parent from where
            // they start are in scope where the module is declared, by
            // where each starts, never where the `mod` item is.
            let mut from = self
                .definitions
                .iter()
                .flat_map(|definition| &definition.frames)
                .filter(|(frame, _)| frame == parent)
                .map(|(_, from)| *from)
                .collect::<Vec<_>>();
            from.sort_unstable();
            write!(out, "<{}:", name(*parent))?;
            for from in from {
                out.write_char(if declared.start() >= from { '1' } else { '0' })?;
            }
            current = *parent;
        }
        Ok(())
    }

    /// Write what a lookup of `definition`'s name reads of it: its source,
    /// its name, where it is written, whether it is exported, its crate's
    /// root, and, for each frame, the frame's source and, in place of
    /// where the frame starts, which of the modules that source declares
    /// come after it, each source by `name`. A declaration a save adds
    /// before a definition or a `mod` item moves them, and changes no
    /// lookup, nor what this writes when the definition's positions are
    /// written by its own places (#1726, #1730), and a module opened
    /// elsewhere moves no source's name (D1167.4).
    #[cfg(feature = "rust-import")]
    pub fn write_definition<'n>(
        &self,
        definition: &Definition,
        name: impl Fn(source::Id) -> &'n str,
        out: &mut impl std::fmt::Write,
    ) -> std::fmt::Result {
        write!(
            out,
            "{}|{}|{:?}|{:?}|{}|{}|",
            name(definition.source),
            definition.name,
            definition.name_span,
            definition.span,
            definition.exported,
            name(self.root_of(definition.source)),
        )?;
        for (frame, from) in &definition.frames {
            write!(out, "{}:", name(*frame))?;
            // By where each is declared, never by its child's place.
            let mut declared = self
                .parents
                .values()
                .filter(|(parent, _)| parent == frame)
                .map(|(_, declared)| declared.start())
                .collect::<Vec<_>>();
            declared.sort_unstable();
            for declared in declared {
                out.write_char(if declared >= *from { '1' } else { '0' })?;
            }
            out.write_char('|')?;
        }
        Ok(())
    }

    /// The root source of the crate `source` is a module of.
    fn root_of(&self, mut source: source::Id) -> source::Id {
        while let Some((parent, _)) = self.parents.get(&source) {
            source = *parent;
        }
        source
    }
}

impl Definition {
    /// The name a call writes.
    #[cfg(feature = "rust-import")]
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// The definition, from `macro_rules` to its end.
    pub const fn span(&self) -> Span {
        self.span
    }

    /// The source that defines it.
    pub const fn source(&self) -> source::Id {
        self.source
    }
}

/// Whether `attribute` is `#[name]`.
fn is(attribute: &item::Attribute, name: &str) -> bool {
    matches!(&*attribute.path.segments, [segment] if segment.name.text == name)
}

/// The limit `recursion_limit = "256"` sets.
fn recursion_limit(text: &str) -> Option<usize> {
    let text = text.trim_start_matches(['!', '[']).trim_start();
    let value = text.strip_prefix("recursion_limit")?.trim_start();
    let value = value.strip_prefix('=')?.trim();
    value.strip_prefix('"')?.strip_suffix('"')?.parse().ok()
}
