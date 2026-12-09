//! The runner's dependencies a member names (#2650). A member's manifest
//! keeps each of the runner's dependencies its sources name and leaves out
//! the rest (`without`), so a crate of adapters waits on the crates it
//! names and no others, and a dependency's rebuild reaches the members
//! that name it alone. Each rewrite of the runner's manifest and lock keeps
//! the packages a member leaves out out of its own
//! (`workspace::member::rebase`, `workspace::member::fill_lock`).
//!
//! Code names a dependency by its crate name: its key, when it renames its
//! package (`{ package = .. }`), else its package's library name, which is
//! the key unless the package's manifest names its library otherwise
//! (`md-5`'s is `md5`). A root the program reaches that no key spells is
//! such a library ([`Names::unspelled`]), and a member that names one keeps
//! every dependency that doesn't rename its package.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use toml_edit::{DocumentMut, Item, TableLike};

/// The dependency tables of a manifest, as a member takes them from the
/// runner's (`workspace::member::rebase`).
const DEPENDENCIES: [&str; 3] = ["dependencies", "build-dependencies", "dev-dependencies"];

/// The keys of rawr's own crates, which a member always keeps.
const RAWR: [&str; 3] = [
    rawr_import::cargo::config::INTERNAL_ALIAS,
    rawr_import::cargo::config::RUNTIME_ALIAS,
    rawr_import::cargo::config::PACKAGE_ALIAS,
];

/// The crates a sysroot holds, which no manifest names.
const SYSROOT: [&str; 5] = ["std", "core", "alloc", "proc_macro", "test"];

/// The identifiers one crate's sources hold: every name a path, a `use` or
/// an `extern crate` can give a crate.
#[derive(Default)]
pub(super) struct Names {
    names: HashSet<Box<str>>,
}

/// Whether a member's sources name a root that no dependency's key spells,
/// whose library name is then unknown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Libraries {
    /// Each root the member names is spelled by a key.
    Spelled,
    /// A root it names is some unrenamed dependency's library.
    Unspelled,
}

impl Names {
    /// The identifiers of `sources`, Rust text each. A raw identifier
    /// (`r#type`) counts as its name.
    pub(super) fn of<'source>(sources: impl IntoIterator<Item = &'source [u8]>) -> Self {
        let mut names = Self::default();
        names.extend(sources);
        names
    }

    /// These names and the identifiers of `sources`, outside their
    /// comments and literals, which name no crate a build needs.
    pub(super) fn extend<'source>(&mut self, sources: impl IntoIterator<Item = &'source [u8]>) {
        for source in sources {
            for word in Code::new(source) {
                self.insert(word);
            }
        }
    }

    /// These names and `name`.
    pub(super) fn insert(&mut self, name: &str) {
        if !self.names.contains(name) {
            self.names.insert(name.into());
        }
    }

    pub(super) fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// The packages of the runner's manifest `runner` none of whose
    /// dependencies these names name, in any table of its own or of a
    /// target. A member's own dependencies on members are never left out.
    /// `roots` are the roots the program's facades reach.
    pub(super) fn unnamed(
        &self,
        runner: &DocumentMut,
        roots: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let tables = tables(runner);
        let spelled = tables
            .iter()
            .flat_map(|table| table.iter())
            .map(|(key, _)| key.replace('-', "_"))
            .collect::<BTreeSet<_>>();
        let libraries = if roots.iter().any(|root| {
            !spelled.contains(root) && !SYSROOT.contains(&root.as_str()) && self.contains(root)
        }) {
            Libraries::Unspelled
        } else {
            Libraries::Spelled
        };
        // Whether some dependency on each package is named.
        let mut packages = BTreeMap::<String, bool>::new();
        for table in &tables {
            for (key, item) in table.iter() {
                // rawr's own crates, which the base names, cost a member
                // no wait.
                if names_member(item) || RAWR.contains(&key) {
                    continue;
                }
                let renamed = item
                    .as_table_like()
                    .and_then(|dependency| dependency.get("package"))
                    .and_then(Item::as_str);
                let named = match renamed {
                    Some(_) => self.contains(&key.replace('-', "_")),
                    None => {
                        libraries == Libraries::Unspelled || self.contains(&key.replace('-', "_"))
                    }
                };
                *packages
                    .entry(renamed.unwrap_or(key).to_owned())
                    .or_default() |= named;
            }
        }
        packages
            .into_iter()
            .filter_map(|(package, named)| (!named).then_some(package))
            .collect()
    }
}

/// The identifiers of one Rust source, in order, outside its comments and
/// its string, byte and character literals. A raw identifier (`r#type`)
/// gives its name.
struct Code<'source> {
    bytes: &'source [u8],
    at: usize,
}

impl<'source> Code<'source> {
    fn new(bytes: &'source [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn peek(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.at + offset).copied()
    }

    /// Past a quoted literal whose opening quote is at `self.at`, with
    /// backslash escapes.
    fn skip_quoted(&mut self) {
        self.at += 1;
        while let Some(byte) = self.peek(0) {
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'"' => return,
                _ => {}
            }
        }
    }

    /// Past a raw string whose `#`s or opening quote are at `self.at`, when
    /// they open one, as `r#"..."#` does.
    fn skip_raw(&mut self) -> bool {
        let hashes = self.bytes[self.at..]
            .iter()
            .take_while(|&&byte| byte == b'#')
            .count();
        if self.peek(hashes) != Some(b'"') {
            return false;
        }
        self.at += hashes + 1;
        while let Some(byte) = self.peek(0) {
            self.at += 1;
            if byte == b'"'
                && self.bytes[self.at..]
                    .iter()
                    .take(hashes)
                    .filter(|&&byte| byte == b'#')
                    .count()
                    == hashes
            {
                self.at += hashes;
                return true;
            }
        }
        true
    }

    /// Past a character literal at `self.at`, or past the quote of a
    /// lifetime, which is no literal.
    fn skip_character(&mut self) {
        if self.peek(1) == Some(b'\\') {
            self.at += 2;
            while self.peek(0).is_some_and(|byte| byte != b'\'') {
                self.at += 1;
            }
            self.at += 1;
            return;
        }
        let width = self.peek(1).map_or(1, |first| match first.leading_ones() {
            0 => 1,
            ones => ones as usize,
        });
        if self.peek(1 + width) == Some(b'\'') {
            self.at += width + 2;
        } else {
            self.at += 1;
        }
    }
}

impl<'source> Iterator for Code<'source> {
    type Item = &'source str;

    fn next(&mut self) -> Option<&'source str> {
        let ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        while let Some(byte) = self.peek(0) {
            match byte {
                b'/' if self.peek(1) == Some(b'/') => {
                    while self.peek(0).is_some_and(|byte| byte != b'\n') {
                        self.at += 1;
                    }
                }
                b'/' if self.peek(1) == Some(b'*') => {
                    let mut depth = 0_usize;
                    while let Some(byte) = self.peek(0) {
                        match (byte, self.peek(1)) {
                            (b'/', Some(b'*')) => {
                                depth += 1;
                                self.at += 2;
                            }
                            (b'*', Some(b'/')) => {
                                depth -= 1;
                                self.at += 2;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => self.at += 1,
                        }
                    }
                }
                b'"' => self.skip_quoted(),
                b'\'' => self.skip_character(),
                byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                    let start = self.at;
                    while self.peek(0).is_some_and(ident) {
                        self.at += 1;
                    }
                    let word = &self.bytes[start..self.at];
                    if matches!(word, b"r" | b"br" | b"cr") && self.skip_raw() {
                        continue;
                    }
                    if word == b"r" && self.peek(0) == Some(b'#') && self.peek(1).is_some_and(ident)
                    {
                        self.at += 1;
                        continue;
                    }
                    return std::str::from_utf8(word).ok();
                }
                byte if ident(byte) => {
                    while self.peek(0).is_some_and(ident) {
                        self.at += 1;
                    }
                }
                _ => self.at += 1,
            }
        }
        None
    }
}

/// Every dependency table of `runner`: its own, then each target's.
fn tables(runner: &DocumentMut) -> Vec<&dyn TableLike> {
    let own = DEPENDENCIES
        .iter()
        .filter_map(|kind| runner.get(kind).and_then(Item::as_table_like));
    let targets = runner
        .get("target")
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|targets| targets.iter())
        .filter_map(|(_, tables)| tables.as_table_like())
        .flat_map(|tables| {
            DEPENDENCIES
                .iter()
                .filter_map(|kind| tables.get(kind).and_then(Item::as_table_like))
        });
    own.chain(targets).collect()
}

/// Whether a dependency names one of the runner's members, which a
/// member keeps as its own (`workspace::member::rebase`).
fn names_member(item: &Item) -> bool {
    item.as_table_like()
        .and_then(|table| table.get("package"))
        .and_then(Item::as_str)
        .is_some_and(|package| package.starts_with(rawr_import::runner::workspace::member::RUNNER))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use toml_edit::DocumentMut;

    use super::Names;
    use crate::member::Member;

    const RUNNER: &str = "[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\n__rawr_source_slotmap = { package = \"slotmap\", version = \"=1.1.1\" }\n__rawr_source_iced_widget = { package = \"iced_widget\", version = \"=0.14.0\" }\n__rawr_crate_hashbrown__0_16_1_0123 = { package = \"hashbrown\", version = \"=0.16.1\" }\n__rawr_source_hashbrown = { package = \"hashbrown\", version = \"=0.17.1\" }\niced = \"0.14\"\nmd-5 = \"0.10\"\nrawr_generated_runner_base = { package = \"rawr-generated-runner-base\", path = \"rawr-crates/base\" }\n\n[target.'cfg(unix)'.dependencies]\n__rawr_source_libc = { package = \"libc\", version = \"0.2\" }\n";

    /// A member's manifest names the runner's dependencies its sources
    /// name, a package of two versions while it names either, and its
    /// own dependency on the base; it leaves out the rest, in every table.
    #[test]
    fn a_members_manifest_names_only_what_its_sources_name() {
        let runner = RUNNER.parse::<DocumentMut>().unwrap();
        let sources = [
            "use ::__rawr_source_slotmap::SlotMap;\n".as_bytes(),
            b"fn f() -> __rawr_crate_hashbrown__0_16_1_0123::HashMap<u8, u8> { todo!() }\n",
        ];
        let roots = BTreeSet::from(["__rawr_source_slotmap".to_owned(), "iced".to_owned()]);
        let without = Names::of(sources).unnamed(&runner, &roots);
        assert_eq!(
            without,
            BTreeSet::from(["iced", "iced_widget", "libc", "md-5"].map(str::to_owned))
        );
        let member = Member::Adapters {
            root: "__rawr_source_slotmap".to_owned(),
        };
        let manifest = member.manifest(&runner, &without).unwrap();
        let manifest = String::from_utf8(manifest)
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        let mut keys = manifest["dependencies"]
            .as_table_like()
            .unwrap()
            .iter()
            .map(|(key, _)| key.to_owned())
            .collect::<Vec<_>>();
        keys.sort();
        assert_eq!(
            keys,
            [
                "__rawr_crate_hashbrown__0_16_1_0123",
                "__rawr_source_hashbrown",
                "__rawr_source_slotmap",
                "rawr_generated_runner_base",
            ]
        );
        assert!(
            manifest["target"]["cfg(unix)"]["dependencies"]
                .as_table_like()
                .is_none_or(|table| table.is_empty()),
            "{manifest}"
        );
    }

    /// A crate a comment or a literal names is no crate the code names.
    #[test]
    fn comments_and_literals_name_no_crate() {
        let source = br##"
// iced's view
/* iced /* nested */ slotmap */
/// as iced's `Container::diff`
static ROOT: &str = "iced";
static RAW: &[u8] = br#"slotmap "quoted" iced"#;
static CHARACTER: char = '"';
static ESCAPED: char = '\'';
fn lent<'a>(value: &'a u8) -> &'a u8 { let r#type = __rawr_source_slotmap::r#Key::new(); value }
"##;
        let names = Names::of([source.as_slice()]);
        for named in ["__rawr_source_slotmap", "Key", "type", "lent", "ROOT"] {
            assert!(names.contains(named), "{named}");
        }
        for unnamed in ["iced", "slotmap", "view", "nested", "quoted"] {
            assert!(!names.contains(unnamed), "{unnamed}");
        }
    }

    /// A root the program reaches that no key spells is a library whose
    /// dependency doesn't rename it, as `md-5`'s `md5`: a member that names
    /// it keeps every such dependency, and one that doesn't leaves them out.
    #[test]
    fn a_member_naming_an_unspelled_library_keeps_every_unrenamed_dependency() {
        let runner = RUNNER.parse::<DocumentMut>().unwrap();
        let roots = BTreeSet::from(["md5".to_owned(), "std".to_owned()]);
        let naming = Names::of(["md5::compute(b\"\");\n".as_bytes()]).unnamed(&runner, &roots);
        assert!(
            !naming.contains("md-5") && !naming.contains("iced"),
            "{naming:?}"
        );
        assert!(naming.contains("slotmap"), "{naming:?}");
        let other = Names::of(["std::mem::drop(());\n".as_bytes()]).unnamed(&runner, &roots);
        assert!(
            other.contains("md-5") && other.contains("iced"),
            "{other:?}"
        );
    }
}
