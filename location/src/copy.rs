//! Rawr's copy of a program's crate, as a message quotes it.
//!
//! A program with marked files builds from a copy rawr lays out in its
//! directory: `<target>/rawr/crate/`, `<target>/rawr/members/<path>/crate/`
//! for a workspace member (each under `<target>/rawr/projects/<name>-<key>/`
//! when the target directory is shared), and `bin/` beside either for a
//! package's native binary that runs from its library. In the copy, a marked type native
//! code holds as a trait object has a stand-in named `__Rawr<Name>`. What
//! rustc or Cargo says of the copy names the program's own files and
//! types once [`program`] maps it.

/// The prefix of a generated stand-in's name.
const STAND_IN: &str = "__Rawr";

/// `text` with each path into rawr's copy as the program's own path, as
/// Cargo writes it (relative to the workspace root), and each stand-in's
/// name as the marked type's.
#[must_use]
pub fn program(text: &str) -> String {
    names(&paths(text))
}

fn paths(text: &str) -> String {
    let mut mapped = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let end = rest.find(is_boundary).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        match program_path(word) {
            Some(path) => mapped.push_str(&path),
            None => mapped.push_str(word),
        }
        let Some(boundary) = after.chars().next() else {
            return mapped;
        };
        mapped.push(boundary);
        rest = &after[boundary.len_utf8()..];
    }
}

fn is_boundary(character: char) -> bool {
    character.is_whitespace() || matches!(character, '`' | '\'' | '"' | '(' | ')')
}

/// A path into the copy as the program's, or `None` for another path.
pub fn program_path(path: &str) -> Option<String> {
    path.match_indices("/rawr/")
        .find_map(|(at, marker)| copied(&path[at + marker.len()..]))
}

/// The program's path of `rest`, a path below rawr's directory, when it is
/// in the copy.
fn copied(rest: &str) -> Option<String> {
    // A shared target directory keeps each workspace's under
    // `projects/<name>-<key>/`.
    let rest = match rest.strip_prefix(crate::PROJECTS) {
        Some(keyed) => keyed.strip_prefix('/')?.split_once('/')?.1,
        None => rest,
    };
    let (member, rest) = match rest.strip_prefix("members/") {
        Some(member) => {
            let split = member.find("/crate/").or_else(|| member.find("/bin/"))?;
            (&member[..=split], &member[split + 1..])
        }
        None => ("", rest),
    };
    let file = rest
        .strip_prefix("crate/")
        .or_else(|| rest.strip_prefix("bin/"))?;
    Some(format!("{member}{file}"))
}

fn names(text: &str) -> String {
    let mut mapped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(STAND_IN) {
        let after = &rest[at + STAND_IN.len()..];
        let starts_word = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric() && before != '_');
        let names_type = after.chars().next().is_some_and(char::is_uppercase);
        mapped.push_str(&rest[..at]);
        if !(starts_word && names_type) {
            mapped.push_str(STAND_IN);
        }
        rest = after;
    }
    mapped.push_str(rest);
    mapped
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_copy_path_is_the_program_s() {
        assert_eq!(
            super::program("  --> /p/app/target/rawr/crate/src/badge.rs:22:15"),
            "  --> src/badge.rs:22:15"
        );
        assert_eq!(
            super::program("::: /p/ws/target/rawr/members/examples/app/crate/src/a.rs:1:2"),
            "::: examples/app/src/a.rs:1:2"
        );
        // A target directory several workspaces share.
        assert_eq!(
            super::program("--> /p/_target/rawr/projects/app-00ab/crate/src/a.rs:1:2"),
            "--> src/a.rs:1:2"
        );
        assert_eq!(
            super::program("/p/_target/rawr/projects/ws-00ab/members/tools/one/bin/src/main.rs"),
            "tools/one/src/main.rs"
        );
        assert_eq!(
            super::program("/p/_target/rawr/projects/app-00ab/store/x.rs"),
            "/p/_target/rawr/projects/app-00ab/store/x.rs"
        );
        assert_eq!(
            super::program("(/p/app/target/rawr/bin/src/main.rs)"),
            "(src/main.rs)"
        );
        assert_eq!(
            super::program("/p/app/target/rawr/crate/src/rawr/a.rs"),
            "src/rawr/a.rs"
        );
        assert_eq!(
            super::program("/home/x/.cargo/rawr/hosts/1/src/lib.rs"),
            "/home/x/.cargo/rawr/hosts/1/src/lib.rs"
        );
    }

    #[test]
    fn a_stand_in_is_the_marked_type() {
        assert_eq!(
            super::program("`crate::badge::__RawrBadgePage` and __rawr_island"),
            "`crate::badge::BadgePage` and __rawr_island"
        );
    }
}
