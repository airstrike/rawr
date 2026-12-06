//! The remembered demand's file, `cache/demand` in a project's Rawr
//! directory ([`crate::location::rawr_directory`]).

use std::path::{Path, PathBuf};

use rawr_import_model::crate_demand::{join, line, parse, Demanded};

fn file(rawr: &Path) -> PathBuf {
    rawr.join("cache/demand")
}

/// The remembered demand, joined; empty when the file is missing or malformed.
#[must_use]
pub fn load(project: &Path) -> Vec<Demanded> {
    load_in(&rawr_location::rawr_directory_here(project))
}

/// [`load`] for the project whose Rawr directory is `rawr`.
#[must_use]
pub fn load_in(rawr: &Path) -> Vec<Demanded> {
    load_file(&file(rawr))
}

/// The demand the file at `file` keeps, joined; empty when it is missing
/// or malformed.
#[must_use]
pub fn load_file(file: &Path) -> Vec<Demanded> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for line in text.lines() {
        let Some(demanded) = parse(line) else {
            return Vec::new();
        };
        paths.push(demanded);
    }
    join(&mut paths);
    paths
}

/// Replace the remembered demand with `paths`, joined, written atomically.
/// A write failure only costs the next preparation one rediscovery.
pub fn store(project: &Path, paths: &[Demanded]) {
    store_in(&rawr_location::rawr_directory_here(project), paths);
}

/// [`store`] for the project whose Rawr directory is `rawr`.
pub fn store_in(rawr: &Path, paths: &[Demanded]) {
    store_file(&file(rawr), paths);
}

/// Keep `paths`, joined, in the file at `file`, written atomically.
pub fn store_file(file: &Path, paths: &[Demanded]) {
    let mut joined = paths.to_vec();
    join(&mut joined);
    let temporary = file.with_extension(format!("partial.{}", std::process::id()));
    let mut text = String::new();
    for demanded in &joined {
        text.push_str(&line(demanded));
        text.push('\n');
    }
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temporary, text))
        .and_then(|()| std::fs::rename(&temporary, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}
