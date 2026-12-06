//! Each crate's wheel (D1153.10): one id per crate unit, core's Merkle key
//! of it over the project's own graph (D1126.2), with the importer's keys
//! of the same crate as its fields. The importer reads a harness graph that
//! adds rawr, so it never computes the id: it leaves its keys by package id
//! in the project's Rawr directory, and core records them under the id, so
//! the two can't drift. The stores stay where they are; a wheel names them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rawr_location::env;

use super::located::Graph;

/// Record the wheel of each package the project's root `root` reaches in
/// `graph`, the packages at `linked` linked by its runner, from the
/// project at `directory`: each wheel's fields from the importer's keys,
/// when it left them, and the project's registration with its env, which
/// names every wheel it reached and the runner's prepared set `prepared`.
/// Best effort: a wheel that can't be recorded is recorded at a later
/// start.
pub(crate) fn record(
    graph: &Graph,
    root: usize,
    linked: &BTreeSet<usize>,
    directory: &Path,
    prepared: &str,
) {
    let home = crate::manifest::script::home();
    record_in(&home, graph, root, linked, directory, prepared);
}

/// [`record`] in Rawr's home `home`. The project's registration.
fn record_in(
    home: &Path,
    graph: &Graph,
    root: usize,
    linked: &BTreeSet<usize>,
    directory: &Path,
    prepared: &str,
) -> env::Registration {
    let rawr = rawr_import::location::rawr_directory_here(directory);
    let keys = env::Keys::read(&rawr).ok().flatten();
    let mut cells = super::reach::cell::Cells::new(linked.clone(), directory, home.join("edges"));
    let wheels = reached(graph, root)
        .into_iter()
        .filter_map(|package| {
            let id = env::Id::new(&cells.wheel(graph, package))?;
            Some((id, package))
        })
        .collect::<BTreeMap<env::Id, usize>>();
    let rendered = keys.as_ref().map(env::Keys::render).unwrap_or_default();
    // A project in a local env registers in the shared registry too: the
    // rawr half is shared machine wide (D1153.10).
    let local = env::Env::with_home(directory, home).as_local().is_some();
    let registration = env::Registration::new(
        directory,
        wheels
            .iter()
            .map(|(id, package)| (id, graph.package(*package).id.as_str())),
        &digest(&rendered),
        local,
    )
    .with_prepared(prepared);
    let registry = env::Registry::new(home);
    if registry.is_registered(&registration).unwrap_or(false) {
        return registration;
    }
    // Registered before its wheels' fields are recorded, so a retirement
    // that runs meanwhile keeps them.
    let Ok(replaced) = registry.register(&registration) else {
        return registration;
    };
    let mut recorded = true;
    for (id, package) in &wheels {
        let fields = fields(id, keys.as_ref(), graph, *package);
        recorded &= env::Wheel::new(home, id).record(&fields).is_ok();
    }
    if !recorded {
        // Registered with no keys, so a later start records them again.
        let incomplete = env::Registration::new(
            directory,
            wheels
                .iter()
                .map(|(id, package)| (id, graph.package(*package).id.as_str())),
            "",
            local,
        )
        .with_prepared(prepared);
        drop(registry.register(&incomplete));
    }
    // The wheels only the replaced registration held are superseded now
    // (D986.1, D1153.6).
    if let Some(replaced) = replaced {
        let _retired = registry.retire_replaced(&replaced, &registration);
    }
    registration
}

/// The fields of the wheel `id`, the package at `package` in `graph`
/// (D1153.10): its cell key and crate name, its crate index's and
/// canonical copy's keys when it is a registry or git package, the
/// importer's keys of it, and the formats they all cover.
fn fields(id: &env::Id, keys: Option<&env::Keys>, graph: &Graph, package: usize) -> env::Fields {
    let mut fields = env::Fields::default();
    fields.insert("cell", id.as_str());
    fields.insert("name", &super::reach::cell::name(graph, package));
    let entry = graph.package(package);
    if entry.source.is_some() {
        fields.insert("index", &super::index::store::key(graph, package));
    }
    if entry.patch_source().is_some() {
        let canonical = crate::rust::canonical_tree(&entry.copy_root());
        if let Some(name) = canonical.file_name() {
            fields.insert("canonical", &name.to_string_lossy());
        }
    }
    for (kind, key) in keys.into_iter().flat_map(|keys| keys.of(&entry.id)) {
        fields.insert(kind.as_str(), key);
    }
    let formats = [
        ("protocol", rawr_import::extract::PROTOCOL),
        ("cell", super::reach::cell::FORMAT),
        ("index", super::index::store::FORMAT),
        ("canonical", super::canonical::FORMAT),
    ];
    for (name, format) in formats {
        fields.insert("format", &format!("{name} {format}"));
    }
    for (name, format) in keys.into_iter().flat_map(env::Keys::formats) {
        fields.insert("format", &format!("{name} {format}"));
    }
    fields
}

/// The packages `root` reaches in `graph` through its dependencies, itself
/// left out: the program has no wheel.
fn reached(graph: &Graph, root: usize) -> BTreeSet<usize> {
    let mut reached = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(package) = pending.pop() {
        for (_, dependency) in graph.dependencies_of(package) {
            if dependency != root && reached.insert(dependency) {
                pending.push(dependency);
            }
        }
    }
    reached
}

/// A digest of `text`, which names the keys a registration recorded.
fn digest(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(text.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use rawr_location::env;

    use super::super::located;

    /// A project at `root/name` whose one dependency is the path package
    /// `root/shared`, with `config` as its Cargo config.
    fn project(root: &Path, name: &str, config: &str) -> PathBuf {
        let project = root.join(name);
        fs::create_dir_all(project.join("src")).unwrap();
        fs::create_dir_all(project.join(".cargo")).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\nshared = {{ path = \"../shared\" }}\n\n[workspace]\n"
            ),
        )
        .unwrap();
        fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(project.join(".cargo/config.toml"), config).unwrap();
        project
    }

    /// The wheels `project` reaches, recorded in `home` after the importer
    /// left `keys` for its dependency `shared`.
    fn recorded(home: &Path, project: &Path, shared: &str) -> Vec<String> {
        let rawr = rawr_import::location::rawr_directory_here(project);
        let mut keys = env::Keys::default();
        keys.set_format("protocol", "1");
        keys.insert(shared, env::Kind::Extraction, "table");
        keys.insert(shared, env::Kind::Records, "shared-entry");
        keys.write(&rawr).unwrap();
        let graph = located::graph(&project.join("Cargo.toml")).expect("cargo metadata");
        let root = graph.root_package().unwrap();
        let registration = super::record_in(home, &graph, root, &BTreeSet::new(), project, "00");
        let wheels = registration.wheels();
        wheels.map(|(id, _)| id.as_str().to_owned()).collect()
    }

    /// A scratch directory named for `test` holding the path package
    /// `shared`, and that package's Cargo id.
    fn scratch(test: &str) -> (PathBuf, String) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-wheel-{test}-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(root.join("shared/src")).unwrap();
        fs::write(
            root.join("shared/Cargo.toml"),
            "[package]\nname = \"shared\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(root.join("shared/src/lib.rs"), "pub fn one() -> u8 { 1 }\n").unwrap();
        let shared = format!(
            "path+file://{}#0.1.0",
            fs::canonicalize(root.join("shared")).unwrap().display()
        );
        (root, shared)
    }

    /// An edit of a path package gives it another wheel: the project's
    /// registration is rewritten, and the wheel it no longer reaches goes
    /// with its cells, as no other project reaches it.
    #[test]
    fn a_rewritten_registration_retires_the_superseded_wheel_and_its_cells() {
        let (root, shared) = scratch("rewrite");
        let home = root.join("home");
        let app = project(&root, "app", "");
        let before = recorded(&home, &app, &shared);
        let id = env::Id::new(&before[0]).unwrap();
        let cells = env::Wheel::new(&home, &id).fields().unwrap().entries(&home);
        for entry in &cells {
            let path = entry.path();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if path.extension().is_some() {
                fs::write(path, b"cell").unwrap();
            } else {
                fs::create_dir_all(path).unwrap();
            }
        }
        fs::write(root.join("shared/src/lib.rs"), "pub fn two() -> u8 { 2 }\n").unwrap();
        let after = recorded(&home, &app, &shared);
        assert_eq!(after.len(), 1);
        assert_ne!(after, before);
        let wheels = fs::read_dir(home.join("wheels"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect::<Vec<_>>();
        assert_eq!(wheels, after);
        // Its edges and calls went; its table is the new wheel's too.
        let left = cells.iter().filter(|entry| entry.path().exists());
        assert_eq!(left.count(), 2, "{cells:#?}");
        drop(fs::remove_dir_all(&root));
    }

    /// A project in a local env registers the wheels it reached in the
    /// shared registry, as a global one does (D1153.10).
    #[test]
    fn a_project_in_a_local_env_registers_in_the_shared_registry() {
        let (root, shared) = scratch("local");
        let home = root.join("home");
        let local = project(&root, "local", "");
        fs::create_dir_all(local.join(".renv")).unwrap();
        let global = project(&root, "global", "");
        let wheels = recorded(&home, &local, &shared);
        assert_eq!(wheels.len(), 1, "{wheels:?}");
        assert_eq!(recorded(&home, &global, &shared), wheels);
        let users = home.join("envs/global/users");
        let mut envs = fs::read_dir(&users)
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .map(|text| {
                assert!(text.contains(&format!("wheel\t{}\t{shared}", wheels[0])));
                text.lines()
                    .find(|line| line.starts_with("env\t"))
                    .unwrap()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        envs.sort();
        assert_eq!(envs, ["env\tglobal", "env\tlocal"]);
        drop(fs::remove_dir_all(&root));
    }

    #[test]
    fn projects_on_one_graph_share_wheel_ids_and_a_flag_or_target_makes_another() {
        let (root, shared) = scratch("share");
        let home = root.join("home");
        let a = recorded(&home, &project(&root, "a", ""), &shared);
        assert_eq!(a.len(), 1, "a reaches its one dependency: {a:?}");
        let id = env::Id::new(&a[0]).unwrap();
        let after_a = env::Wheel::new(&home, &id).fields().unwrap();
        let b = recorded(&home, &project(&root, "b", ""), &shared);
        assert_eq!(a, b);
        // b's fields are a's: recording them added none.
        assert_eq!(env::Wheel::new(&home, &id).fields().unwrap(), after_a);
        let flagged = recorded(
            &home,
            &project(
                &root,
                "flagged",
                "[build]\nrustflags = [\"--cfg\", \"wheel_test\"]\n",
            ),
            &shared,
        );
        let targeted = recorded(
            &home,
            &project(
                &root,
                "targeted",
                "[build]\ntarget = \"wasm32-unknown-unknown\"\n",
            ),
            &shared,
        );
        assert_ne!(flagged, a);
        assert_ne!(targeted, a);
        assert_ne!(targeted, flagged);
        let fields = after_a;
        let named = |name: &str| {
            fields
                .iter()
                .filter(|(field, _)| *field == name)
                .map(|(_, value)| value.to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(named("cell"), [a[0].clone()]);
        assert_eq!(named("extraction"), ["table"]);
        assert_eq!(named("records"), ["shared-entry"]);
        assert!(named("format").contains(&"protocol 1".to_owned()));
        assert_eq!(named("name"), ["shared"]);
        // A path package has no shared index or canonical copy: its fields
        // name its cells, and its table under each protocol they cover.
        let entries = fields.entries(&home);
        assert_eq!(entries.len(), 4, "{entries:#?}");
        let protocol = rawr_import::extract::PROTOCOL;
        for path in [
            format!("edges/shared-{}.edges", a[0]),
            format!("calls/shared-{}.calls", a[0]),
            format!("formats/{protocol}/bindings/table"),
            "formats/1/bindings/table".to_owned(),
        ] {
            let path = home.join(path);
            assert!(entries.iter().any(|entry| entry.path() == path), "{path:?}");
        }
        drop(fs::remove_dir_all(&root));
    }
}
