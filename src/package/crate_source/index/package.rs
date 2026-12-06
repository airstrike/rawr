//! One package's index: its modules, and each module's items, impl
//! headers and imports, with their visibilities and their places in the
//! module's file, read from its tokens once (D1120.4).
//!
//! The index holds what a name's resolution and an item's reach need and
//! no more. An item's text stays in its file: the index keeps its bytes,
//! which the file's text as the package's features select its items
//! (`polyglot::cfg_resolved`) places.

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use rawr_resolve::project::polyglot::{self, Token};

/// One package's modules, its root first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Package {
    pub(crate) modules: Vec<Module>,
}

/// One module of a package.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Module {
    /// Its path from its crate's root.
    pub(crate) path: Vec<String>,
    /// The module that declares it, by its index, which the root lacks.
    pub(crate) parent: Option<usize>,
    /// The file it is in, which an inline module shares with its parent.
    pub(crate) file: PathBuf,
    pub(crate) items: Vec<Item>,
    pub(crate) impls: Vec<Impl>,
    pub(crate) imports: Vec<Import>,
}

/// An item a module declares by a name.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Item {
    pub(crate) kind: Kind,
    pub(crate) name: String,
    pub(crate) visibility: Visibility,
    /// Whether it has a type or const parameter, as an argument-position
    /// `impl Trait` gives a function one.
    pub(crate) generic: bool,
    /// Whether it is a concrete private type that only its module's
    /// from-source code holds, which runs from source with that code
    /// (D1143.1, `crate_source::private`).
    pub(crate) interpreted: bool,
    /// The names of its own type and const parameters.
    pub(crate) parameters: Vec<String>,
    /// Its bytes in its file's text, from its first attribute through its
    /// last token.
    pub(crate) bytes: Range<usize>,
    /// Where its signature ends: its body's `{`, or its end when it has
    /// no body.
    pub(crate) signature: usize,
    /// A module item's module, by its index in the package.
    pub(crate) module: Option<usize>,
    /// A trait's members.
    pub(crate) members: Vec<Member>,
    /// A `macro_rules!` that `#[macro_export]` puts at its crate's root.
    pub(crate) exported: bool,
    /// A struct that names a value too: a tuple or unit struct.
    pub(crate) valued: bool,
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Kind {
    Module,
    Struct,
    Enum,
    Union,
    Trait,
    Type,
    Fn,
    Const,
    Static,
    Macro,
}

/// Which of rustc's namespaces a name is looked up in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Namespace {
    Type,
    Value,
    Macro,
}

/// Who may name an item or an import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Visibility {
    /// `pub`.
    Public,
    /// `pub(crate)`.
    Crate,
    /// `pub(super)` or `pub(in path)`: the module at this path from the
    /// crate's root and its descendants.
    Within(Vec<String>),
    /// No visibility, or `pub(self)`: its own module and its descendants.
    Private,
}

/// A member of an impl or a trait.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Member {
    pub(crate) kind: Kind,
    pub(crate) name: String,
    pub(crate) generic: bool,
    pub(crate) parameters: Vec<String>,
    pub(crate) bytes: Range<usize>,
    /// Where its signature ends: its body's `{`, or its end when it has
    /// no body.
    pub(crate) signature: usize,
    /// Whether it has a body: a trait's provided method, or any method of
    /// an impl.
    pub(crate) provided: bool,
    /// Whether it is written `pub`, so other crates name it where they
    /// name its impl's type.
    pub(crate) public: bool,
    /// Whether it is a function whose first input is a `self`, as its
    /// signature writes it: a method, not an associated function.
    pub(crate) receiver: bool,
}

/// An impl block's header and members.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Impl {
    /// Whether it has a type or const parameter.
    pub(crate) generic: bool,
    pub(crate) parameters: Vec<String>,
    /// The path of the trait it implements, as written, its arguments left
    /// out.
    pub(crate) trait_path: Option<Vec<String>>,
    /// The path of the type it is for, as written, its arguments left out:
    /// `None` for a reference, slice, tuple, pointer or trait object.
    pub(crate) self_path: Option<Vec<String>>,
    /// Its header's bytes: from its first attribute up to its body.
    pub(crate) header: Range<usize>,
    pub(crate) bytes: Range<usize>,
    pub(crate) members: Vec<Member>,
}

/// One import a `use` declaration makes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Import {
    /// The path it imports, `crate`, `self`, `super` and `::` as written.
    pub(crate) path: Vec<String>,
    /// The name it binds, or `None` for a glob.
    pub(crate) bound: Option<String>,
    pub(crate) visibility: Visibility,
}

impl Kind {
    /// Whether an item of this kind is named in `namespace`; a tuple or
    /// unit struct is named in the value namespace too (`valued`).
    pub(crate) fn named_in(self, namespace: Namespace, valued: bool) -> bool {
        match namespace {
            Namespace::Type => matches!(
                self,
                Self::Module | Self::Struct | Self::Enum | Self::Union | Self::Trait | Self::Type
            ),
            Namespace::Value => {
                matches!(self, Self::Fn | Self::Const | Self::Static)
                    || self == Self::Struct && valued
            }
            Namespace::Macro => self == Self::Macro,
        }
    }

    /// Whether an item of this kind is a type an impl can be for.
    pub(crate) fn is_type(self) -> bool {
        matches!(self, Self::Struct | Self::Enum | Self::Union | Self::Type)
    }

    fn of(keyword: &str) -> Option<Self> {
        Some(match keyword {
            "mod" => Self::Module,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "union" => Self::Union,
            "trait" => Self::Trait,
            "type" => Self::Type,
            "fn" => Self::Fn,
            "const" => Self::Const,
            "static" => Self::Static,
            "macro_rules" => Self::Macro,
            _ => return None,
        })
    }
}

/// Where a module's file is, and what of it is the module's.
struct Source<'t> {
    file: PathBuf,
    text: &'t str,
    /// The directory its `mod name;` children's files are in.
    directory: PathBuf,
}

impl Package {
    /// The index of the package whose root module is the file `root`, each
    /// file's text read by `text`, as the package's features select its
    /// items. A module whose file can't be read is a module with no items.
    pub(crate) fn read(root: &Path, text: &dyn Fn(&Path) -> Option<std::rc::Rc<str>>) -> Self {
        let mut package = Self::default();
        let directory = root.parent().map(Path::to_path_buf).unwrap_or_default();
        package.read_file(root.to_path_buf(), directory, Vec::new(), None, text);
        package
    }

    /// The index of a program's own modules, each by its path from the
    /// crate's root and its file's text: the program's module tree is the
    /// one rawr read, so no `mod` item is followed.
    pub(crate) fn of_program(modules: &[(Vec<String>, PathBuf, &str)]) -> Self {
        let mut package = Self::default();
        let mut sorted = modules.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|(path, _, _)| path.len());
        for (path, file, text) in sorted {
            let tokens = polyglot::placed(text);
            let parent = path.split_last().and_then(|(_, parent)| {
                package
                    .modules
                    .iter()
                    .position(|module| module.path == parent)
            });
            let source = Source {
                file: file.clone(),
                text,
                directory: PathBuf::new(),
            };
            let index = package.modules.len();
            package.modules.push(Module {
                path: path.clone(),
                parent,
                file: file.clone(),
                items: Vec::new(),
                impls: Vec::new(),
                imports: Vec::new(),
            });
            if let (Some(parent), Some(name)) = (parent, path.last()) {
                package.declare_child(parent, name, index);
            }
            package.read_items(index, &source, &tokens, &|_| None, false);
        }
        package
    }

    /// Records the program module at `index` as the child `name` of the
    /// module at `parent`: the `mod` item that declares it, or one the
    /// program's module tree gives it.
    fn declare_child(&mut self, parent: usize, name: &str, index: usize) {
        let items = &mut self.modules[parent].items;
        match items
            .iter_mut()
            .find(|item| item.kind == Kind::Module && item.name == name)
        {
            Some(declared) => declared.module = Some(index),
            None => items.push(Item {
                kind: Kind::Module,
                name: name.to_owned(),
                visibility: Visibility::Public,
                generic: false,
                interpreted: false,
                parameters: Vec::new(),
                bytes: 0..0,
                signature: 0,
                module: Some(index),
                members: Vec::new(),
                exported: false,
                valued: false,
            }),
        }
    }

    /// Reads the module in `file`, at `path`, and its descendants.
    fn read_file(
        &mut self,
        file: PathBuf,
        directory: PathBuf,
        path: Vec<String>,
        parent: Option<usize>,
        text: &dyn Fn(&Path) -> Option<std::rc::Rc<str>>,
    ) -> usize {
        let index = self.modules.len();
        self.modules.push(Module {
            path,
            parent,
            file: file.clone(),
            items: Vec::new(),
            impls: Vec::new(),
            imports: Vec::new(),
        });
        let Some(read) = text(&file) else {
            return index;
        };
        let tokens = polyglot::placed(&read);
        let source = Source {
            file,
            text: &read,
            directory,
        };
        self.read_items(index, &source, &tokens, text, true);
        index
    }

    /// Reads the items `tokens` of `source` declare into the module at
    /// `index`, following each `mod` item when `follow` says so.
    fn read_items(
        &mut self,
        index: usize,
        source: &Source<'_>,
        tokens: &[(Token<'_>, usize)],
        text: &dyn Fn(&Path) -> Option<std::rc::Rc<str>>,
        follow: bool,
    ) {
        let items = polyglot::module_items(source.text, tokens);
        let interpreted =
            crate::package::crate_source::private::Touches::of(tokens, &items).interpreted();
        for item in items {
            let start = first_token(tokens, item.bytes.start);
            let visibility = visibility(tokens, start, &self.modules[index].path);
            match item.keyword {
                "use" => {
                    let imports = use_imports(tokens, start, item.end);
                    self.modules[index]
                        .imports
                        .extend(imports.into_iter().map(|(path, bound)| Import {
                            path,
                            bound,
                            visibility: visibility.clone(),
                        }));
                }
                "impl" => {
                    let header = &tokens[item.header.clone()];
                    let members = if body(tokens, &item) {
                        members(source, &tokens[item.header.end + 1..item.end])
                    } else {
                        Vec::new()
                    };
                    let (trait_path, self_path) = impl_paths(source.text, header);
                    self.modules[index].impls.push(Impl {
                        generic: item.generic,
                        parameters: parameters(source.text, header),
                        trait_path,
                        self_path,
                        header: item.bytes.start..tokens[item.header.end].1,
                        bytes: item.bytes.clone(),
                        members,
                    });
                }
                "mod" => {
                    let Some(name) = item.name else { continue };
                    let mut path = self.modules[index].path.clone();
                    path.push(name.to_owned());
                    let directory = source.directory.join(name);
                    let child = if body(tokens, &item) {
                        let child = self.modules.len();
                        self.modules.push(Module {
                            path,
                            parent: Some(index),
                            file: source.file.clone(),
                            items: Vec::new(),
                            impls: Vec::new(),
                            imports: Vec::new(),
                        });
                        let inside = Source {
                            file: source.file.clone(),
                            text: source.text,
                            directory,
                        };
                        self.read_items(
                            child,
                            &inside,
                            &tokens[item.header.end + 1..item.end],
                            text,
                            follow,
                        );
                        Some(child)
                    } else if follow {
                        let (file, directory) = match path_attribute(tokens, start) {
                            Some(written) => {
                                let base = source.file.parent().unwrap_or(Path::new(""));
                                let file = base.join(written);
                                let directory = file.with_extension("");
                                (file, directory)
                            }
                            None => {
                                let flat = source.directory.join(format!("{name}.rs"));
                                if flat.is_file() {
                                    (flat, directory)
                                } else {
                                    (directory.join("mod.rs"), directory)
                                }
                            }
                        };
                        Some(self.read_file(file, directory, path, Some(index), text))
                    } else {
                        None
                    };
                    self.modules[index].items.push(Item {
                        kind: Kind::Module,
                        name: name.to_owned(),
                        visibility,
                        generic: false,
                        interpreted: false,
                        parameters: Vec::new(),
                        bytes: item.bytes.clone(),
                        signature: tokens[item.header.end].1,
                        module: child,
                        members: Vec::new(),
                        exported: false,
                        valued: false,
                    });
                }
                keyword => {
                    let Some(kind) = Kind::of(keyword) else {
                        continue;
                    };
                    let name = match kind {
                        Kind::Macro => macro_name(tokens, &item),
                        _ => item.name.map(str::to_owned),
                    };
                    let Some(name) = name else { continue };
                    let header = &tokens[item.header.clone()];
                    let held_by_source =
                        matches!(kind, Kind::Struct | Kind::Enum) && interpreted.contains(&name);
                    let members = if kind == Kind::Trait && body(tokens, &item) {
                        members(source, &tokens[item.header.end + 1..item.end])
                    } else {
                        Vec::new()
                    };
                    self.modules[index].items.push(Item {
                        kind,
                        name,
                        visibility,
                        generic: item.generic,
                        interpreted: held_by_source,
                        parameters: parameters(source.text, header),
                        bytes: item.bytes.clone(),
                        signature: tokens[item.header.end].1,
                        module: None,
                        members,
                        exported: kind == Kind::Macro
                            && has_attribute(tokens, start, "macro_export"),
                        valued: kind == Kind::Struct && !body(tokens, &item),
                    });
                }
            }
        }
    }

    /// The module at `path` from the crate's root, by its index.
    pub(crate) fn module_at(&self, path: &[String]) -> Option<usize> {
        self.modules.iter().position(|module| module.path == path)
    }
}

/// Whether `item` has a body in braces.
fn body(tokens: &[(Token<'_>, usize)], item: &polyglot::ModuleItem<'_>) -> bool {
    item.header.end < item.end && tokens[item.header.end].0 == Token::Punct(b'{')
}

/// The members of an impl's or a trait's body, whose tokens are `body`.
fn members(source: &Source<'_>, body_tokens: &[(Token<'_>, usize)]) -> Vec<Member> {
    let tokens = body_tokens;
    polyglot::module_items(source.text, tokens)
        .into_iter()
        .filter_map(|member| {
            let kind = Kind::of(member.keyword)?;
            let name = member.name?.to_owned();
            Some(Member {
                kind,
                name,
                generic: member.generic,
                parameters: parameters(source.text, &tokens[member.header.clone()]),
                bytes: member.bytes.clone(),
                signature: tokens[member.header.end].1,
                provided: body(tokens, &member),
                public: visibility(tokens, first_token(tokens, member.bytes.start), &[])
                    == Visibility::Public,
                receiver: kind == Kind::Fn && takes_self(&tokens[member.header.clone()]),
            })
        })
        .collect()
}

/// Whether the function whose header is `header`, past its name, takes a
/// `self`: its first input, past its own generics, names it, as `&self`,
/// `&'a mut self` and `self: Box<Self>` do.
fn takes_self(header: &[(Token<'_>, usize)]) -> bool {
    let open = match header.first() {
        Some((Token::Punct(b'<'), _)) => skip_angles(header, 0),
        _ => 0,
    };
    if !matches!(header.get(open), Some((Token::Punct(b'('), _))) {
        return false;
    }
    header[open + 1..]
        .iter()
        .take_while(|(token, _)| !matches!(token, Token::Punct(b',' | b')')))
        .any(|(token, _)| matches!(token, Token::Ident("self", _)))
}

/// The index of the first token at or after the byte `at`.
fn first_token(tokens: &[(Token<'_>, usize)], at: usize) -> usize {
    tokens.partition_point(|(_, start)| *start < at)
}

/// The tokens from `start` past an item's attributes.
fn past_attributes(tokens: &[(Token<'_>, usize)], mut start: usize) -> usize {
    while tokens.get(start).map(|(token, _)| *token) == Some(Token::Punct(b'#')) {
        let mut depth = 0_usize;
        let mut cursor = start + 1;
        if tokens.get(cursor).map(|(token, _)| *token) == Some(Token::Punct(b'!')) {
            cursor += 1;
        }
        while let Some((token, _)) = tokens.get(cursor) {
            cursor += 1;
            match token {
                Token::Punct(b'[') => depth += 1,
                Token::Punct(b']') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        start = cursor;
    }
    start
}

/// Whether an outer attribute of the item whose first token is `start` is
/// `#[name ..]`.
fn has_attribute(tokens: &[(Token<'_>, usize)], start: usize, name: &str) -> bool {
    let end = past_attributes(tokens, start);
    tokens[start..end].windows(3).any(|window| {
        window[0].0 == Token::Punct(b'#')
            && window[1].0 == Token::Punct(b'[')
            && matches!(window[2].0, Token::Ident(word, _) if word == name)
    })
}

/// The file a `#[path = "file"]` of the item whose first token is `start`
/// names.
fn path_attribute<'t>(tokens: &[(Token<'t>, usize)], start: usize) -> Option<&'t str> {
    let end = past_attributes(tokens, start);
    tokens[start..end].windows(4).find_map(|window| {
        match (window[0].0, window[1].0, window[2].0, window[3].0) {
            (Token::Punct(b'['), Token::Ident("path", _), Token::Punct(b'='), Token::Str(file)) => {
                Some(file)
            }
            _ => None,
        }
    })
}

/// The visibility of the item whose first token is `start`, declared in the
/// module at `module`.
fn visibility(tokens: &[(Token<'_>, usize)], start: usize, module: &[String]) -> Visibility {
    let at = past_attributes(tokens, start);
    if !matches!(tokens.get(at), Some((Token::Ident("pub", _), _))) {
        return Visibility::Private;
    }
    if tokens.get(at + 1).map(|(token, _)| *token) != Some(Token::Punct(b'(')) {
        return Visibility::Public;
    }
    let inside = tokens[at + 2..]
        .iter()
        .take_while(|(token, _)| *token != Token::Punct(b')'))
        .filter_map(|(token, _)| match token {
            Token::Ident(word, _) => Some(*word),
            _ => None,
        })
        .collect::<Vec<_>>();
    match inside.as_slice() {
        ["crate"] => Visibility::Crate,
        ["self"] => Visibility::Private,
        ["super"] => Visibility::Within(module[..module.len().saturating_sub(1)].to_vec()),
        ["in", path @ ..] => {
            let mut within = Vec::new();
            for segment in path {
                match *segment {
                    "crate" => within.clear(),
                    "self" => within = module.to_vec(),
                    "super" => {
                        if within.is_empty() {
                            within = module.to_vec();
                        }
                        within.pop();
                    }
                    other => within.push(other.to_owned()),
                }
            }
            Visibility::Within(within)
        }
        _ => Visibility::Public,
    }
}

/// The name a `macro_rules! name` item declares.
fn macro_name(tokens: &[(Token<'_>, usize)], item: &polyglot::ModuleItem<'_>) -> Option<String> {
    let at = item.header.start.checked_sub(1)?;
    tokens[at..=item.end]
        .windows(2)
        .find_map(|window| match (window[0].0, window[1].0) {
            (Token::Punct(b'!'), Token::Ident(name, _)) => Some(name.to_owned()),
            _ => None,
        })
}

/// The names of the type and const parameters a header that starts at
/// its `<` declares; a lifetime is none.
pub(crate) fn parameters(text: &str, header: &[(Token<'_>, usize)]) -> Vec<String> {
    let Some((Token::Punct(b'<'), _)) = header.first() else {
        return Vec::new();
    };
    let lifetime = |at: usize| {
        at.checked_sub(1)
            .is_some_and(|before| text.as_bytes()[before] == b'\'')
    };
    let mut depth = 0_usize;
    let mut start = true;
    let mut names = Vec::new();
    for (index, (token, at)) in header.iter().enumerate() {
        match token {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>' | b')' | b']') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Token::Punct(b',') if depth == 1 => start = true,
            Token::Ident("const", _) if depth == 1 && start => {}
            Token::Ident(name, _) if depth == 1 && start => {
                if !lifetime(*at) {
                    names.push((*name).to_owned());
                }
                start = false;
            }
            _ => start = false,
        }
    }
    names
}

/// The trait path and the self type's path of an impl whose header is
/// `header` (past its `impl`), each with its arguments left out.
fn impl_paths(
    text: &str,
    header: &[(Token<'_>, usize)],
) -> (Option<Vec<String>>, Option<Vec<String>>) {
    let mut at = 0;
    if let Some((Token::Punct(b'<'), _)) = header.first() {
        at = skip_angles(header, 0);
    }
    let rest = &header[at..];
    // Where its `for` is, outside any arguments.
    let mut depth = 0_usize;
    let for_at = rest.iter().enumerate().position(|(index, (token, _))| {
        match token {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>') if index > 0 && rest[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>' | b')' | b']') => depth = depth.saturating_sub(1),
            Token::Ident("for", _) if depth == 0 => return true,
            _ => {}
        }
        false
    });
    match for_at {
        Some(for_at) => {
            let written = &rest[..for_at];
            let written = match written.first() {
                Some((Token::Punct(b'!' | b'?'), _)) => &written[1..],
                _ => written,
            };
            (path_of(text, written), path_of(text, &rest[for_at + 1..]))
        }
        None => (None, path_of(text, rest)),
    }
}

/// The path that starts `tokens`, its arguments left out: `None` when they
/// start with no path, as a reference or a tuple does.
fn path_of(text: &str, tokens: &[(Token<'_>, usize)]) -> Option<Vec<String>> {
    let mut path = Vec::new();
    let mut at = 0;
    if matches!(
        (tokens.first(), tokens.get(1)),
        (Some((Token::Punct(b':'), _)), Some((Token::Punct(b':'), _)))
    ) {
        path.push(String::new());
        at = 2;
    }
    loop {
        match tokens.get(at) {
            Some((Token::Ident(word, start), _)) => {
                let lifetime = start
                    .checked_sub(1)
                    .is_some_and(|before| text.as_bytes()[before] == b'\'');
                if lifetime || matches!(*word, "dyn" | "impl" | "fn" | "where" | "unsafe") {
                    return None;
                }
                path.push((*word).to_owned());
                at += 1;
            }
            _ => return None,
        }
        if let Some((Token::Punct(b'<'), _)) = tokens.get(at) {
            at = skip_angles(tokens, at);
        }
        let colons = matches!(
            (tokens.get(at), tokens.get(at + 1)),
            (Some((Token::Punct(b':'), _)), Some((Token::Punct(b':'), _)))
        );
        if !colons {
            return Some(path);
        }
        at += 2;
        if let Some((Token::Punct(b'<'), _)) = tokens.get(at) {
            return Some(path);
        }
    }
}

/// The index past the `>` that closes the `<` at `at`.
pub(crate) fn skip_angles(tokens: &[(Token<'_>, usize)], at: usize) -> usize {
    let mut depth = 0_usize;
    let mut cursor = at;
    while let Some((token, _)) = tokens.get(cursor) {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') if cursor > 0 && tokens[cursor - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return cursor + 1;
                }
            }
            Token::Punct(b'{' | b';') => return cursor,
            _ => {}
        }
        cursor += 1;
    }
    cursor
}

/// The imports of the `use` declaration whose tokens run from `start`
/// through `end`, each with the name it binds, or `None` for a glob.
fn use_imports(
    tokens: &[(Token<'_>, usize)],
    start: usize,
    end: usize,
) -> Vec<(Vec<String>, Option<String>)> {
    let at = past_attributes(tokens, start);
    let Some(keyword) = tokens[at..=end]
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("use", _)))
    else {
        return Vec::new();
    };
    let tree = tokens[at + keyword + 1..end]
        .iter()
        .map(|(token, _)| *token)
        .collect::<Vec<_>>();
    let mut imports = Vec::new();
    let mut cursor = 0;
    tree_imports(&tree, &mut cursor, &[], &mut imports);
    imports
}

/// The imports of the use tree at `cursor` of `tree`, under `prefix`.
fn tree_imports(
    tree: &[Token<'_>],
    cursor: &mut usize,
    prefix: &[String],
    imports: &mut Vec<(Vec<String>, Option<String>)>,
) {
    let mut path = prefix.to_vec();
    // A leading `::` names an extern crate.
    if path.is_empty() && tree.get(*cursor) == Some(&Token::Punct(b':')) {
        path.push(String::new());
        *cursor += 2;
    }
    loop {
        match tree.get(*cursor) {
            Some(Token::Punct(b':')) => *cursor += 1,
            Some(Token::Ident("as", _)) => {
                if let Some(Token::Ident(name, _)) = tree.get(*cursor + 1) {
                    if path.last().is_some_and(|last| last == "self") {
                        path.pop();
                    }
                    // `as _` binds no name.
                    if *name != "_" {
                        imports.push((path, Some((*name).to_owned())));
                    }
                }
                *cursor += 2;
                return;
            }
            Some(Token::Ident(segment, _)) => {
                path.push((*segment).to_owned());
                *cursor += 1;
            }
            Some(Token::Punct(b'*')) => {
                *cursor += 1;
                imports.push((path, None));
                return;
            }
            Some(Token::Punct(b'{')) => {
                *cursor += 1;
                loop {
                    match tree.get(*cursor) {
                        Some(Token::Punct(b'}')) | None => {
                            *cursor += 1;
                            return;
                        }
                        Some(Token::Punct(b',')) => *cursor += 1,
                        _ => tree_imports(tree, cursor, &path, imports),
                    }
                }
            }
            _ => {
                if path.last().is_some_and(|last| last == "self") {
                    path.pop();
                }
                if let Some(name) = path.last().cloned() {
                    imports.push((path, Some(name)));
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Package, Visibility};

    /// A module's items, impl headers and imports with their visibilities:
    /// a glob is an import with no name, `pub(super)` reaches its parent,
    /// a tuple struct names a value, an exported macro is the root's, and
    /// an impl's self type and trait are paths with their arguments out.
    #[test]
    fn a_module_indexes_its_items_impls_and_imports() {
        let text = "pub use crate::core::{self, Border as Edge};\n\
                    use super::*;\n\
                    pub(super) struct Wrap<'a, T>(&'a T);\n\
                    pub(crate) fn helper() {}\n\
                    fn shade(tint: impl Into<Tint>) {}\n\
                    #[macro_export]\n\
                    macro_rules! column { () => { $crate::Column::new() } }\n\
                    pub trait Shown { fn show(&self); fn told(&self) -> u8 { 1 } }\n\
                    impl<'a, T: Shown> Shown for Wrap<'a, T> { fn show(&self) {} }\n\
                    impl<T> From<T> for &'static str { }\n";
        let package =
            Package::of_program(&[(vec!["a".to_owned(), "b".to_owned()], "b.rs".into(), text)]);
        let module = &package.modules[0];
        let imports = module
            .imports
            .iter()
            .map(|import| (import.path.join("::"), import.bound.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            imports,
            [
                ("crate::core".to_owned(), Some("core".to_owned())),
                ("crate::core::Border".to_owned(), Some("Edge".to_owned())),
                ("super".to_owned(), None),
            ]
        );
        assert_eq!(module.imports[0].visibility, Visibility::Public);
        assert_eq!(module.imports[2].visibility, Visibility::Private);
        let item = |name: &str| module.items.iter().find(|item| item.name == name).unwrap();
        assert_eq!(
            item("Wrap").visibility,
            Visibility::Within(vec!["a".into()])
        );
        assert!(item("Wrap").valued && item("Wrap").generic);
        assert_eq!(item("Wrap").parameters, ["T"]);
        assert_eq!(item("helper").visibility, Visibility::Crate);
        assert!(item("shade").generic && !item("helper").generic);
        assert!(item("column").exported && item("column").kind == Kind::Macro);
        let members = &item("Shown").members;
        assert!(!members[0].provided && members[1].provided);
        let shown = &module.impls[0];
        assert_eq!(shown.trait_path.as_deref(), Some(&["Shown".to_owned()][..]));
        assert_eq!(shown.self_path.as_deref(), Some(&["Wrap".to_owned()][..]));
        assert_eq!(shown.parameters, ["T"]);
        assert_eq!(shown.members[0].name, "show");
        assert_eq!(module.impls[1].self_path, None);
    }

    /// A member's signature says whether it takes a `self`, past its own
    /// generics, whatever a bound in them takes; an associated function
    /// takes none (#2698).
    #[test]
    fn a_member_records_whether_it_takes_self() {
        let text = "impl graphics::Compositor for Compositor {\n\
                    fn configure(&'a mut self, surface: &mut Surface) {}\n\
                    fn present<T: Fn(u8) -> u8>(self: Box<Self>, frame: T) {}\n\
                    fn with_backend(settings: Settings, itself: u8) -> Self { todo!() }\n\
                    }\n";
        let package = Package::of_program(&[(vec!["a".to_owned()], "a.rs".into(), text)]);
        let receivers = package.modules[0].impls[0]
            .members
            .iter()
            .map(|member| (member.name.as_str(), member.receiver))
            .collect::<Vec<_>>();
        assert_eq!(
            receivers,
            [
                ("configure", true),
                ("present", true),
                ("with_backend", false)
            ]
        );
    }
}
