//! The pipeline's runs of rustc's expansion: the basis a resolution's
//! build gives, and one driver run over the small crate of a program's
//! derived items or of its crates' macro calls, whose expansions come back
//! as source text the vocabulary's `expand` keeps.

use std::path::Path;

use rawr_import_vocabulary::expand::call::{self, Call};
use rawr_import_vocabulary::expand::{self, request, Basis, Item};

/// The basis an expansion against `expansion`'s build runs against.
pub(crate) fn basis(expansion: &crate::extract::plan::Expansion) -> Basis {
    Basis {
        selected_target: expansion.selected_target.clone(),
        dependency_directories: expansion.dependency_directories.clone(),
        externs: expansion.externs.clone(),
    }
}

/// The basis of `request`'s resolution, which builds the project's
/// dependencies with the pinned nightly as the metadata probe does.
pub fn capture(
    request: crate::cargo::Request,
    lane: &mut crate::cargo::Lane,
    native: &crate::process::Native,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<Basis> {
    let resolution = request.resolve(lane, native, limits)?;
    resolution
        .expansion()
        .map(basis)
        .ok_or_else(|| crate::Error::Request {
            reason: "the resolution built no crate a derive may come from".into(),
        })
}

/// rustc's expansion of each of `items`, in order, through `native`'s
/// driver, which expands them all in one run.
pub fn items(
    items: &[Item],
    basis: &Basis,
    edition: &str,
    directory: &Path,
    native: &crate::process::Native,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<Vec<request::Expanded>> {
    let items = items.iter().collect::<Vec<_>>();
    run(&items, basis, edition, directory, native, limits)
}

/// rustc's expansion of each of `items`, in order, from one driver run over
/// the small crate of them all.
fn run(
    items: &[&Item],
    basis: &Basis,
    edition: &str,
    directory: &Path,
    native: &crate::process::Native,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<Vec<request::Expanded>> {
    let (text, spans) = crate_source(items);
    let roots = items
        .iter()
        .flat_map(|item| &item.derives)
        .map(|(_, path)| path.split("::").next().unwrap_or_default())
        .collect::<std::collections::BTreeSet<_>>();
    let expanded = drive(
        &text,
        &roots,
        &[],
        basis,
        edition,
        directory,
        native,
        limits,
    )?;
    Ok(split(expanded, items, &spans))
}

/// rustc's expansion of the small crate `text`, whose macros come from the
/// crates `roots` names and the crates `hidden` the program reaches only
/// through another's hidden segment, in one driver run in a directory of
/// its own under `directory`.
#[allow(clippy::too_many_arguments, reason = "each is one input of the run")]
fn drive(
    text: &str,
    roots: &std::collections::BTreeSet<&str>,
    hidden: &[request::Hidden],
    basis: &Basis,
    edition: &str,
    directory: &Path,
    native: &crate::process::Native,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<request::Expanded> {
    use crate::process::{Command, Program, ToolPaths as _};
    let protocol = crate::extract::protocol::SCHEMA;
    let io = |operation: &'static str, path: &Path| {
        let path = path.to_path_buf();
        move |source| crate::Error::Io {
            operation,
            path,
            source,
        }
    };
    let work = directory.join(format!(".expand.{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(io("create the expansion directory", &work))?;
    let source_path = work.join("lib.rs");
    std::fs::write(&source_path, text).map_err(io("write the expansion source", &source_path))?;
    let request = request::Request {
        protocol,
        edition: edition.to_owned(),
        selected_target: basis.selected_target.to_string(),
        dependency_directories: basis
            .dependency_directories
            .iter()
            .map(|directory| directory.display().to_string())
            .collect(),
        externs: basis
            .externs
            .iter()
            .filter(|(alias, ..)| roots.contains(alias.as_ref()))
            .map(|(alias, path, _)| request::Extern {
                alias: alias.to_string(),
                path: path.to_string(),
            })
            .collect(),
        crates: hidden.to_vec(),
        source: source_path.display().to_string(),
    };
    let request_path = work.join("request.json");
    let bytes = serde_json::to_vec(&request).map_err(|error| crate::Error::Request {
        reason: error.to_string().into(),
    })?;
    std::fs::write(&request_path, bytes)
        .map_err(io("write the expansion request", &request_path))?;
    let out = work.join("expanded.json");
    let production = native.production();
    let command = Command::expand(
        vec![
            "--expand".into(),
            production.rustc().as_os_str().to_owned(),
            request_path.as_os_str().to_owned(),
            out.as_os_str().to_owned(),
        ],
        work.clone(),
        crate::process::driver_library(production.rustc(), &[])
            .into_iter()
            .collect(),
    );
    let ran = crate::process::Launcher::run(&production, &command, limits.process_limits());
    let expanded = ran
        .and_then(|output| output.checked(Program::Driver))
        .and_then(|_| {
            let bytes = std::fs::read(&out).map_err(io("read the expansion", &out))?;
            serde_json::from_slice::<request::Expanded>(&bytes).map_err(|error| {
                crate::Error::Request {
                    reason: format!("the driver's expansion: {error}").into(),
                }
            })
        });
    let _ = std::fs::remove_dir_all(&work);
    expanded
}

/// Expand each of `calls` of the program at `project` against `basis` in
/// one driver run, keeping each expansion where the program's next load
/// reads it, under the artifact of its macro's crate.
pub fn calls(
    calls: &[Call],
    project: &Path,
    basis: &Basis,
    edition: &str,
    native: &crate::process::Native,
    limits: &rawr_import_vocabulary::limits::Limits,
) -> crate::Result<()> {
    let directory = expand::directory(project);
    let offset = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    let mut text = "\n".repeat(call::FIRST_LINE - 1);
    // Each call's module, where its input starts and the input as rustc
    // reads it, which names a crate the program reaches through another's
    // hidden segment from that crate's root (#2290).
    let mut modules = Vec::with_capacity(calls.len());
    let mut roots = std::collections::BTreeSet::new();
    let mut hidden = std::collections::BTreeSet::new();
    for (index, call) in calls.iter().enumerate() {
        let path = call::Spelled::of(&call.path);
        let input = call::Spelled::of(&call.input);
        let spelled = Call {
            path: path.text().to_owned(),
            input: input.text().to_owned(),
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
        roots.insert(
            path.text()
                .split("::")
                .next()
                .unwrap_or_default()
                .to_owned(),
        );
        roots.extend(path.through().iter().cloned());
        roots.extend(input.through().iter().cloned());
        hidden.extend(path.crates().iter().cloned());
        hidden.extend(input.crates().iter().cloned());
        modules.push((module, offset(start), input));
    }
    let roots = roots.iter().map(String::as_str).collect();
    let hidden = hidden.into_iter().collect::<Vec<_>>();
    let expanded = drive(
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
        let length = offset(input.text().len());
        let locations = called
            .locations
            .iter()
            .map(|&at| {
                let within = at.checked_sub(start).filter(|&within| within < length)?;
                u32::try_from(input.original(usize::try_from(within).ok()?)).ok()
            })
            .collect::<Vec<_>>();
        let mut source = call::header(call, artifact, &locations);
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
        let shared = crate::host::cargo_home()
            .ok()
            .and_then(|cargo| call.shared_path(&rawr_location::env::home_in(&cargo), artifact));
        if let Some(shared) = shared {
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

/// The small crate of `items`: each item's [`source`] in a module of its
/// own, so two items' `use`s never meet, and the bytes each module spans,
/// in which the driver reports its derives' items.
fn crate_source(items: &[&Item]) -> (String, Vec<std::ops::Range<u32>>) {
    let mut text = String::new();
    let mut spans = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let start = text.len();
        text.push_str(&format!("mod __rawr_expand_{index} {{\n"));
        text.push_str(&expand::source(item));
        text.push_str("}\n");
        let offset = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
        spans.push(offset(start)..offset(text.len()));
    }
    (text, spans)
}

/// The driver's expansion of the small crate of `items` as each item's own:
/// the derives reported in the bytes its module `spans`. std's own derives
/// (`Debug`, `Clone`) expand in the small crate too; only the crates'
/// derives an item names are its expansion here.
fn split(
    expanded: request::Expanded,
    items: &[&Item],
    spans: &[std::ops::Range<u32>],
) -> Vec<request::Expanded> {
    let mut each = items
        .iter()
        .map(|_| request::Expanded {
            protocol: expanded.protocol,
            expansions: Vec::new(),
            calls: Vec::new(),
        })
        .collect::<Vec<_>>();
    for expansion in expanded.expansions {
        let Some(index) = spans.iter().position(|span| span.contains(&expansion.at)) else {
            continue;
        };
        let named = items[index].derives.iter().any(|(written, _)| {
            expand::macro_name(written) == expand::macro_name(&expansion.derive)
        });
        if named {
            each[index].expansions.push(expansion);
        }
    }
    each
}

#[cfg(test)]
mod tests {
    use super::{crate_source, split};
    use rawr_import_vocabulary::expand::{request, Item};

    #[test]
    fn every_item_expands_in_one_crate_and_each_takes_its_own_derives() {
        let loaded = Item {
            path: "app::Shape".to_owned(),
            text: "#[derive(Load)]\nenum Shape { Dot }".to_owned(),
            derives: vec![("Load".to_owned(), "serde::Deserialize".to_owned())],
        };
        let task = Item {
            path: "Task".to_owned(),
            text: "#[derive(Debug, Serialize)]\nstruct Task { done: bool }".to_owned(),
            derives: vec![("Serialize".to_owned(), "serde::Serialize".to_owned())],
        };
        let items = [&task, &loaded];
        let (text, spans) = crate_source(&items);
        // Each item's `use`s are its module's own.
        assert!(text.starts_with(
            "mod __rawr_expand_0 {\n#[allow(unused_imports)]\nuse serde::Serialize as Serialize;\n"
        ));
        assert!(text.contains(
            "mod __rawr_expand_1 {\n#[allow(unused_imports)]\nuse serde::Deserialize as Load;\n"
        ));
        let at = |needle: &str| u32::try_from(text.find(needle).unwrap()).unwrap();
        let expansion = |derive: &str, at: u32| request::Expansion {
            derive: derive.to_owned(),
            at,
            items: vec![format!("impl {derive} {at}")],
            helpers: Vec::new(),
        };
        let expanded = request::Expanded {
            protocol: 53,
            expansions: vec![
                expansion("Debug", at("Debug")),
                expansion("Serialize", at("Serialize)]")),
                // rustc names an expansion by the name the item writes.
                expansion("Load", at("Load)]")),
            ],
            calls: Vec::new(),
        };
        let each = split(expanded, &items, &spans);
        let derives = |index: usize| {
            each[index]
                .expansions
                .iter()
                .map(|expansion| expansion.derive.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(derives(0), ["Serialize"]);
        assert_eq!(derives(1), ["Load"]);
        assert!(each.iter().all(|one| one.protocol == 53));
    }
}
