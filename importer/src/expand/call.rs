//! A crate's function-like macro called from a program's body (#1125), as
//! `rust_decimal_macros::dec!(1.5)` is: rustc expands the call in a small
//! crate, as it expands a crate derive (`super`), and the expansion comes
//! back as source text. Each is kept in the project's `target/rawr/expand/`
//! at a path named for the call's macro, delimiters, input and place, so a
//! call an edit changes is a call with no expansion yet, and one an edit
//! leaves keeps its own. Its first line names the artifact of the macro's
//! crate it was expanded against and the call, so a build that changes the
//! crate expands the call again in its place (`super::kept`, #2152).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Where a call is, which decides what rustc parses its expansion as.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Place {
    /// One expression.
    Expression,
    /// The statements of the block it is in.
    Statements,
    /// A type.
    Type,
    /// A pattern.
    Pattern,
    /// No call: a `use` that binds the macro by name, which rustc resolves
    /// as it does any `use`, and which expands to nothing (#2155).
    Use,
}

/// The delimiters a call's input is in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Delimiter {
    /// `m!(..)`.
    Parenthesis,
    /// `m![..]`.
    Bracket,
    /// `m! {..}`.
    Brace,
}

impl Delimiter {
    fn open(self) -> char {
        match self {
            Self::Parenthesis => '(',
            Self::Bracket => '[',
            Self::Brace => '{',
        }
    }

    fn close(self) -> char {
        match self {
            Self::Parenthesis => ')',
            Self::Bracket => ']',
            Self::Brace => '}',
        }
    }
}

/// One call of a crate's function-like macro.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Call {
    /// The macro's path from its crate's root (`rust_decimal_macros::dec`).
    pub path: String,
    pub delimiter: Delimiter,
    /// The tokens inside the delimiters, as text.
    pub input: String,
    pub place: Place,
}

/// The first line of an expansion source, before the artifact, the
/// locations and the call.
const SOURCE_HEADER: &str = "// call ";

/// The line of the small crate its first call is on: past any column a
/// call's line reaches, so the driver tells a value `line!()` gave from
/// one `column!()` gave (#2291).
#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "only the driver's build runs an expansion")
)]
const FIRST_LINE: usize = 10_000;

impl Call {
    /// The `use` that binds the macro at `path`
    /// (`rust_decimal_macros::dec`) by name, which rustc resolves in the
    /// small crate whether or not the program calls it, as it reports
    /// E0432 for a `use` of a path that holds no item (#2155).
    #[must_use]
    pub fn used(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            delimiter: Delimiter::Parenthesis,
            input: String::new(),
            place: Place::Use,
        }
    }

    /// Where every project on the machine shares this `use`'s resolution
    /// against the artifact of its macro's crate whose digest is
    /// `artifact`: the resolution is a function of the crate's build, which
    /// a configuration fixes, so a second project finds it already
    /// resolved (D1153, D1156.4). `None` for a call at another place, or
    /// when rawr's home can't be found.
    fn shared_path(&self, artifact: &str) -> Option<PathBuf> {
        if self.place != Place::Use {
            return None;
        }
        let home = rawr_location::env::home_in(&crate::host::cargo_home().ok()?);
        let mut digest = Sha256::new();
        digest.update(b"rawr.import.expand.shared/v1");
        digest.update(self.text().as_bytes());
        digest.update([0]);
        digest.update(artifact.as_bytes());
        Some(
            home.join(SHARED)
                .join(format!("call-{}.rs", super::hex(&digest.finalize()))),
        )
    }

    /// Keep in the project at `project` this `use`'s resolution, which
    /// another project kept against the artifact the project's basis
    /// names for the macro's crate ([`Call::shared_path`]). Whether it did.
    #[must_use]
    pub fn adopt_shared(&self, project: &Path) -> bool {
        let Some(artifact) = super::kept_artifact(project, &self.path) else {
            return false;
        };
        let Some(text) = self
            .shared_path(&artifact)
            .and_then(|shared| std::fs::read_to_string(shared).ok())
        else {
            return false;
        };
        if built(&text).is_none_or(|(call, built)| call != *self || built != artifact) {
            return false;
        }
        let path = self.source_path(project);
        let staged = path.with_extension(format!("rs.{}", std::process::id()));
        std::fs::write(&staged, text).is_ok() && std::fs::rename(&staged, &path).is_ok()
    }

    /// The call as Rust writes it: `rust_decimal_macros::dec!(1.5)`.
    fn text(&self) -> String {
        format!(
            "{}!{}{}{}",
            self.path,
            self.delimiter.open(),
            self.input,
            self.delimiter.close()
        )
    }

    /// Where the program at `project` keeps this call's expansion.
    #[must_use]
    pub fn source_path(&self, project: &Path) -> PathBuf {
        let mut digest = Sha256::new();
        digest.update(b"rawr.import.expand.call/v2");
        // The place's byte is its order in `Place`.
        digest.update([self.place as u8]);
        digest.update(self.text().as_bytes());
        super::directory(project).join(format!("call-{}.rs", super::hex(&digest.finalize())))
    }

    /// The call's function in the small crate: the call is its one `let`'s
    /// initializer, type or pattern, or its body, as the driver reads it
    /// back. A call in statement position is one as rustc parses it: in
    /// braces, which keep the last expression it expands to as the body's
    /// value, or in parentheses or brackets before a `;`, which rustc puts
    /// after the last statement it expands to. A `use` is itself, beside
    /// a function of no statements.
    #[cfg_attr(
        not(feature = "rustc-driver"),
        allow(dead_code, reason = "only the driver's build runs an expansion")
    )]
    fn function(&self) -> String {
        match self.place {
            Place::Expression => {
                format!(
                    "fn __rawr_expression() {{\n    let _ = {};\n}}\n",
                    self.text()
                )
            }
            Place::Type => format!("fn __rawr_type() {{\n    let _: {};\n}}\n", self.text()),
            Place::Pattern => format!("fn __rawr_pattern() {{\n    let {};\n}}\n", self.text()),
            // An empty body, which the driver reads back as no statements.
            Place::Use => format!(
                "#[allow(unused_imports)]\nuse {};\nfn __rawr_statements() {{}}\n",
                self.path
            ),
            Place::Statements => {
                let end = if self.delimiter == Delimiter::Brace {
                    ""
                } else {
                    ";"
                };
                format!("fn __rawr_statements() {{\n    {}{end}\n}}\n", self.text())
            }
        }
    }
}

/// The segment a path takes through a crate it reaches only as a macro's
/// `$crate` does: `relay::__rawr_crate_wrap_<id>::seven` is `wrap`'s
/// `seven`.
#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "only the driver's build runs an expansion")
)]
const HIDDEN_CRATE: &str = "__rawr_crate_";

/// Text as rustc names what it reaches (#2290): each path through a
/// crate's hidden segment written from that crate's own root, the crates
/// it names so, and where the text got shorter.
#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "only the driver's build runs an expansion")
)]
#[derive(Debug, Default, PartialEq)]
struct Spelled {
    text: String,
    crates: std::collections::BTreeSet<super::request::Hidden>,
    /// The crates the program reaches them through, by their aliases.
    through: std::collections::BTreeSet<String>,
    /// Each place in `text` a path was written shorter at, and the bytes
    /// taken out there.
    shortened: Vec<(usize, usize)>,
}

#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "only the driver's build runs an expansion")
)]
impl Spelled {
    /// `text` with each path through a crate's hidden segment from that
    /// crate's root: `relay::__rawr_crate_wrap_e0faf6e3da76dada::seven` is
    /// `wrap::seven`.
    fn of(text: &str) -> Self {
        let identifier = |c: char| c.is_alphanumeric() || c == '_';
        let mut spelled = Self::default();
        let mut rest = text;
        while let Some(at) = rest.find(HIDDEN_CRATE) {
            let after = &rest[at + HIDDEN_CRATE.len()..];
            let end = after.find(|c: char| !identifier(c)).unwrap_or(after.len());
            let segment = after[..end].rsplit_once('_').filter(|(name, id)| {
                !name.is_empty() && id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
            });
            let Some((name, id)) = segment else {
                spelled.text.push_str(&rest[..at + HIDDEN_CRATE.len()]);
                rest = after;
                continue;
            };
            // The root the program reaches the crate through goes too.
            let before = &rest[..at];
            let root = before
                .strip_suffix("::")
                .map(|head| head.trim_end_matches(identifier))
                .filter(|head| head.len() + 2 < before.len())
                .unwrap_or(before);
            spelled.text.push_str(root);
            spelled.text.push_str(name);
            let taken = (before.len() - root.len()) + HIDDEN_CRATE.len() + end - name.len();
            spelled.shortened.push((spelled.text.len(), taken));
            spelled.crates.insert(super::request::Hidden {
                name: name.to_owned(),
                id: id.to_owned(),
            });
            let through = before[root.len()..].trim_end_matches(':');
            if !through.is_empty() {
                spelled.through.insert(through.to_owned());
            }
            rest = &after[end..];
        }
        spelled.text.push_str(rest);
        spelled
    }

    /// The offset in the text this was spelled from of `at` in its own.
    fn original(&self, at: usize) -> usize {
        at + self
            .shortened
            .iter()
            .filter(|(place, _)| *place <= at)
            .map(|(_, taken)| taken)
            .sum::<usize>()
    }
}

/// Where the value of a `line!()`, `column!()` or `file!()` call in a
/// call's expansion is read (#2291): the byte offset in the call's input of
/// the token that starts the input's own location call, or `None` for one
/// the macro wrote, which rustc reads at the call.
pub type Location = Option<u32>;

/// The first line of the source of `call`'s expansion against the
/// artifact whose digest is `artifact`, whose location calls read at
/// `locations`.
#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "only the driver's build runs an expansion")
)]
fn header(call: &Call, artifact: &str, locations: &[Location]) -> String {
    let call = serde_json::to_string(call).unwrap_or_default();
    let locations = serde_json::to_string(locations).unwrap_or_default();
    format!("{SOURCE_HEADER}{artifact} {locations} {call}\n")
}

/// The call a kept expansion source `text` is of, and the digest of the
/// artifact it was expanded against. `None` for a text that is no call's
/// expansion source.
#[cfg_attr(
    not(feature = "rustc-driver"),
    allow(dead_code, reason = "only the driver's build runs an expansion")
)]
pub(super) fn built(text: &str) -> Option<(Call, &str)> {
    let (line, _) = text.split_once('\n')?;
    let (artifact, rest) = line.strip_prefix(SOURCE_HEADER)?.split_once(' ')?;
    let (_, call) = rest.split_once(' ')?;
    Some((serde_json::from_str(call).ok()?, artifact))
}

/// Where each location call in a kept expansion source `text` reads, in
/// the order the expansion writes them. None for a text that is no call's
/// expansion source.
#[must_use]
pub fn locations(text: &str) -> Option<Vec<Location>> {
    let (line, _) = text.split_once('\n')?;
    let (_, rest) = line.strip_prefix(SOURCE_HEADER)?.split_once(' ')?;
    let (locations, _) = rest.split_once(' ')?;
    serde_json::from_str(locations).ok()
}

/// What a kept expansion source `text` holds after its header: the
/// expression or the statements the call expanded to. `None` for a text
/// that is no call's expansion source.
#[must_use]
pub fn kept(text: &str) -> Option<&str> {
    let (_, expansion) = text.strip_prefix(SOURCE_HEADER)?.split_once('\n')?;
    Some(expansion)
}

/// Expand each of `calls` of the program at `project` against `basis` in
/// one driver run, keeping each expansion where the program's next load
/// reads it, under the artifact of its macro's crate.
#[cfg(feature = "rustc-driver")]
pub fn expand(
    calls: &[Call],
    project: &Path,
    basis: &super::Basis,
    edition: &str,
    native: &crate::process::Native,
    limits: &crate::limits::Limits,
) -> crate::Result<()> {
    let directory = super::directory(project);
    let offset = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    let mut text = "\n".repeat(FIRST_LINE - 1);
    // Each call's module, where its input starts and the input as rustc
    // reads it, which names a crate the program reaches through another's
    // hidden segment from that crate's root (#2290).
    let mut modules = Vec::with_capacity(calls.len());
    let mut roots = std::collections::BTreeSet::new();
    let mut hidden = std::collections::BTreeSet::new();
    for (index, call) in calls.iter().enumerate() {
        let path = Spelled::of(&call.path);
        let input = Spelled::of(&call.input);
        let spelled = Call {
            path: path.text.clone(),
            input: input.text.clone(),
            ..call.clone()
        };
        let module = offset(text.len());
        text.push_str(&format!("mod __rawr_expand_{index} {{\n"));
        let function = spelled.function();
        let start = text.len()
            + function.find(&spelled.text()).unwrap_or_default()
            + spelled.path.len()
            + "!(".len();
        text.push_str(&function);
        text.push_str("}\n");
        roots.insert(path.text.split("::").next().unwrap_or_default().to_owned());
        roots.extend(path.through);
        roots.extend(input.through.iter().cloned());
        hidden.extend(path.crates);
        hidden.extend(input.crates.iter().cloned());
        modules.push((module, offset(start), input));
    }
    let roots = roots.iter().map(String::as_str).collect();
    let hidden = hidden.into_iter().collect::<Vec<_>>();
    let expanded = super::drive(
        &text, &roots, &hidden, basis, edition, &directory, native, limits,
    )?;
    for (call, (module, start, input)) in calls.iter().zip(modules) {
        let called = expanded
            .calls
            .iter()
            .find(|called| called.at == module)
            .ok_or_else(|| crate::Error::Request {
                reason: format!("the driver wrote no expansion of `{}`", call.text()).into(),
            })?;
        let artifact = basis.artifact(&call.path).unwrap_or_default();
        let length = offset(input.text.len());
        let locations = called
            .locations
            .iter()
            .map(|&at| {
                let within = at.checked_sub(start).filter(|&within| within < length)?;
                u32::try_from(input.original(usize::try_from(within).ok()?)).ok()
            })
            .collect::<Vec<_>>();
        let mut source = header(call, artifact, &locations);
        for item in &called.items {
            source.push_str(item);
            source.push('\n');
        }
        let path = call.source_path(project);
        let staged = path.with_extension(format!("rs.{}", std::process::id()));
        let io = |operation: &'static str| {
            let path = path.clone();
            move |source| crate::Error::Io {
                operation,
                path,
                source,
            }
        };
        std::fs::write(&staged, &source).map_err(io("write a call's expansion"))?;
        std::fs::rename(&staged, &path).map_err(io("keep a call's expansion"))?;
        // A `use`'s resolution is shared with every project of the same
        // build; a failed write only costs another project a round.
        if let Some(shared) = call.shared_path(artifact) {
            let staged = shared.with_extension(format!("rs.{}", std::process::id()));
            let _ = shared
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&staged, &source))
                .and_then(|()| std::fs::rename(&staged, &shared));
        }
    }
    Ok(())
}

/// Where rawr's home keeps the `use` resolutions projects share
/// ([`Call::shared_path`]).
const SHARED: &str = "expand";

#[cfg(test)]
mod tests {
    use super::{built, header, kept, locations, Call, Delimiter, Place, Spelled};

    fn call(input: &str, place: Place) -> Call {
        Call {
            path: "numerals::double".to_owned(),
            delimiter: Delimiter::Parenthesis,
            input: input.to_owned(),
            place,
        }
    }

    /// A `use`'s resolution one project kept is taken by another whose
    /// basis names the same artifact of the macro's crate, and by none
    /// whose basis names another (D1156.4).
    #[cfg(feature = "rustc-driver")]
    #[test]
    fn a_uses_resolution_is_shared_by_projects_of_one_build() {
        let root = std::env::temp_dir().join(format!("rawr-shared-use-{}", std::process::id()));
        let project = |name: &str, digest: &str| {
            let project = root.join(name);
            let basis = super::super::Basis {
                selected_target: "aarch64-apple-darwin".into(),
                dependency_directories: Box::default(),
                externs: Box::new([(
                    "numerals".into(),
                    "/deps/libnumerals.rlib".into(),
                    digest.into(),
                )]),
            };
            basis.keep(&super::super::directory(&project)).unwrap();
            project
        };
        let digest = format!("toy{}", std::process::id());
        let used = Call::used("numerals::double");
        let source = header(&used, &digest, &[]);
        let shared = used.shared_path(&digest).unwrap();
        std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
        std::fs::write(&shared, &source).unwrap();
        let same = project("same", &digest);
        assert!(used.adopt_shared(&same));
        let text = std::fs::read_to_string(used.source_path(&same)).unwrap();
        assert_eq!(kept(&text), Some(""));
        let other = project("other", "another build");
        assert!(!used.adopt_shared(&other));
        assert!(!used.source_path(&other).exists());
        let _ = std::fs::remove_file(&shared);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_calls_source_is_named_for_its_text_and_place() {
        let project = std::path::Path::new("/p");
        let path = call("3", Place::Expression).source_path(project);
        assert!(path.starts_with("/p/target/rawr/expand"));
        assert_eq!(path, call("3", Place::Expression).source_path(project));
        // An edit to the input, or the call's place, is another call.
        assert_ne!(path, call("4", Place::Expression).source_path(project));
        assert_ne!(path, call("3", Place::Statements).source_path(project));
        assert_eq!(
            call("3", Place::Expression).function(),
            "fn __rawr_expression() {\n    let _ = numerals::double!(3);\n}\n"
        );
        // Its source names the artifact it was expanded against and the
        // call, which a build of another artifact expands again.
        let source = format!(
            "{}((3) * 2)\n",
            header(&call("3 + 1", Place::Statements), "a1", &[])
        );
        assert_eq!(kept(&source), Some("((3) * 2)\n"));
        assert_eq!(
            built(&source),
            Some((call("3 + 1", Place::Statements), "a1"))
        );
        assert_eq!(kept("((3) * 2)\n"), None);
        // It names where each location call in the expansion reads: at the
        // call, or at a token of its input (#2291).
        let located = format!(
            "{}(line!(), column!())\n",
            header(&call("line!() ", Place::Expression), "a1", &[None, Some(0)])
        );
        assert_eq!(locations(&located), Some(vec![None, Some(0)]));
        assert_eq!(
            built(&located),
            Some((call("line!() ", Place::Expression), "a1"))
        );
        assert_eq!(locations(&source), Some(Vec::new()));
        assert_eq!(locations("((3) * 2)\n"), None);
    }

    #[test]
    fn a_path_through_a_hidden_segment_is_spelled_from_its_crate() {
        let spelled = Spelled::of("relay::__rawr_crate_wrap_e0faf6e3da76dada::seven!(), line!()");
        assert_eq!(spelled.text, "wrap::seven!(), line!()");
        assert_eq!(
            spelled
                .crates
                .iter()
                .map(|hidden| (hidden.name.as_str(), hidden.id.as_str()))
                .collect::<Vec<_>>(),
            [("wrap", "e0faf6e3da76dada")]
        );
        assert_eq!(spelled.through.iter().collect::<Vec<_>>(), ["relay"]);
        // `line!` is where the input as written has it.
        let at = spelled.text.find("line").unwrap();
        assert_eq!(
            spelled.original(at),
            "relay::__rawr_crate_wrap_e0faf6e3da76dada::seven!(), ".len()
        );
        assert_eq!(spelled.original(0), 0);
        assert_eq!(Spelled::of("numerals::double").text, "numerals::double");
    }
}
