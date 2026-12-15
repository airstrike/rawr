//! A program whose resolution went past failures, assembled without the
//! units that failed and without each item that names what they declare
//! (D1189.1): it is lowered only to gather what it misses, so a pass whose
//! resolution misses still asks for its lowering's misses in the same
//! round. It never runs and nothing lowered from it is kept.

use std::collections::{BTreeMap, BTreeSet};

use super::assembly::{Parts, Passes};
use super::{item, Program, Script};
use rawr_runtime::{program, ImmutableString};

/// The program of a resolution that went past failures, without what
/// they reach. Only [`Partial::assemble`] makes one, and only
/// [`Partial::into_gathered`] gives its program, for a lowering that
/// gathers misses alone (`smart-constructor-newtype`).
pub struct Partial {
    program: Program,
}

impl Partial {
    /// `parts`, a resolution's that went past a failure in each source of
    /// `failed`, each with the module it is, without those sources' items
    /// and without each other item whose text names what they declare,
    /// till no item left names a dropped one's. Each source keeps its
    /// script and map, a failed unit's with no statements, and the
    /// statements outside a source's items are left out when they name a
    /// dropped item. `None` when a failure is the entry's or what is left
    /// doesn't assemble.
    pub fn assemble(
        mut parts: Parts,
        failed: &BTreeMap<program::source::Id, ImmutableString>,
        passes: Passes<'_>,
    ) -> Option<Self> {
        if failed.contains_key(&parts.entry) {
            return None;
        }
        let text = |source: program::source::Id| {
            parts
                .evidence
                .get(source.index())
                .map_or("", rawr_runtime::diagnostic::Source::text)
        };
        let mut dropped = BTreeSet::<ImmutableString>::new();
        for (source, module) in failed {
            dropped.insert(module.clone());
            dropped.extend(declared(text(*source)));
        }
        let mut items = std::mem::take(&mut parts.items)
            .into_iter()
            .filter(|shell| !failed.contains_key(&shell.source))
            .collect::<Vec<_>>();
        loop {
            let (kept, gone): (Vec<_>, Vec<_>) = items.into_iter().partition(|shell| {
                let written = shell_text(text(shell.source), shell);
                !names_any(written, &dropped)
                    && !bindings(shell)
                        .iter()
                        .any(|binding| names_any(&binding.qualified, &dropped))
            });
            items = kept;
            if gone.is_empty() {
                break;
            }
            for shell in &gone {
                dropped.extend(declared(shell_text(text(shell.source), shell)));
                dropped.extend(shell.key.as_ref().map(|key| key.name().into()));
                dropped.extend(
                    bindings(shell)
                        .iter()
                        .map(|binding| binding.name.text.clone()),
                );
            }
        }
        let defined = items
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Struct(item) => Some(item.definition),
                item::Kind::Enum(item) => Some(item.definition),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        parts.items = items;
        parts
            .declarations
            .retain(|declaration| defined.contains(&declaration.id()));
        parts
            .lexical
            .retain(|source, _| !failed.contains_key(source));
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        parts.natives.retain(|native| {
            !names_any(&native.key, &dropped) && !names_any(&native.path, &dropped)
        });
        let scripts = std::mem::take(&mut parts.scripts);
        parts.scripts = scripts
            .into_vec()
            .into_iter()
            .map(|script| {
                if names_any(&script.text, &dropped) {
                    Script {
                        text: ImmutableString::new(),
                        ..script
                    }
                } else {
                    script
                }
            })
            .collect();
        let passes = Passes {
            went_past: false,
            ..passes
        };
        Program::assemble(parts, passes)
            .ok()
            .map(|program| Self { program })
    }

    /// The program, for a lowering that only gathers what it misses
    /// (D1189.1): it never runs and nothing lowered from it is kept.
    pub fn into_gathered(self) -> Program {
        self.program
    }
}

/// The names of the bindings `shell` imports, when it is a `use`.
fn bindings(shell: &item::Shell) -> &[item::Binding] {
    match &shell.kind {
        item::Kind::Use(used) => &used.bindings,
        _ => &[],
    }
}

/// The text of `shell` in its source's `text`.
fn shell_text<'t>(text: &'t str, shell: &item::Shell) -> &'t str {
    let offset = |position: rawr_runtime::Position| {
        rawr_runtime::diagnostic::offset(
            text,
            position.line().unwrap_or(1),
            position.position().unwrap_or(1),
        )
    };
    let start = offset(shell.span.start());
    let end = offset(shell.span.end()).max(start);
    text.get(start..end).unwrap_or(text)
}

/// Whether `text` writes any of `names` as an identifier.
fn names_any(text: &str, names: &BTreeSet<ImmutableString>) -> bool {
    words(text).any(|word| names.contains(word))
}

/// The names `text` declares: each identifier after an item's keyword,
/// a method's among them, and each `macro_rules!` macro's.
fn declared(text: &str) -> impl Iterator<Item = ImmutableString> + '_ {
    let mut words = words(text).peekable();
    std::iter::from_fn(move || loop {
        let word = words.next()?;
        if matches!(
            word,
            "fn" | "struct"
                | "enum"
                | "trait"
                | "type"
                | "const"
                | "static"
                | "mod"
                | "union"
                | "macro_rules"
        ) && let Some(name) = words.next()
        {
            return Some(ImmutableString::from(name));
        }
    })
}

/// The identifiers `text` writes.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
}
