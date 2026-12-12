//! The Rust paths a project's last preparation resolved beyond those its
//! program names, kept beside the project's other rawr files.
//!
//! A cold start's first round demands every prepared item, and a round
//! after one that refused some resolves the refused items' paths again
//! rather than reading a smaller API (`plain::carried_paths`). So the
//! facades its program is lowered against hold more than the program names,
//! and what the lowering keeps on disk is keyed by those facades. A later
//! start of the same program finds the refusals kept, so it names the
//! smaller demand from its first round, and it would miss all that was
//! kept. The last runner's paths answer it only once a runner was built
//! (`runner_demand`); these are kept as soon as the program is prepared.

use std::path::{Path, PathBuf};

use rawr_import_model::crate_demand;
use rawr_import_model::crate_demand::Demanded;

/// The file in the project's Rawr directory `rawr`: the digest of the
/// program's own paths, then each path resolved beyond them.
fn file(rawr: &Path) -> PathBuf {
    rawr.join("resolved-beyond")
}

/// The lines a demand file writes for `paths`, each ended by a newline.
fn lines<'a>(paths: impl Iterator<Item = &'a Demanded>) -> String {
    paths
        .map(|path| format!("{}\n", crate_demand::line(path)))
        .collect()
}

/// The digest of `own`, a program's own paths, joined.
fn digest(own: &[Demanded]) -> String {
    rawr_package::instances::digest(&lines(own.iter()))
}

/// Keep in `rawr` the paths of `resolved` that `own`, the program's own
/// paths, joined, don't cover; a preparation that resolved no more than
/// its program's own keeps none. Best effort: paths not kept leave the next
/// start to resolve its program's own.
pub(crate) fn keep(rawr: &Path, own: &[Demanded], resolved: &[Demanded]) {
    let beyond = lines(
        resolved
            .iter()
            .filter(|path| !crate_demand::covers(own, path)),
    );
    let file = file(rawr);
    if beyond.is_empty() {
        let _ = std::fs::remove_file(file);
        return;
    }
    let text = format!("{}\n{beyond}", digest(own));
    if std::fs::read(&file).is_ok_and(|held| held == text.as_bytes()) {
        return;
    }
    let temporary = file.with_extension(format!("partial.{}", std::process::id()));
    if std::fs::write(&temporary, text)
        .and_then(|()| std::fs::rename(&temporary, &file))
        .is_err()
    {
        let _ = std::fs::remove_file(&temporary);
    }
}

/// The paths `rawr` keeps for a program whose own paths are `own`, joined:
/// none when it keeps another program's, or a file it can't read.
pub(crate) fn load(rawr: &Path, own: &[Demanded]) -> Vec<Demanded> {
    let Ok(text) = std::fs::read_to_string(file(rawr)) else {
        return Vec::new();
    };
    let mut lines = text.lines();
    if lines.next() != Some(digest(own).as_str()) {
        return Vec::new();
    }
    lines
        .map(crate_demand::parse)
        .collect::<Option<_>>()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use rawr_import_model::crate_demand::{join, Demanded, Level};

    /// A cold start whose check refused `Empty::clone` resolves its path
    /// still, and the next start of the same program, which names it no
    /// more, resolves the same paths, so its facades and the keys made of
    /// them are the first start's. A program that names another path, or
    /// whose last start resolved its own paths alone, resolves its own.
    #[test]
    fn the_next_start_of_the_same_program_resolves_the_paths_the_last_did() {
        let rawr = std::env::temp_dir().join(format!("rawr-beyond-{}", std::process::id()));
        std::fs::create_dir_all(&rawr).unwrap();
        let own = vec![
            Demanded::new("handles::Empty", Level::Headers),
            Demanded::new("handles::Window", Level::Selected),
        ];
        let mut first = own.clone();
        first.push(Demanded::new("handles::Empty::clone", Level::Headers));
        join(&mut first);
        super::keep(&rawr, &own, &first);

        let mut second = own.clone();
        second.extend(super::load(&rawr, &own));
        join(&mut second);
        assert_eq!(second, first);

        let mut edited = own.clone();
        edited.push(Demanded::new("handles::Display", Level::Selected));
        join(&mut edited);
        assert!(super::load(&rawr, &edited).is_empty());

        super::keep(&rawr, &own, &own);
        assert!(super::load(&rawr, &own).is_empty());
        std::fs::remove_dir_all(&rawr).unwrap();
    }
}
