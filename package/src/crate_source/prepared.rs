//! The concrete items the runner is prepared with from a program's first
//! start (D1120.5): each one a generic body of a linked crate (`linked`)
//! names, so a later save that runs such a body from source finds its
//! native callees already in the runner. A crate module's program module
//! binds only these (`bound::functions`), never every concrete item it
//! holds.
//!
//! The set is a function of the linked crates' configuration, computed
//! once and kept under rawr's home ([`key`]), so every project with the
//! same configuration shares it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::index::scope::Crates;
use super::interpreted::Program;
use super::linked::Linked;
use super::reach::Reach;
use super::Prepared;
use rawr_runtime::ImmutableString;

/// The function that gives the first opaque type at `opaque`, a path
/// rustc names it by (`iced_core::layout::{impl#0}::iter::{opaque#0}`), in
/// one of the packages `within`: its package, its module's path there and
/// its name, `impl#0::iter` for an impl's member.
fn producer_of(
    graph: &super::located::Graph,
    within: &BTreeSet<usize>,
    opaque: &str,
) -> Option<(usize, Vec<String>, String)> {
    let function = opaque.strip_suffix("::{opaque#0}")?;
    let mut segments = function.split("::").collect::<Vec<_>>();
    let krate = segments.first().copied()?;
    let package = within.iter().copied().find(|index| {
        graph
            .library(*index)
            .is_some_and(|(library, _)| library == krate)
    })?;
    let name = segments.pop()?;
    let (module, name) = match segments.last().and_then(|last| {
        last.strip_prefix("{impl#")?
            .strip_suffix('}')?
            .parse::<usize>()
            .ok()
    }) {
        Some(at) => (
            &segments[1..segments.len() - 1],
            format!("impl#{at}::{name}"),
        ),
        None => (&segments[1..], name.to_owned()),
    };
    if module
        .iter()
        .chain([&name.as_str()])
        .any(|segment| segment.contains('{'))
    {
        return None;
    }
    Some((
        package,
        module.iter().map(|segment| (*segment).to_owned()).collect(),
        name,
    ))
}

/// Whether `item` is a concrete trait impl's member reached only with its
/// whole impl, of a type that isn't among `seeds`, the types the direct
/// dependencies make nameable: such a type brings only the members a text
/// or a record names (D1158.2).
fn tail_join(item: &super::reach::Reached, seeds: &BTreeSet<super::index::scope::ItemId>) -> bool {
    item.trait_impl == Some(super::reach::TraitImpl::Other)
        && item.joined
        && item.self_type.is_some_and(|ty| !seeds.contains(&ty))
}

/// Whether `item` is a method of a trait impl that writes its trait
/// through a path, as `impl core::Renderer for Renderer<A, B>` does,
/// reached only with its whole impl: no text, record or seed names the
/// member itself, as none names `Compositor::configure_surface`. The floor
/// holds what crate bodies touch (D1157), and a type reached whole brings
/// only what a record names of such methods (D1158.2), as the recorded
/// `fill_quad` is; any other is no binding of the set (#2698). A method is
/// what its signature's receiver says (`Member::receiver`).
fn unrecorded_pathed_method(item: &super::reach::Reached) -> bool {
    item.trait_impl == Some(super::reach::TraitImpl::Other)
        && item.joined
        && item.pathed_trait
        && item.receiver
}

/// The format of a prepared set's file, which [`key`] covers. Format 10
/// seeds every item the direct dependencies make nameable (D1127.5),
/// format 11 refuses a binding's miss only after its demand (D1127.3), and
/// format 12 keeps each module's other spellings (D1123.1), format 13
/// spells them from the crates named by a hidden dependency too, format
/// 14 spells each module above a prepared one, format 15 reaches a
/// typed method call's members whether its type is reached or not, and
/// format 16 keeps each module the walk reaches a from-source body in,
/// with what a check includes with each such body (D1130.1), and format
/// 17 keeps each generic impl at each instance the configuration fixes
/// (D1130.2), format 18 each crate trait's object, and no std trait's
/// impl at an instance, format 19 an impl whose self type takes its own
/// defaults (`impl Size`), format 20 no trait object's plan, format 21
/// each crate trait's object again, whose stand-in spells a `Cow<'_,
/// str>` output as the trait does, format 22 none, and format 23 each
/// again, since a call whose text output borrows the object opens no
/// frame. Format 24 joined a std trait's impl at a fixed instance, as
/// `From<(T, T)>`, format 25 no longer did, since a non-`Send` future it
/// gives, as js-sys's `JsFuture::from`, failed the runner build, and
/// format 26 joins it again, since such a future fails alone (D1133).
/// Format 27 is kept only once every linked crate's cell of calls is
/// there, after the authoritative build that writes them (D1132.1), and
/// format 28 the same, since a set of 27 was kept before any cell was
/// written. Format 29 keeps each generic member of a trait impl at a
/// fixed instance at the arguments its crates' recorded calls fix
/// (D1131.2), on an instance's line keyed by its `impl#N::name`, and
/// format 30 names a type of a private module by its crate root's
/// re-export. Format 31 includes with a from-source body each import its
/// paths pass through in another module (`Crates::imports_on`), and
/// format 32 plans each opaque type a recorded call makes a member call
/// on (D1131.3), and format 33 only in a module the set binds already.
/// Format 34 binds no method of a lifetime-only impl but its plans'.
/// Format 35 reads a function that only returns `impl Trait` as concrete,
/// and format 36 names a generic item of a module no other crate can name
/// by its canonical copy's registry, which D1197.7 retired. Format 41 keeps a crate root as a
/// shell an instance fills, as any other module with a from-source body.
/// Format 42 keeps a type's impls apart from its typed edges and marks
/// each item whose use has no native form (D1137.1). Format 43 binds what
/// a generic body reaches in a crate the program doesn't link, by its
/// library's name. Format 44 runs a private type only from-source code
/// holds from source with it (D1143.1). Format 45 binds the inherent
/// members of a reached type of a crate the walk doesn't read. Format 46
/// fixes no instance at a private type that runs from source (D1143.2).
/// Format 47 spells each module through the crates a linked crate
/// depends on, as its body run from source names them. Format 48 keys
/// the set by the project's rustflags and profile flags (D1153.7). Format
/// 49 keys it by the target Cargo builds for, never the host, and by each
/// package's own profile flags, as its package overrides set them. Format
/// 50 binds the structural rows of each type a crate body touches and of
/// each public field and variant of the concrete types it binds (D1157.2).
/// Format 51 holds each inherent impl's member a recorded call names at
/// the instance and own arguments the call fixes (D1157.2), and format 52
/// each item's route through another module's re-export (D1152.5).
/// Format 53 joins a concrete trait impl whole only for a type the
/// direct dependencies make nameable, and keeps each such type's derives
/// with its module (D1158.2).
/// Format 54 holds where the build binds each from-source item
/// (`Inclusion::bound`), and format 55 each route whose item runs from
/// source, with that item's module and name (`Prepared::sourced`), and
/// format 56 each opened module's `use` of a function the build binds only
/// once a seed includes it. Format 57 marks each from-source type alias,
/// which a round's closure includes with the body that names it (D1152.5).
/// Format 58 leaves out each method of a trait impl that writes its trait
/// through a path and that no record names (`unrecorded_pathed_method`).
/// Format 59 fixes no instance at a recorded argument that names its
/// caller's parameter (`Walk::recorded`). Format 60 fixes the runner's
/// class at a field touch's parameter its caller's inherent impl of the
/// touched type leaves free (`reach::fixed::Fixed::Class`, D1159.3).
/// Format 61 binds a private field's copy beside its accessors, and 62
/// only where the check proves the field `Copy`. Format 63 binds a touched
/// private field's read, borrows and store as one place, through the token
/// its copy mints (D1193.3), and 64 none of a field that holds the class
/// by value (#707). Format 65 binds that field's place at the class too
/// (#2791). Format 66 binds no private field, no private method and no
/// type's id export, with no copy of a crate to reach them (D1197.7).
/// Format 67 binds a touched private field's read, borrows and store as
/// one place again, which the runner reaches at the offset rustc recorded
/// (D1197.3), and 68 a concrete struct's too. Format 69 binds it at the
/// class too, whose layout the runner's root records (#2808). Format 70
/// names a touched type by the path the build binds it at, and binds a
/// touched public field of a generic struct as one place too (#2789).
/// Format 71 binds a literal a crate body writes of a concrete struct
/// with a private field, as iced_core's `Tag(TypeId)` (#2764). Format 74
/// binds what a concrete body no other crate reaches touches, as
/// iced_core's `Receipt::new` writes `Receipt(Rc::new(()))` (#2810).
/// Format 75 holds each concrete trait impl's member a recorded call of
/// its trait's member names at the impl's types, a provided comparison
/// through the member the impl writes (`Walk::called_trait_members`).
/// Format 77
/// binds any member a trait provides that a record names, at the trait's
/// declaration of it (`bound::PROVIDED`), and 78 a unit struct's literal.
/// Format 79 binds a generic type a touch fixes at a type of std's crates,
/// as iced_core's `InputMethod<String>` (`Fixed::Std`), and 80 each
/// recorded call a trait impl's body makes at its trait's arguments
/// (`Prepared::held_calls`). Format 81 binds a member that lends a type at
/// `'static` mutably, as iced_wgpu's `configure_surface` takes `&mut
/// wgpu::Surface<'static>`, which the adapter writes at `'static`. Format
/// 82 binds a touched literal of a struct with a lifetime parameter, as
/// iced_core's `input::Layout<'a>`, at that lifetime. Format 83 binds
/// each field a struct literal's `..base` reads, as iced_widget's
/// `core::Text { .., ..arrow }` reads `Text<String>`'s. Format 84 binds a
/// recorded trait call at a type no item of the crate index declares,
/// through the trait (`bound::TRAITED`), as `bitflags!`'s `Modifiers`.
/// Format 85 binds a recorded trait call whose `Self` is an associated
/// type of the caller's parameter at each concrete type an impl gives it,
/// as iced_core's `Input<R>::update` calls `Editor::cursor` at `<R as
/// text::Renderer>::Editor`, which iced_wgpu's renderer gives as
/// iced_graphics' `text::Editor` (`Walk::called_trait_members`). Format 86
/// fixes the class at a match's, a variant's or a construction's touch too,
/// and at a parameter every trait impl of the touched type that writes the
/// caller leaves free, and binds a public member's row there, as iced_widget's
/// private `Action::perform` matches `Action<Message>` at the program's
/// `Message` (D1157.2). Format 87 binds a recorded trait call at a
/// primitive the trait's crate implements it for, as iced_core calls
/// unicode_segmentation's `graphemes` at `str`, and a provided member at a
/// concrete type through the members its impl writes, as `Iterator::map`
/// steps `next`. Format 88 binds no struct's public field at the class,
/// which the generator reads as a copy where the class isn't `Copy`, as
/// euclid's `Rect<T, U>::origin`, and fixes the class at no construction.
/// Format 89 binds a trait impl's members of a type at the impl's
/// lifetimes, as unicode_segmentation's `impl<'a> Iterator for
/// Graphemes<'a>` gives `next`. Format 90 binds an impl a recorded call
/// fixes in its crate's module where no body of that crate runs from
/// source, as unicode_segmentation's impl for `str` that iced_core calls.
/// Format 91 binds the fields an inherent method touches at its impl's
/// parameters at each instance the floor holds that impl at, as the
/// private `secure` iced_core's `Input::update` borrows. Format 92 binds
/// none of those of a type with a lifetime parameter, as iced_core's
/// `Span<'a, Link>`, which a row names at no lifetime. Format 93 holds
/// each field the methods of a held call's impl touch beside the call,
/// as `Input::update` borrows `secure` where iced_widget's `TextInput`
/// calls `Input::new` at the program's renderer (`Walk::held_fields`).
/// Format 94 holds the rows a function makes at a generic parameter of
/// its own that nothing bounds at the class, as iced_core's
/// `Input::update<Message>` matches `editor::Update<Message>`. Format 95
/// drops the refusals a set kept from checks that refused each derived
/// `PartialEq` binding, and with it its type's variant rows, as iced_core's
/// `clipboard::Kind`. Format 96 holds a `#[non_exhaustive]` enum's
/// variant rows, as `clipboard::Kind`'s. Format 97 holds a struct's
/// field borrows at its own lifetimes, as `editor::Line<'a>`'s. Format
/// 98 binds a recorded call of a member of the type's own impl at a type
/// no item of the crate index declares (`bound::INHERENT`), as
/// `bitflags!`'s `Modifiers::shift`. Format 99 binds an item of a module
/// no other crate names at its nearest nameable ancestor's re-export
/// ([`bound_at`]), so a held call holds iced_core's `overlay::Element::
/// new`, which `overlay` re-exports from its private `element`. Format
/// 100 binds a recorded call of a free generic function at fixed types
/// (`bound::CALLED`), as iced_widget's `log::trace!` calls log's
/// `__private_api::log` at `[(), GlobalLogger]`. Format 101 leaves out a
/// set naming a type of a crate the callee's crate doesn't depend on.
/// Format 102 binds a function that takes a `&'static str`, as iced_core's
/// `Font::new`.
/// Format 103 holds a std trait's impl for a primitive in the crate of
/// an item among the trait's arguments, as iced_core's `impl From<Pixels>
/// for f32`. Format 104 links a path package behind another crate
/// (`linked`). Format 105 binds a generic type a touch fixes at `&str`
/// (`Fixed::Str`), as iced_core's `InputMethod<&str>`, and each touch the
/// type's own methods make at each instance a touch fixes
/// (`Reach::touched_where_built`). Format 106 holds a type a field of such
/// an instance names at the instance's own arguments there too, as
/// iced_core's `Preedit<&str>`. Format 107 holds each type a crate's body
/// coerces a borrow of to a crate trait's object (`Prepared::objected`), as
/// iced_widget's `ComboBox` lends its `text::Input` as a `&mut dyn
/// Focusable`. Format 108 binds a trait's member called at a parameter of
/// its caller's own at each type the trait's members are called at through
/// an associated type, and one whose output borrows its receiver, as the
/// helpers nested in iced_core's `Input::update` call `Editor::perform` and
/// `Editor::line`. Format 109 binds a recorded call of a type's own member
/// at the class, at an associated type and at a closure slot among the
/// member's own arguments, as `Input::update` calls `editor::State::update`.
const FORMAT: u32 = 109;

/// Where each linked crate's cell of calls is kept, under rawr's home
/// (D1132.2).
pub(crate) fn calls_store() -> std::path::PathBuf {
    crate::manifest::script::home().join("calls")
}

/// Each linked package of `graph`, whose program's package is `root`, by
/// its index, and the program's path to its root: the name the program
/// writes it by, else its library's.
pub(super) fn linked_roots(
    graph: &super::located::Graph,
    root: usize,
    linked: &Linked,
) -> (BTreeSet<usize>, BTreeMap<usize, ImmutableString>) {
    let mut within = BTreeSet::new();
    let mut roots = BTreeMap::new();
    for (name, index) in graph.dependencies_of(root) {
        if graph.package(index).source.is_none()
            && linked
                .path
                .iter()
                .any(|alias| alias.replace('-', "_") == name)
        {
            within.insert(index);
            roots.insert(index, ImmutableString::from(name));
        }
    }
    for id in &linked.trees {
        if let Some(index) = graph.index_of(id)
            && let Some((library, _)) = graph.library(index)
        {
            within.insert(index);
            roots
                .entry(index)
                .or_insert_with(|| ImmutableString::from(library));
        }
    }
    (within, roots)
}

/// The items the runner of `program`, whose linked crates are `linked`, is
/// prepared with: read from rawr's home when this configuration's set is
/// there, else computed and kept there.
pub(crate) fn prepared(program: &Program, linked: &Linked) -> Arc<Prepared> {
    if linked.path.is_empty() && linked.trees.is_empty() {
        return Arc::default();
    }
    let Some(graph) = super::located::graph(program.manifest()) else {
        return Arc::default();
    };
    let Some(root) = graph.root_package() else {
        return Arc::default();
    };
    let (within, mut roots) = linked_roots(&graph, root, linked);
    let directory = program.manifest().parent().unwrap_or(Path::new("."));
    let prepared_key = key(&graph, &within, directory);
    super::wheel::record(&graph, root, &within, directory, &prepared_key);
    let file = crate::manifest::script::home()
        .join("prepared")
        .join(&prepared_key);
    let refusals = refusals_of(&file);
    let mut cells = super::reach::cell::Cells::new(
        within.clone(),
        directory,
        crate::manifest::script::home().join("edges"),
    );
    // Each linked crate's cell of calls, by the same key as its cell of
    // rows (D1132.2): one missing is named to the authoritative build,
    // whose check writes it.
    let store = calls_store();
    let calls = within
        .iter()
        .map(|&package| (package, cells.named(&graph, package, &store, "calls")))
        .collect::<Vec<_>>();
    let missing = calls
        .iter()
        .filter(|(_, file)| !file.is_file())
        .map(|(package, file)| (graph.package(*package).directory.clone(), file.clone()))
        .collect::<Vec<_>>();
    if let Some(kept) = kept(&missing_kept(&file, &missing), &refusals, &missing) {
        return kept;
    }
    let started = rawr_runtime::Instant::now();
    let Some(crates) = Crates::new(graph.clone(), &program.modules(), None) else {
        return Arc::default();
    };
    // The rows of each cell of calls there fix the generic members of the
    // impls that join at a fixed instance (D1131.2).
    let mut typed = super::reach::fixed::Typed::new();
    let mut opaques = super::reach::fixed::Opaques::new();
    let mut called = Vec::new();
    // Each touch of a type's structure the crate's generic bodies make
    // (D1157.1), which the floor holds a structural row for.
    let mut touches = Vec::new();
    // Each recorded call by its caller, which a trait impl's body makes
    // at its trait's arguments (`reach::fixed::HeldCall`).
    let mut by_caller = Vec::new();
    for (package, file) in calls {
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                super::reach::fixed::typed_calls(&text, package, &mut typed);
                super::reach::fixed::called_by(&text, package, &mut by_caller);
                super::reach::fixed::opaque_receivers(&text, &mut opaques);
                touches.extend(
                    super::reach::fixed::touches(&text)
                        .into_iter()
                        .map(|touch| (package, touch)),
                );
            }
            Err(_) => called.push((graph.package(package).directory.clone(), file)),
        }
    }
    let reach = Reach::prepared(&crates, &within, Some(cells), Some(typed));
    // The types the direct dependencies make nameable (D1123.1), whose
    // whole set of trait impls the runner holds: a type that enters
    // through a recorded call or touch brings only what the record names
    // (D1158.2).
    let seed_types = crates
        .nameable()
        .1
        .into_iter()
        .filter(|item| {
            matches!(
                crates.item_kind(*item),
                super::index::package::Kind::Struct
                    | super::index::package::Kind::Enum
                    | super::index::package::Kind::Union
            )
        })
        .collect::<BTreeSet<_>>();
    // A crate a generic body reaches natively is bound with the set by its
    // library's name, behind its hidden dependency where the program names
    // it by none, as `parts` behind `events` is: P is an upper bound of
    // what a body run from source calls natively (D1130.1, D1130.2), so a
    // save that runs the body builds no runner for its callees.
    // An impl a recorded call binds at a fixed instance is bound in its
    // crate's module wherever that crate sits in the graph, as
    // unicode_segmentation's `impl UnicodeSegmentation for str`, which
    // iced_core's `text::input` calls and no body runs from source
    // (D1157.2, D1158.2).
    let natively = reach
        .items
        .iter()
        .filter(|item| !item.generic)
        .filter_map(|item| graph.index_of(&item.canonical.package))
        .chain(reach.instances.iter().map(|instanced| instanced.package))
        .chain(reach.functions.iter().map(|called| called.package))
        .collect::<BTreeSet<_>>();
    for index in natively {
        if let Some((library, _)) = graph.library(index) {
            roots
                .entry(index)
                .or_insert_with(|| ImmutableString::from(library));
        }
    }
    let mut prepared = Prepared::default();
    // A trait impl's member is reached with its impl, as a call through
    // the trait selects it; a destructor's never is called (E0040). A
    // crate root's items and an inline module's are prepared as a module
    // file's are (D1123.4).
    for item in reach.items.iter().filter(|item| {
        !item.generic
            && item.trait_impl != Some(super::reach::TraitImpl::Destructor)
            && !tail_join(item, &seed_types)
            && !unrecorded_pathed_method(item)
    }) {
        let Some(index) = graph.index_of(&item.canonical.package) else {
            continue;
        };
        let Some(crate_root) = roots.get(&index) else {
            continue;
        };
        let path = std::iter::once(crate_root.clone())
            .chain(
                item.canonical
                    .module
                    .iter()
                    .map(|segment| segment.as_str().into()),
            )
            .collect::<Box<[_]>>();
        prepared
            .modules
            .entry(path)
            .or_default()
            .insert(item.canonical.name.clone());
    }
    // Each from-source item the walk reaches, with the names a check
    // includes with it and the items its typed edges reach (D1130.1). Its
    // module is kept from the start, as a shell an instance fills.
    let module_key = |package: usize, module: &[String]| {
        roots.get(&package).map(|crate_root| {
            std::iter::once(crate_root.clone())
                .chain(module.iter().map(|segment| segment.as_str().into()))
                .collect::<Box<[ImmutableString]>>()
        })
    };
    let seed_of = |canonical: &super::index::scope::Canonical| {
        super::seed(&canonical.package, &canonical.module, &canonical.name)
    };
    for (canonical, included) in &reach.included {
        let mut inclusion = super::Inclusion::default();
        for (package, module, name) in &included.names {
            if let Some(key) = module_key(*package, module) {
                prepared.kept.insert(key.clone());
                inclusion.names.insert((key, name.clone()));
            }
        }
        inclusion.follows = included.follows.iter().map(seed_of).collect();
        inclusion.parts = included.parts.iter().map(seed_of).collect();
        inclusion.private = included.private;
        inclusion.alias = included.alias;
        prepared.included.insert(seed_of(canonical), inclusion);
    }
    // Each seed type's derives, which its own module binds (D1158.1–2).
    for item in &seed_types {
        let canonical = crates.canonical(*item);
        if let Some(key) = module_key(item.module.package, &canonical.module) {
            prepared
                .instances
                .entry(key)
                .or_default()
                .entry(format!("{}{}", super::bound::DERIVED, canonical.name))
                .or_default()
                .insert(Vec::new());
        }
    }
    let direct = graph
        .dependencies_of(root)
        .map(|(name, _)| name.to_string())
        .collect::<BTreeSet<_>>();
    // A generic seed type's derives, at each instance the configuration
    // fixes, as iced's `Rectangle<f32>`'s derived `Default` that
    // `Option::unwrap_or_default` calls (D1158.2).
    // Each is written at the path the build binds the type at, so a type
    // of a private module is named by its crate root's re-export.
    let seeds = seed_types
        .iter()
        .map(|item| {
            let canonical = crates.canonical(*item);
            (
                (
                    item.module.package,
                    canonical.module.clone(),
                    canonical.name.clone(),
                ),
                canonical,
            )
        })
        .collect::<BTreeMap<_, _>>();
    for fixed in &reach.fixed_types {
        let Some(canonical) = seeds.get(&(fixed.package, fixed.module.clone(), fixed.name.clone()))
        else {
            continue;
        };
        let Some(key) = module_key(fixed.package, &fixed.module) else {
            continue;
        };
        let Some(bound) = bound_at(
            &crates,
            &roots,
            &direct,
            canonical,
            super::index::package::Namespace::Type,
        ) else {
            continue;
        };
        let Some(arguments) = fixed
            .arguments
            .iter()
            .map(|(parameter, ty)| {
                Some((parameter.clone(), spelled(&crates, &roots, &direct, ty)?))
            })
            .chain(std::iter::once(Some((
                super::bound::BOUND.to_owned(),
                bound,
            ))))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        prepared
            .instances
            .entry(key)
            .or_default()
            .entry(format!("{}{}", super::bound::DERIVED, fixed.name))
            .or_default()
            .insert(arguments);
    }
    // Where the build binds each from-source item, or the type a member's
    // impl is of, which says by its identity whether the build holds it
    // (`Inclusion::bound`, D1156.1).
    for canonical in reach.included.keys() {
        if let Some(bound) = inclusion_bound(&crates, &roots, &direct, canonical)
            && let Some(inclusion) = prepared.included.get_mut(&seed_of(canonical))
        {
            inclusion.bound = Some(bound);
        }
    }
    // Each generic impl at each instance the configuration fixes, its
    // parameters' types spelled by the program's paths to them, and its
    // members bound as the module's items are (D1130.2).
    for instanced in &reach.instances {
        let Some(key) = module_key(instanced.package, &instanced.module) else {
            continue;
        };
        let Some(arguments) = instanced
            .arguments
            .iter()
            .map(|(parameter, fixed)| {
                Some((parameter.clone(), spelled(&crates, &roots, &direct, fixed)?))
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        prepared
            .modules
            .entry(key.clone())
            .or_default()
            .extend(instanced.members.iter().cloned());
        let impls = prepared.instances.entry(key.clone()).or_default();
        impls
            .entry(instanced.impl_.clone())
            .or_default()
            .insert(arguments);
        // Each member the impl's trait provides that a record names, with
        // the trait's declaration of it (`bound::PROVIDED`).
        for (member, declared) in &instanced.provided {
            impls
                .entry(format!("{}{member}", super::bound::PROVIDED))
                .or_default()
                .insert(declared.clone());
        }
        // Each generic member at each set of its own arguments, by its
        // `impl#N::name` and each argument's position (D1131.2).
        for (member, sets) in &instanced.generic {
            for set in sets {
                let Some(spelled) = set
                    .iter()
                    .enumerate()
                    .map(|(at, fixed)| {
                        Some((at.to_string(), spelled(&crates, &roots, &direct, fixed)?))
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                impls.entry(member.clone()).or_default().insert(spelled);
                prepared
                    .modules
                    .entry(key.clone())
                    .or_default()
                    .insert(member.clone());
            }
        }
    }
    // Each free generic function at each set of its own arguments a
    // recorded call fixes, by `called#name` and each argument's position,
    // bound in its module as a generic member is (D1157.2, D1131.2).
    for called in &reach.functions {
        let Some(key) = module_key(called.package, &called.module) else {
            continue;
        };
        let Some(set) = called
            .arguments
            .iter()
            .enumerate()
            .map(|(at, fixed)| Some((at.to_string(), spelled(&crates, &roots, &direct, fixed)?)))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let entry = format!("{}{}", super::bound::CALLED, called.name);
        prepared
            .modules
            .entry(key.clone())
            .or_default()
            .insert(entry.clone());
        prepared
            .instances
            .entry(key)
            .or_default()
            .entry(entry)
            .or_default()
            .insert(set);
    }
    // Each type a recorded touch reaches the structure of (D1157.2): its
    // module binds it, so a concrete type binds a row of each public field
    // and variant (`bound::functions`), and a generic one binds one of the
    // touched field or variant at each fixed instance a touch names.
    // Each recorded call the program's adapters hold at each instance of
    // its caller's trait the start holds (D1157.2, D1159.1), by the paths
    // the build binds the trait and the callee's type at.
    for held in Reach::held_calls(&crates, &within, &by_caller) {
        let at = |canonical| {
            bound_at(
                &crates,
                &roots,
                &direct,
                canonical,
                super::index::package::Namespace::Type,
            )
        };
        if let (Some(trait_), Some(owner)) = (at(&held.trait_), at(&held.owner)) {
            prepared
                .held_calls
                .insert((trait_, owner, held.member, held.positions));
        }
    }
    // Each field a method of a held call's impl touches, which those
    // adapters hold beside the call (D1159.3), written `.` and its name.
    for held in Reach::held_fields(&crates, &within, &by_caller, &touches) {
        let at = |canonical| {
            bound_at(
                &crates,
                &roots,
                &direct,
                canonical,
                super::index::package::Namespace::Type,
            )
        };
        if let (Some(trait_), Some(owner)) = (at(&held.trait_), at(&held.owner)) {
            prepared.held_calls.insert((
                trait_,
                owner,
                format!("{FIELD}{}", held.field),
                held.positions,
            ));
        }
    }
    // Each type a crate's body coerces a borrow of to a crate trait's
    // object, which each held call that takes the object is held at too
    // (D1157.2, D1159.1).
    for objected in Reach::unsized_to_objects(&crates, &within, &touches) {
        let at = |canonical| {
            bound_at(
                &crates,
                &roots,
                &direct,
                canonical,
                super::index::package::Namespace::Type,
            )
        };
        let owner = match &objected.owner {
            super::reach::fixed::Coerced::Declared(owner) => at(owner),
            super::reach::fixed::Coerced::Plain(name) => Some(name.clone()),
        };
        if let (Some(owner), Some(trait_)) = (owner, at(&objected.trait_)) {
            prepared.objected.insert((owner, trait_));
        }
    }
    let mut fixed_touches = Reach::touched(&crates, &within, &touches);
    fixed_touches.extend(Reach::touched_where_held(
        &crates,
        &within,
        &touches,
        &reach.instances,
    ));
    let built = Reach::touched_where_built(&crates, &within, &touches, &fixed_touches);
    fixed_touches.extend(built);
    for touched in fixed_touches {
        let Some(key) = module_key(touched.package, &touched.module) else {
            continue;
        };
        // A type whose `TypeId` a body observes opens its module, whose
        // `__rawr` child exports the type's real id (D1191.2), and a
        // generic one's export is bound at the instance the touch names,
        // so the floor holds it; it binds nothing of the type's structure.
        if touched.kind == "identity" {
            prepared.modules.entry(key.clone()).or_default();
            if touched.arguments.is_empty() {
                continue;
            }
            let Some(arguments) = touched
                .arguments
                .iter()
                .map(|(parameter, fixed)| {
                    Some((parameter.clone(), spelled(&crates, &roots, &direct, fixed)?))
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            prepared
                .instances
                .entry(key)
                .or_default()
                .entry(format!("{}{}", super::bound::IDENTITY, touched.name))
                .or_default()
                .insert(arguments);
            continue;
        }
        prepared
            .modules
            .entry(key.clone())
            .or_default()
            .insert(touched.name.clone());
        // A concrete type's public members bind with its module; a field
        // touch of one still binds a private field's place, and a literal
        // of one with a private field binds its literal (D1197.3).
        if touched.arguments.is_empty() && !matches!(touched.kind.as_str(), "field" | "construct") {
            continue;
        }
        let Some(arguments) = touched
            .arguments
            .iter()
            .map(|(parameter, fixed)| {
                Some((parameter.clone(), spelled(&crates, &roots, &direct, fixed)?))
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let member = match touched.kind.as_str() {
            "field" | "variant" | "match" => touched.member,
            _ => String::new(),
        };
        // The type by the path the build binds it at, as a derive's set
        // names it: a type of a private module, as iced_core's
        // `size::Size`, is named by its crate root's re-export, since the
        // module's text has no glob of a module no path reaches.
        let canonical = super::index::scope::Canonical {
            package: graph.package(touched.package).id.clone(),
            module: touched.module.clone(),
            name: touched.name.clone(),
        };
        let bound = bound_at(
            &crates,
            &roots,
            &direct,
            &canonical,
            super::index::package::Namespace::Type,
        )
        .map(|bound| (super::bound::BOUND.to_owned(), bound));
        prepared
            .instances
            .entry(key)
            .or_default()
            .entry(format!("{}{}", super::bound::TOUCH, touched.name))
            .or_default()
            .insert(
                std::iter::once((super::bound::MEMBER.to_owned(), member))
                    .chain(arguments)
                    .chain(bound)
                    .collect(),
            );
    }
    // Each recorded call of a trait's member, or of the type's own, at a
    // concrete type no item of the crate index declares, as one a
    // `macro_rules!` writes, bound through the trait or by the type in a
    // module that names the type (D1157.2).
    for traited in Reach::traited(&crates, &within, &touches) {
        let Some(key) = module_key(traited.package, &traited.module) else {
            continue;
        };
        // A member of the type's own impl, by the type alone.
        let Some(trait_) = &traited.trait_ else {
            let entry = format!(
                "{}{}::{}",
                super::bound::INHERENT,
                traited.name,
                traited.member
            );
            prepared
                .modules
                .entry(key.clone())
                .or_default()
                .insert(entry.clone());
            prepared
                .instances
                .entry(key)
                .or_default()
                .entry(entry)
                .or_default()
                .insert(traited.declared);
            continue;
        };
        let trait_ = match trait_ {
            Ok(canonical) => bound_at(
                &crates,
                &roots,
                &direct,
                canonical,
                super::index::package::Namespace::Type,
            ),
            Err(path) => Some(path.clone()),
        };
        let Some(trait_) = trait_ else {
            continue;
        };
        let entry = format!(
            "{}{}::{}",
            super::bound::TRAITED,
            traited.name,
            traited.member
        );
        prepared
            .modules
            .entry(key.clone())
            .or_default()
            .insert(entry.clone());
        prepared
            .instances
            .entry(key)
            .or_default()
            .entry(entry)
            .or_default()
            .insert(
                std::iter::once((super::bound::TRAIT.to_owned(), trait_))
                    .chain(traited.declared)
                    .collect(),
            );
    }
    // Each opaque type a recorded call makes a member call on, planned
    // as its producer with those members (D1131.3): the producer is bound
    // with a call of each on the value it gives.
    for (opaque, members) in &opaques {
        let Some((producer, module, name)) = producer_of(&graph, &within, opaque) else {
            continue;
        };
        // Only a module the set binds already: a plan never opens a
        // module of its own, as a private inline module has no path.
        let Some(names) = module_key(producer, &module)
            .and_then(|key| Some((prepared.modules.get_mut(&key)?, key)))
        else {
            continue;
        };
        let (names, key) = names;
        names.insert(name.clone());
        let plan = prepared
            .instances
            .entry(key)
            .or_default()
            .entry(format!("{}{name}", super::bound::OPAQUE))
            .or_default();
        for member in members {
            plan.insert(vec![(member.clone(), String::new())]);
        }
    }
    // Each generic item the walk reaches, by the program's path to it, as
    // a program module that runs a body naming it from source names it.
    // An item of a module no other crate can name has no such path, as
    // iced_core's private `overlay::group`.
    for item in reach
        .items
        .iter()
        .filter(|item| item.generic && item.trait_impl.is_none())
    {
        let Some((index, crate_root)) = graph
            .index_of(&item.canonical.package)
            .and_then(|index| Some((index, roots.get(&index)?)))
        else {
            continue;
        };
        let module = std::iter::once(crate_root.clone())
            .chain(
                item.canonical
                    .module
                    .iter()
                    .map(|segment| segment.as_str().into()),
            )
            .collect::<Vec<_>>();
        let route = if graph.nameable(&module) {
            Some(module[1..].to_vec())
        } else {
            graph.routed(&module)
        };
        if let Some(route) = route {
            // An inherent impl's member by its type, as `Held::new`.
            let name = match item.canonical.name.split_once("::") {
                Some((at, member)) if at.starts_with("impl#") => {
                    let Some(owner) = at["impl#".len()..]
                        .parse::<usize>()
                        .ok()
                        .and_then(|at| inherent_owner(&crates, index, &item.canonical.module, at))
                    else {
                        continue;
                    };
                    format!("{owner}::{member}")
                }
                _ => item.canonical.name.clone(),
            };
            // A crate the program names by no dependency of its own is
            // named by its hidden one (`located::hidden_name`).
            let alias = if direct.contains(crate_root.as_str()) {
                crate_root.clone()
            } else {
                super::located::hidden_name(crate_root)
            };
            let mut path = std::iter::once(alias.as_str())
                .chain(route.iter().map(ImmutableString::as_str))
                .collect::<Vec<_>>()
                .join("::");
            path.push_str("::");
            path.push_str(&name);
            prepared.paths.insert(path);
        }
    }
    // Each other path the program names a module of the set by, through
    // the re-exports of its direct dependencies and of each crate it names
    // by its hidden dependency, as the path its items are bound at: a save
    // and a body run from source may name them through either (D1123.1),
    // as `iced::widget::container` and iced_widget's `core::layout` do.
    let named = graph
        .dependencies_of(root)
        .map(|(name, index)| (name.to_owned(), index))
        .chain(
            roots
                .iter()
                .filter(|(_, crate_root)| !direct.contains(crate_root.as_str()))
                .map(|(index, crate_root)| {
                    (super::located::hidden_name(crate_root).to_string(), *index)
                }),
        )
        // A crate a linked crate depends on, which its body run from source
        // names by its hidden name, as iced's root names iced_winit's
        // `core` (`use iced_winit::core`).
        .chain(roots.keys().flat_map(|index| {
            graph
                .dependencies_of(*index)
                .filter_map(|(_, dependency)| {
                    let (library, _) = graph.library(dependency)?;
                    (!direct.contains(library) && !roots.contains_key(&dependency))
                        .then(|| (super::located::hidden_name(library).to_string(), dependency))
                })
                .collect::<Vec<_>>()
        }))
        .fold(Vec::<(String, usize)>::new(), |mut named, (name, index)| {
            if !named.iter().any(|(known, _)| *known == name) {
                named.push((name, index));
            }
            named
        });
    let spelled_modules = crates.spellings(named);
    // Each item a spelled module re-exports from another module of a crate
    // the set binds, by each program path to it, with the path it is
    // bound at in the module that declares it (D1152.5): a save that runs
    // that module from source reaches the item there by whichever path
    // the program writes, as `iced::widget::container` is
    // `__rawr_source_iced_widget::helpers::container`.
    for (module, spellings) in &spelled_modules {
        for (name, item) in crates.reexported_items(*module) {
            let canonical = crates.canonical(item);
            let Some(crate_root) = roots.get(&item.module.package) else {
                continue;
            };
            let alias = if direct.contains(crate_root.as_str()) {
                crate_root.clone()
            } else {
                super::located::hidden_name(crate_root)
            };
            let bound = std::iter::once(alias.as_str())
                .chain(canonical.module.iter().map(String::as_str))
                .chain(std::iter::once(canonical.name.as_str()))
                .collect::<Vec<_>>()
                .join("::");
            let sourced = crates
                .item_from_source(item)
                .then(|| module_key(item.module.package, &canonical.module))
                .flatten();
            for spelled in spellings {
                let spelled = spelled
                    .iter()
                    .map(String::as_str)
                    .chain(std::iter::once(name.as_str()))
                    .collect::<Vec<_>>()
                    .join("::");
                if let Some(module) = &sourced {
                    prepared
                        .sourced
                        .insert(spelled.clone(), (module.clone(), canonical.name.clone()));
                }
                if spelled != bound {
                    prepared.routes.insert(spelled, bound.clone());
                }
            }
        }
    }
    // Each function an opened module's `use` names that the build binds
    // only once a seed includes it (`unbound_uses`, #2698).
    let opened = reach
        .included
        .values()
        .flat_map(|included| included.names.iter())
        .map(|(package, module, _)| (*package, module.clone()))
        .chain(prepared.modules.keys().filter_map(|key| {
            let (package, _) = roots.iter().find(|(_, root)| **root == key[0])?;
            let module = key[1..].iter().map(ToString::to_string).collect();
            Some((*package, module))
        }))
        .collect::<BTreeSet<_>>();
    let unbound = unbound_uses(&crates, &roots, &prepared.modules, opened);
    prepared.sourced.extend(unbound);
    for (module, spellings) in spelled_modules {
        let Some(crate_root) = roots.get(&module.package) else {
            continue;
        };
        let package = crates.package(module.package);
        let key = std::iter::once(crate_root.clone())
            .chain(
                package.modules[module.module]
                    .path
                    .iter()
                    .map(|segment| segment.as_str().into()),
            )
            .collect::<Box<[ImmutableString]>>();
        // A module above a prepared one is spelled too: its spelling is
        // the prefix of theirs, as iced_widget's `core` is iced_core's root.
        if !(prepared
            .modules
            .keys()
            .any(|module| module.starts_with(&key))
            || prepared.kept.iter().any(|module| module.starts_with(&key)))
            || !graph.nameable(&key)
        {
            continue;
        }
        let alias = if direct.contains(crate_root.as_str()) {
            crate_root.clone()
        } else {
            super::located::hidden_name(crate_root)
        };
        let bound = std::iter::once(alias.as_str())
            .chain(key[1..].iter().map(ImmutableString::as_str))
            .collect::<Vec<_>>()
            .join("::");
        for spelled in spellings {
            let spelled = spelled.join("::");
            if spelled != bound {
                prepared.spellings.insert(spelled, bound.clone());
            }
        }
    }
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        eprintln!(
            "rawr: the runner's prepared items were found in {:.1} s: {} in {} modules, \
             {} generic paths, {} kept modules, {} from-source items",
            started.elapsed().as_secs_f64(),
            prepared.modules.values().map(BTreeSet::len).sum::<usize>(),
            prepared.modules.len(),
            prepared.paths.len(),
            prepared.kept.len(),
            prepared.included.len()
        );
    }
    // A set computed while a crate's calls are missing is kept by which
    // cells were missing, so a start that writes one computes it again
    // from its rows (D1132.1), and every other start, in this process or
    // a later one, reads it.
    let file = missing_kept(&file, &called);
    let partial = file.with_extension("partial");
    let _ = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&partial, written(&prepared)))
        .and_then(|()| std::fs::rename(&partial, &file));
    prepared.called = called;
    Arc::new(without_refused(prepared, refusals))
}

/// The file a set kept in `file` when every cell of calls is there is kept
/// in when the cells `missing` names are not: `file` itself when none is
/// missing, else beside it by a digest of the missing cells' files.
fn missing_kept(file: &Path, missing: &[(PathBuf, PathBuf)]) -> PathBuf {
    use sha2::Digest as _;
    if missing.is_empty() {
        return file.to_path_buf();
    }
    let mut digest = sha2::Sha256::new();
    for (_, cell) in missing {
        digest.update(cell.as_os_str().as_encoded_bytes());
        digest.update([0]);
    }
    let digest = digest.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    file.with_extension(format!("{digest}.missing"))
}

/// The version of the predicate rawr's check refuses a prepared item by.
/// A refusal is a function of the crates' API, which keys the set, and of
/// that predicate, never of the build of rawr that found it (D1156.4): a
/// rebuild finds no refusal again. A build whose check takes an item an
/// earlier one refused bumps it, and each configuration then starts with
/// none. Version 2 starts again after the first refusals were kept.
const REFUSALS: u32 = 2;

/// The file that keeps the refusals of the check of the prepared set kept
/// in `file`, by the predicate's version ([`REFUSALS`]).
fn refusals_of(file: &Path) -> std::path::PathBuf {
    file.with_extension(format!("r{REFUSALS}.refused"))
}

/// The file that keeps what the prepared set kept in `refusals`'s
/// configuration demands past its seed: each path a check of its bindings
/// missed and a demand gave (D1127.3). Like its refusals, it is a function
/// of the crates' API, so each later start of any project with the
/// configuration demands it in its first round (D1156.4).
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
#[must_use]
pub(crate) fn demand_beside(refusals: &Path) -> std::path::PathBuf {
    refusals.with_extension("demand")
}

/// When a file was last changed and how long it is, `None` when it can't
/// be read: a file whose stamp is the same holds what it held.
type Stamp = Option<(std::time::SystemTime, u64)>;

/// The stamp of `file`.
fn stamp(file: &Path) -> Stamp {
    let metadata = std::fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// A set read from its file, without the items its refusals hold.
struct Read {
    /// The stamp of the set's file then.
    set: Stamp,
    /// The stamp of its refusals' file then.
    refusals: Stamp,
    prepared: Arc<Prepared>,
}

/// A set a check's refusals bound.
struct Checked {
    /// The set they bound.
    from: Arc<Prepared>,
    bound: Arc<Prepared>,
}

thread_local! {
    /// Each set read from its file so far on this thread, by its file. A
    /// runner reads its set once rather than on each save. iced's set is
    /// 13 MB of lines.
    static READ: RefCell<BTreeMap<PathBuf, Read>> = const { RefCell::new(BTreeMap::new()) };

    /// Each set a check's refusals bound on this thread, by the refusals'
    /// file and text. The same set bound by the same refusals again is the
    /// same set.
    static CHECKED: RefCell<BTreeMap<(PathBuf, String), Checked>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// The sets this thread read and bound, taken off it for another
/// thread's loads ([`Sets::give`]): a runner's save thread reads the set
/// its start read on the owner thread rather than reading it again
/// (#2698).
pub(crate) struct Sets {
    read: BTreeMap<PathBuf, Read>,
    checked: BTreeMap<(PathBuf, String), Checked>,
}

/// Take this thread's sets off it.
pub(crate) fn take() -> Sets {
    Sets {
        read: READ.take(),
        checked: CHECKED.take(),
    }
}

impl Sets {
    /// Give them to this thread's loads, beside the sets they read.
    pub(crate) fn give(self) {
        READ.with_borrow_mut(|read| {
            for (file, set) in self.read {
                read.entry(file).or_insert(set);
            }
        });
        CHECKED.with_borrow_mut(|checked| {
            for (key, set) in self.checked {
                checked.entry(key).or_insert(set);
            }
        });
    }
}

/// The set `file` holds without the items `refusals` holds, computed while
/// the cells of calls `called` names were missing, read again only once
/// either file changed. `None` when `file` can't be read.
fn kept(file: &Path, refusals: &Path, called: &[(PathBuf, PathBuf)]) -> Option<Arc<Prepared>> {
    let stamps = (stamp(file), stamp(refusals));
    let held = READ.with_borrow(|read| {
        read.get(file)
            .filter(|read| (read.set, read.refusals) == stamps)
            .map(|read| Arc::clone(&read.prepared))
    });
    if let Some(held) = held {
        return Some(held);
    }
    let text = std::fs::read_to_string(file).ok()?;
    let mut prepared = without_refused(read(&text), refusals.to_path_buf());
    prepared.called = called.to_vec();
    let prepared = Arc::new(prepared);
    READ.with_borrow_mut(|read| {
        read.insert(
            file.to_path_buf(),
            Read {
                set: stamps.0,
                refusals: stamps.1,
                prepared: Arc::clone(&prepared),
            },
        )
    });
    Some(prepared)
}

/// `prepared` without the items its configuration's check refused, kept in
/// `refusals` ([`refuse`]).
fn without_refused(prepared: Prepared, refusals: std::path::PathBuf) -> Prepared {
    let text = std::fs::read_to_string(&refusals).ok();
    refused_by(prepared, refusals, text)
}

/// `prepared` without the items a check refused, `text` the refusals it
/// read from `refusals`, none when it read none.
fn refused_by(
    mut prepared: Prepared,
    refusals: std::path::PathBuf,
    text: Option<String>,
) -> Prepared {
    prepared.refused.clear();
    prepared.refused_text = None;
    if let Some(text) = text {
        let refused = read(&text);
        for (module, names) in &refused.modules {
            if let Some(kept) = prepared.modules.get_mut(module) {
                kept.retain(|name| !names.contains(name));
            }
        }
        prepared.refused = refused.modules;
        prepared.refused_text = Some(text);
    }
    prepared.refusals = Some(refusals);
    prepared
}

/// `prepared` with the refusals of the check that made a snapshot, which
/// `beside` gives as each file beside `prepared`'s own refusals, in place
/// of its own build's (D1120.4): a runner's build of rawr is another build
/// than the check's, and it binds the program as that check bound it.
/// The check's file is the one of the same prepared set by any build.
pub(crate) fn refused_as_checked<'s>(
    prepared: Arc<Prepared>,
    beside: impl FnOnce(&Path) -> Vec<(&'s Path, &'s str)>,
) -> Arc<Prepared> {
    let Some(own) = prepared.refusals.clone() else {
        return prepared;
    };
    let Some(set) = own
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.split_once('.'))
        .map(|(set, _)| format!("{set}."))
    else {
        return prepared;
    };
    let checked = own.parent().map(beside).and_then(|files| {
        files.into_iter().find(|(path, _)| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&set) && name.ends_with(".refused"))
        })
    });
    let Some((path, text)) = checked else {
        return prepared;
    };
    // The runner binds the check's refusals at their path, which its own
    // snapshot names, so the path holds them: a check the store replays
    // may name a file this home no longer holds, and a start never binds
    // a path it doesn't write (#2698).
    if !path.exists() {
        let _ = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, text));
    }
    let key = (path.to_path_buf(), text.to_owned());
    let bound = CHECKED.with_borrow(|checked| {
        checked
            .get(&key)
            .filter(|checked| Arc::ptr_eq(&checked.from, &prepared))
            .map(|checked| Arc::clone(&checked.bound))
    });
    if let Some(bound) = bound {
        return bound;
    }
    let bound = Arc::new(refused_by(
        Prepared::clone(&prepared),
        key.0.clone(),
        Some(key.1.clone()),
    ));
    let checked = Checked {
        from: prepared,
        bound: Arc::clone(&bound),
    };
    CHECKED.with_borrow_mut(|kept| kept.insert(key, checked));
    bound
}

/// Keep in `refusals` each of `names`, items of the prepared module at
/// `module` that rawr's check refused (D1120.4): the configuration's next
/// check binds none of them. Whether one wasn't kept already.
pub(crate) fn refuse(refusals: &Path, module: &[ImmutableString], names: &[&str]) -> bool {
    use std::io::Write as _;
    let known = std::fs::read_to_string(refusals)
        .map(|text| read(&text))
        .unwrap_or_default();
    let fresh = names
        .iter()
        .filter(|name| {
            !known
                .modules
                .get(module)
                .is_some_and(|known| known.contains(**name))
        })
        .collect::<BTreeSet<_>>();
    if fresh.is_empty() {
        return false;
    }
    let mut refused = Prepared::default();
    refused.modules.insert(
        module.into(),
        fresh.into_iter().map(|name| (*name).to_owned()).collect(),
    );
    let lines = written(&refused);
    refusals
        .parent()
        .is_some_and(|parent| std::fs::create_dir_all(parent).is_ok())
        && std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(refusals)
            .and_then(|mut file| file.write_all(lines.as_bytes()))
            .is_ok()
}

/// Keep beside `refusals`, in its `.dropped` sibling, the item `name` of
/// the prepared module at `module`, whose binding the check lowered
/// without a native use because rawr can't hold what it gives (#2698),
/// with `reason`, the lowering's error, so a save that misses the item can
/// name the cause. The binding bound nothing, so the check's inputs stay
/// as they were: a write to the refusals themselves, which the start
/// reads, prepared the program again for no change. Whether it wasn't
/// kept already.
pub(crate) fn refuse_dropped(
    refusals: &Path,
    module: &[ImmutableString],
    name: &str,
    reason: &str,
) -> bool {
    use std::io::Write as _;
    let file = dropped_of(refusals);
    let module = module
        .iter()
        .map(ImmutableString::as_str)
        .collect::<Vec<_>>()
        .join("::");
    let key = format!("{module}\t{name}\t");
    if std::fs::read_to_string(&file)
        .is_ok_and(|text| text.lines().any(|line| line.starts_with(&key)))
    {
        return false;
    }
    // One line, whatever the error's text holds.
    let reason = reason.replace(['\n', '\t'], " ");
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut file| writeln!(file, "{key}{reason}"))
        .is_ok()
}

/// The file beside `refusals` that keeps why each dropped binding bound
/// nothing (`refuse_dropped`): no input of the check.
fn dropped_of(refusals: &Path) -> std::path::PathBuf {
    refusals.with_extension("dropped")
}

/// The program's path to the fixed type `fixed`, with its arguments, as
/// a binding in a prepared module writes it: a crate the program names by
/// no dependency of its own by its hidden one. An item of a module no
/// other crate can name is named by its crate root's re-export of it, as
/// iced_core's `background::Background` is `iced_core::Background`.
/// `None` for one with neither, and for a private type that runs from
/// source (D1143.2): no native instance holds it, so an instance at it is
/// the class's, as one at a program type is (D1131.2).
fn spelled(
    crates: &Crates,
    roots: &BTreeMap<usize, ImmutableString>,
    direct: &BTreeSet<String>,
    fixed: &super::reach::fixed::Fixed,
) -> Option<String> {
    use super::index::package::Namespace;
    use super::reach::fixed::Fixed;
    let (canonical, arguments) = match fixed {
        Fixed::Primitive(name) => return Some(name.clone()),
        Fixed::Str => return Some("&'static str".to_owned()),
        Fixed::Std(path, arguments) => {
            if arguments.is_empty() {
                return Some(path.clone());
            }
            let arguments = arguments
                .iter()
                .map(|argument| spelled(crates, roots, direct, argument))
                .collect::<Option<Vec<_>>>()?;
            return Some(format!("{path}<{}>", arguments.join(", ")));
        }
        Fixed::Item(canonical, arguments) => (canonical, arguments),
        Fixed::Class => return Some(super::bound::CLASS.to_owned()),
        Fixed::Callable => return Some(super::bound::SLOT.to_owned()),
    };
    let mut path = bound_at(crates, roots, direct, canonical, Namespace::Type)?;
    if !arguments.is_empty() {
        let arguments = arguments
            .iter()
            .map(|argument| spelled(crates, roots, direct, argument))
            .collect::<Option<Vec<_>>>()?;
        path.push('<');
        path.push_str(&arguments.join(", "));
        path.push('>');
    }
    Some(path)
}

/// The module of a function a `use` names, by the program's path to it,
/// and the function's name (`Prepared::sourced`).
type Unbound = (Box<[ImmutableString]>, String);

/// Each function a `use` of one of `opened`'s modules names that the build
/// binds only once a seed includes it, by the program's path to the name
/// the `use` binds, with the function's module, by the program's path to
/// it, and its name: one that runs from source, and, in a private `use`,
/// a native one `modules` binds nowhere, as skrifa's `pub(crate) use
/// scale::{compute_unscaled_style_metrics, ..}` that no from-source body
/// calls. A body's native callee is always bound, and a public `use` of a
/// native function is how the program may name it, so both stay. While no
/// seed includes such a function, its module's text leaves the name out
/// (`generic::without_unheld_reexports`, #2698).
fn unbound_uses(
    crates: &Crates,
    roots: &BTreeMap<usize, ImmutableString>,
    modules: &BTreeMap<Box<[ImmutableString]>, BTreeSet<String>>,
    opened: BTreeSet<(usize, Vec<String>)>,
) -> Vec<(String, Unbound)> {
    use super::index::package::{Kind, Namespace, Visibility};
    use super::index::scope::{ModuleId, Resolved};
    let key = |package: usize, path: &[String]| {
        roots.get(&package).map(|root| {
            std::iter::once(root.clone())
                .chain(path.iter().map(|segment| segment.as_str().into()))
                .collect::<Box<[ImmutableString]>>()
        })
    };
    let mut unbound = Vec::new();
    for (package, path) in opened {
        let declared = crates.package(package);
        let (Some(index), Some(spelled)) = (declared.module_at(&path), key(package, &path)) else {
            continue;
        };
        let module = ModuleId {
            package,
            module: index,
        };
        let spelled = spelled
            .iter()
            .map(ImmutableString::as_str)
            .collect::<Vec<_>>()
            .join("::");
        for import in &declared.modules[index].imports {
            let Some(name) = &import.bound else {
                continue;
            };
            let Some(Resolved::Item(item)) =
                crates.resolve(module, std::slice::from_ref(name), Namespace::Value)
            else {
                continue;
            };
            if item.module == module || crates.item_kind(item) != Kind::Fn {
                continue;
            }
            let canonical = crates.canonical(item);
            let Some(target) = key(item.module.package, &canonical.module) else {
                continue;
            };
            let bound = modules
                .get(&target)
                .is_some_and(|names| names.contains(&canonical.name));
            let private = import.visibility != Visibility::Public;
            if crates.item_from_source(item) || private && !bound {
                unbound.push((format!("{spelled}::{name}"), (target, canonical.name)));
            }
        }
    }
    unbound
}

/// The path the build binds the crate item `canonical` at, in
/// `namespace`: from its crate's root, by the program's hidden dependency
/// on a crate it names by no dependency of its own, and an item of a
/// module no other crate can name by its crate root's re-export of it, as
/// iced_core's `size::Size` is `__rawr_source_iced_core::Size`, else by
/// its nearest nameable ancestor's, as iced_core's `overlay::element::
/// Element` is `__rawr_source_iced_core::overlay::Element`. Every
/// lookup of what the build holds of an item goes through it, so an item
/// is one identity whichever path wrote it. `None` for one with neither
/// path, and for a private type that runs from source (D1143.2).
pub(crate) fn bound_at(
    crates: &Crates,
    roots: &BTreeMap<usize, ImmutableString>,
    direct: &BTreeSet<String>,
    canonical: &super::index::scope::Canonical,
    namespace: super::index::package::Namespace,
) -> Option<String> {
    use super::index::scope::{ModuleId, Resolved};
    let graph = crates.graph();
    let index = graph.index_of(&canonical.package)?;
    let package = crates.package(index);
    if package.module_at(&canonical.module).is_some_and(|module| {
        package.modules[module]
            .items
            .iter()
            .any(|item| item.interpreted && item.name == canonical.name)
    }) {
        return None;
    }
    let crate_root = match roots.get(&index) {
        Some(crate_root) => crate_root.clone(),
        None => ImmutableString::from(graph.library(index)?.0),
    };
    let mut module = std::iter::once(crate_root.clone())
        .chain(
            canonical
                .module
                .iter()
                .map(|segment| segment.as_str().into()),
        )
        .collect::<Vec<_>>();
    if !graph.nameable(&module) {
        // The crate root's re-export, else the nearest nameable ancestor's,
        // as iced_core's `overlay` says `pub use element::Element;`.
        let reexports = |at: ModuleId| {
            matches!(
                crates.resolve(at, std::slice::from_ref(&canonical.name), namespace),
                Some(Resolved::Item(item)) if crates.canonical(item) == *canonical
            )
        };
        let root = crates.root_of(index);
        let kept = if reexports(root) {
            1
        } else {
            let declaring = ModuleId {
                package: index,
                module: package.module_at(&canonical.module)?,
            };
            std::iter::successors(crates.parent(declaring), |at| crates.parent(*at))
                .take_while(|at| *at != root)
                .map(|at| (at, package.modules[at.module].path.len() + 1))
                .find(|(at, kept)| graph.nameable(&module[..*kept]) && reexports(*at))?
                .1
        };
        module.truncate(kept);
    }
    let alias = if direct.contains(crate_root.as_str()) {
        crate_root
    } else {
        super::located::hidden_name(&crate_root)
    };
    Some(
        std::iter::once(alias.as_str())
            .chain(module[1..].iter().map(ImmutableString::as_str))
            .chain(std::iter::once(canonical.name.as_str()))
            .collect::<Vec<_>>()
            .join("::"),
    )
}

/// Where the build binds the from-source item `canonical`
/// (`Inclusion::bound`): a member's at its impl's type, then its name, and
/// any other item at its own path, a type's in the type namespace and a
/// function's in the value one.
fn inclusion_bound(
    crates: &Crates,
    roots: &BTreeMap<usize, ImmutableString>,
    direct: &BTreeSet<String>,
    canonical: &super::index::scope::Canonical,
) -> Option<String> {
    use super::index::package::{Kind, Namespace};
    let index = crates.graph().index_of(&canonical.package)?;
    if let Some((impl_, member)) = canonical.name.split_once("::") {
        let at = impl_.strip_prefix("impl#")?.parse().ok()?;
        let owner = inherent_owner(crates, index, &canonical.module, at)?;
        let owner = super::index::scope::Canonical {
            name: owner,
            ..canonical.clone()
        };
        let bound = bound_at(crates, roots, direct, &owner, Namespace::Type)?;
        return Some(format!("{bound}::{member}"));
    }
    let package = crates.package(index);
    let declared = package
        .modules
        .get(package.module_at(&canonical.module)?)?
        .items
        .iter()
        .find(|item| item.name == canonical.name)?;
    let namespace = match declared.kind {
        Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait => Namespace::Type,
        _ => Namespace::Value,
    };
    bound_at(crates, roots, direct, canonical, namespace)
}

/// The type the `at`th impl of the module at `module` of the package at
/// `index` is for, when it is an inherent impl of a named type.
fn inherent_owner(crates: &Crates, index: usize, module: &[String], at: usize) -> Option<String> {
    let package = crates.package(index);
    let impl_ = package
        .modules
        .iter()
        .find(|own| own.path == module)?
        .impls
        .get(at)?;
    impl_.trait_path.is_none().then_some(())?;
    impl_.self_path.as_ref()?.last().cloned()
}

/// The key of the prepared set of the packages `within` of `graph`: the
/// set's format, that of the cells of rows and calls it is made from, so a
/// record of more makes the set again, the toolchain rustc names from
/// `directory` ([`Toolchain`]), and each package's id, the profile flags
/// it compiles with, the features Cargo resolved for it and each of its
/// dependencies by alias and id, with the text of each file of a path
/// package, whose id doesn't pin its content as a registry version's or a
/// git commit's does. No other package of the graph, nor the program's
/// own id, is in it (D1126.3).
fn key(graph: &super::located::Graph, within: &BTreeSet<usize>, directory: &Path) -> String {
    use sha2::Digest as _;
    let mut digest = formatted(FORMAT, super::reach::cell::FORMAT);
    let toolchain = toolchain(directory);
    digest.update(toolchain.text().as_bytes());
    for &index in within {
        let package = graph.package(index);
        digest.update(package.id.as_bytes());
        digest.update([0]);
        for flag in toolchain.profile_of(package) {
            digest.update(flag.as_bytes());
            digest.update([4]);
        }
        for feature in graph.features_of(index) {
            digest.update(feature.as_bytes());
            digest.update([1]);
        }
        for (alias, dependency) in graph.dependencies_of(index) {
            digest.update(alias.as_bytes());
            digest.update([2]);
            digest.update(graph.package(dependency).id.as_bytes());
            digest.update([3]);
        }
        if package.source.is_none() {
            sources(&package.directory.join("src"), &mut digest);
        }
    }
    digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The digest a set's key starts from: the set's format and that of the
/// cells of rows and calls it is made from.
fn formatted(set: u32, cells: u32) -> sha2::Sha256 {
    use sha2::Digest as _;
    let mut digest = sha2::Sha256::new();
    digest.update(set.to_le_bytes());
    digest.update(cells.to_le_bytes());
    digest
}

/// What rustc compiles a project's crates with, where rustup picks it for
/// the project's directory (D1153.7).
pub(super) struct Toolchain {
    /// Its commit (`rustc -vV`), the target Cargo builds for, the flags
    /// Cargo passes rustc there (the effective rustflags and the `dev`
    /// profile's debug assertions, overflow checks and panic strategy) and
    /// the target's options under those flags (`rustc --print cfg`). Never
    /// the host: a configuration that builds for another target shares no
    /// entry with the host's.
    text: std::sync::Arc<str>,
    /// The `dev` profile, whose package overrides set some crates' flags.
    profile: rawr_location::env::Profile,
    /// The workspace root, whose path packages are its members.
    workspace: std::path::PathBuf,
}

impl Toolchain {
    /// The text that keys entries compiled with this toolchain.
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    /// The profile flags `package` compiles with: the `dev` profile's, as
    /// its package overrides set them for it.
    pub(super) fn profile_of(&self, package: &super::located::Package) -> [String; 6] {
        let member = package.source.is_none() && package.directory.starts_with(&self.workspace);
        self.profile.package(&package.name, member).flags()
    }
}

/// The toolchain rustc names from `directory` ([`Toolchain`]), asked once
/// per directory, target and flags in a process. Its text is empty when
/// rustc can't be asked.
pub(super) fn toolchain(directory: &Path) -> std::sync::Arc<Toolchain> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    type Known = HashMap<(std::path::PathBuf, String, Vec<String>), Arc<str>>;
    static BASES: OnceLock<Mutex<HashMap<std::path::PathBuf, (String, String)>>> = OnceLock::new();
    static TOOLCHAINS: OnceLock<Mutex<Known>> = OnceLock::new();
    static CFGS: OnceLock<Mutex<HashMap<(std::path::PathBuf, String), String>>> = OnceLock::new();
    let rustc = std::env::var_os("RUSTC")
        .filter(|rustc| !rustc.is_empty())
        .unwrap_or_else(|| "rustc".into());
    let printed = |arguments: &[&str]| {
        std::process::Command::new(&rustc)
            .current_dir(directory)
            .args(arguments)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default()
    };
    let bases = BASES.get_or_init(Mutex::default);
    let known_base = bases
        .lock()
        .ok()
        .and_then(|known| known.get(directory).cloned());
    let (commit, host) = known_base.unwrap_or_else(|| {
        let version = printed(&["-vV"]);
        let line = |prefix: &str| {
            version
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .unwrap_or_default()
                .to_owned()
        };
        let base = (line("commit-hash: "), line("host: "));
        if let Ok(mut known) = bases.lock() {
            known.insert(directory.to_path_buf(), base.clone());
        }
        base
    });
    let variables: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let lookup = |key: &str| {
        variables
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    let cargo_home = rawr_location::env::cargo_home();
    let target = rawr_location::build_target(directory, lookup, Some(&cargo_home)).unwrap_or(host);
    let profile = rawr_location::env::Profile::new(directory, lookup, Some(&cargo_home), "dev");
    let workspace = rawr_location::workspace_root(directory);
    let toolchains = TOOLCHAINS.get_or_init(Mutex::default);
    let cfg = |flags: &[String]| {
        let mut arguments = vec!["--print", "cfg", "--target", target.as_str()];
        arguments.extend(flags.iter().map(String::as_str));
        printed(&arguments)
    };
    let cfgs = CFGS.get_or_init(Mutex::default);
    let place = (directory.to_path_buf(), target.clone());
    let known_cfg = cfgs
        .lock()
        .ok()
        .and_then(|known| known.get(&place).cloned());
    let unflagged = known_cfg.unwrap_or_else(|| {
        let unflagged = cfg(&[]);
        if let Ok(mut known) = cfgs.lock() {
            known.insert(place, unflagged.clone());
        }
        unflagged
    });
    let cfgs: Vec<&str> = unflagged.lines().collect();
    let mut flags =
        rawr_location::env::rustflags(directory, lookup, Some(&cargo_home), &target, &cfgs);
    flags.extend(profile.flags());
    let key = (directory.to_path_buf(), target.clone(), flags);
    let known = toolchains
        .lock()
        .ok()
        .and_then(|known| known.get(&key).cloned());
    let text = known.unwrap_or_else(|| {
        let mut text = format!("commit-hash: {commit}\ntarget: {}\n", key.1);
        for flag in &key.2 {
            text.push_str(flag);
            text.push('\n');
        }
        text.push_str(&cfg(&key.2));
        let text = Arc::<str>::from(text);
        if let Ok(mut known) = toolchains.lock() {
            known.insert(key, Arc::clone(&text));
        }
        text
    });
    Arc::new(Toolchain {
        text,
        profile,
        workspace,
    })
}

/// The key of the configuration of the program `program`: the prepared
/// set's [`key`] over every package of its graph but the program's own,
/// whose edits leave it, which the linked set is a function of (D1122.1).
/// `None` when Cargo can't describe the graph.
pub(crate) fn configuration_key(program: &Program) -> Option<String> {
    let graph = super::located::graph(program.manifest())?;
    let root = graph.root_package();
    let others = (0..graph.package_ids().count())
        .filter(|index| Some(*index) != root)
        .collect();
    let directory = program.manifest().parent().unwrap_or(Path::new("."));
    Some(key(&graph, &others, directory))
}

/// Each Rust file under `directory`, by its path and the digest of its
/// text, into `digest`. A file is read once per process while its length
/// and modification time stay, so the keys of a round's sets and cells,
/// and of the rounds after it, read a workspace's sources once.
pub(super) fn sources(directory: &Path, digest: &mut sha2::Sha256) {
    use sha2::Digest as _;
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut entries = entries.flatten().collect::<Vec<_>>();
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        let directory = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => path.is_dir(),
            Ok(kind) => kind.is_dir(),
            Err(_) => false,
        };
        if directory {
            sources(&path, digest);
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && let Some(text) = source_digest(&path)
        {
            digest.update(path.as_os_str().as_encoded_bytes());
            digest.update([0]);
            digest.update(text);
        }
    }
}

/// The digest of the text of the file at `path`, kept for the process
/// while the file's length and modification time stay.
fn source_digest(path: &Path) -> Option<[u8; 32]> {
    use sha2::Digest as _;
    use std::sync::{Mutex, OnceLock};
    type Stamp = (u64, Option<std::time::SystemTime>);
    type Digests = std::collections::HashMap<std::path::PathBuf, (Stamp, [u8; 32])>;
    static DIGESTS: OnceLock<Mutex<Digests>> = OnceLock::new();
    let metadata = std::fs::metadata(path).ok()?;
    let stamp = (metadata.len(), metadata.modified().ok());
    let digests = DIGESTS.get_or_init(Mutex::default);
    if let Ok(known) = digests.lock()
        && let Some((kept, digest)) = known.get(path)
        && *kept == stamp
    {
        return Some(*digest);
    }
    let text = std::fs::read(path).ok()?;
    let digest: [u8; 32] = sha2::Sha256::digest(&text).into();
    if let Ok(mut known) = digests.lock() {
        known.insert(path.to_path_buf(), (stamp, digest));
    }
    Some(digest)
}

/// `prepared` as its file holds it: one item per line, its module's path
/// and its name apart by a tab.
fn written(prepared: &Prepared) -> String {
    let mut text = String::new();
    for (path, names) in &prepared.modules {
        let module = path
            .iter()
            .map(ImmutableString::as_str)
            .collect::<Vec<_>>()
            .join("::");
        for name in names {
            text.push_str(&module);
            text.push('\t');
            text.push_str(name);
            text.push('\n');
        }
    }
    for path in &prepared.paths {
        text.push_str(path);
        text.push('\n');
    }
    for (spelled, bound) in &prepared.spellings {
        text.push_str(spelled);
        text.push(SPELLED);
        text.push_str(bound);
        text.push('\n');
    }
    for (spelled, (module, name)) in &prepared.sourced {
        text.push(SOURCED);
        text.push_str(spelled);
        text.push('\t');
        text.push_str(&module.join("::"));
        text.push('\t');
        text.push_str(name);
        text.push('\n');
    }
    for (trait_, owner, member, positions) in &prepared.held_calls {
        text.push(HELD);
        text.push_str(trait_);
        text.push('\t');
        text.push_str(owner);
        text.push('\t');
        text.push_str(member);
        text.push('\t');
        text.push_str(
            &positions
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
        text.push('\n');
    }
    for (owner, trait_) in &prepared.objected {
        text.push(OBJECTED);
        text.push_str(owner);
        text.push('\t');
        text.push_str(trait_);
        text.push('\n');
    }
    for (spelled, bound) in &prepared.routes {
        text.push(ROUTE);
        text.push_str(spelled);
        text.push('\t');
        text.push_str(bound);
        text.push('\n');
    }
    for (module, impls) in &prepared.instances {
        for (impl_, instances) in impls {
            for arguments in instances {
                text.push(INSTANCE);
                text.push_str(&module.join("::"));
                text.push('\t');
                text.push_str(impl_);
                for (parameter, ty) in arguments {
                    text.push('\t');
                    text.push_str(parameter);
                    text.push('=');
                    text.push_str(ty);
                }
                text.push('\n');
            }
        }
    }
    for module in &prepared.kept {
        text.push(KEPT);
        text.push_str(&module.join("::"));
        text.push('\n');
    }
    for (seed, inclusion) in &prepared.included {
        // An item with no name of its own still marks its seed.
        text.push(INCLUDED);
        text.push_str(seed);
        text.push('\n');
        for (module, name) in &inclusion.names {
            text.push(INCLUDED);
            text.push_str(seed);
            text.push('\t');
            text.push_str(&module.join("::"));
            text.push('\t');
            text.push_str(name);
            text.push('\n');
        }
        for follow in &inclusion.follows {
            text.push(FOLLOWS);
            text.push_str(seed);
            text.push('\t');
            text.push_str(follow);
            text.push('\n');
        }
        for part in &inclusion.parts {
            text.push(PART);
            text.push_str(seed);
            text.push('\t');
            text.push_str(part);
            text.push('\n');
        }
        if inclusion.private {
            text.push(PRIVATE);
            text.push_str(seed);
            text.push('\n');
        }
        if inclusion.alias {
            text.push(ALIAS);
            text.push_str(seed);
            text.push('\n');
        }
        if let Some(bound) = &inclusion.bound {
            text.push(BOUND);
            text.push_str(seed);
            text.push('\t');
            text.push_str(bound);
            text.push('\n');
        }
    }
    text
}

/// What starts a kept module's line in a prepared set's file: no path
/// starts with it.
const KEPT: char = '>';

/// What starts the line of a generic impl at an instance the
/// configuration fixes (D1130.2): its module, `impl#N` and each parameter
/// with its type, apart by tabs. A generic member's line has its
/// `impl#N::name` and each of its own arguments by its position
/// (D1131.2).
const INSTANCE: char = '@';

/// What starts a line of a from-source item's names, and of one item its
/// typed edges reach, in a prepared set's file (D1130.1).
const INCLUDED: char = '~';
const FOLLOWS: char = '^';

/// What starts the line of a type's impl, which runs from source with it,
/// and the line of an item whose use has no native form (D1137.1).
const PART: char = '&';
const PRIVATE: char = '!';

/// What starts the line of an item that is a type alias
/// (`Inclusion::alias`).
const ALIAS: char = ';';

/// What starts the line of where the build binds a from-source item
/// (`Inclusion::bound`).
const BOUND: char = '$';

/// What sets a module's other spelling apart from the path its items are
/// bound at on a line of a prepared set's file: no path holds it.
const SPELLED: char = '=';

/// What starts the line of an item's route: a program path to it through
/// a re-export, and the path it is bound at, apart by a tab (D1152.5).
const ROUTE: char = '%';

/// What starts the line of a route whose item runs from source: its
/// program path, the item's module and its name, apart by tabs
/// (`Prepared::sourced`).
const SOURCED: char = '*';

/// What starts the line of a recorded call the program's adapters hold
/// at each instance of its caller's trait the start holds: the trait's
/// path, the callee's type's path, the callee's name and the trait's
/// argument each of its type arguments is, apart by tabs
/// (`Prepared::held_calls`).
const HELD: char = '#';

/// What starts the line of a type a crate's body coerces a borrow of to a
/// crate trait's object: the type's path, or the name of `String` or a
/// primitive, and the trait's path, apart by a tab
/// (`Prepared::objected`).
const OBJECTED: char = '?';

/// What starts a held call's member where it is a field the callee's
/// impl's methods touch, which the program's adapters hold beside the
/// call (`reach::fixed::HeldField`, D1159.3): no member's name starts so.
pub(crate) const FIELD: char = '.';

/// The prepared set a file holds ([`written`]).
fn read(text: &str) -> Prepared {
    let mut prepared = Prepared::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(HELD) {
            let mut fields = rest.split('\t');
            if let (Some(trait_), Some(owner), Some(member), Some(positions)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
                && let Some(positions) = positions
                    .split(',')
                    .map(|position| position.parse::<usize>().ok())
                    .collect::<Option<Vec<_>>>()
            {
                prepared.held_calls.insert((
                    trait_.to_owned(),
                    owner.to_owned(),
                    member.to_owned(),
                    positions,
                ));
            }
            continue;
        }
        if let Some((owner, trait_)) = line
            .strip_prefix(OBJECTED)
            .and_then(|rest| rest.split_once('\t'))
        {
            prepared
                .objected
                .insert((owner.to_owned(), trait_.to_owned()));
            continue;
        }
        if let Some(rest) = line.strip_prefix(SOURCED) {
            let mut fields = rest.split('\t');
            if let (Some(spelled), Some(module), Some(name)) =
                (fields.next(), fields.next(), fields.next())
            {
                let module = module.split("::").map(ImmutableString::from).collect();
                prepared
                    .sourced
                    .insert(spelled.to_owned(), (module, name.to_owned()));
            }
            continue;
        }
        if let Some((spelled, bound)) = line
            .strip_prefix(ROUTE)
            .and_then(|rest| rest.split_once('\t'))
        {
            prepared.routes.insert(spelled.to_owned(), bound.to_owned());
            continue;
        }
        if let Some(rest) = line.strip_prefix(INSTANCE) {
            let mut fields = rest.split('\t');
            let (Some(module), Some(impl_)) = (fields.next(), fields.next()) else {
                continue;
            };
            let arguments = fields
                .filter_map(|field| field.split_once('='))
                .map(|(parameter, ty)| (parameter.to_owned(), ty.to_owned()))
                .collect();
            prepared
                .instances
                .entry(module.split("::").map(ImmutableString::from).collect())
                .or_default()
                .entry(impl_.to_owned())
                .or_default()
                .insert(arguments);
            continue;
        }
        if let Some(module) = line.strip_prefix(KEPT) {
            prepared
                .kept
                .insert(module.split("::").map(ImmutableString::from).collect());
            continue;
        }
        if let Some(rest) = line.strip_prefix(INCLUDED) {
            let mut fields = rest.split('\t');
            let seed = fields.next().unwrap_or_default();
            let inclusion = prepared.included.entry(seed.to_owned()).or_default();
            if let (Some(module), Some(name)) = (fields.next(), fields.next()) {
                inclusion.names.insert((
                    module.split("::").map(ImmutableString::from).collect(),
                    name.to_owned(),
                ));
            }
            continue;
        }
        if let Some((seed, follow)) = line
            .strip_prefix(FOLLOWS)
            .and_then(|rest| rest.split_once('\t'))
        {
            prepared
                .included
                .entry(seed.to_owned())
                .or_default()
                .follows
                .insert(follow.to_owned());
            continue;
        }
        if let Some((seed, part)) = line
            .strip_prefix(PART)
            .and_then(|rest| rest.split_once('\t'))
        {
            prepared
                .included
                .entry(seed.to_owned())
                .or_default()
                .parts
                .insert(part.to_owned());
            continue;
        }
        if let Some((seed, bound)) = line
            .strip_prefix(BOUND)
            .and_then(|rest| rest.split_once('\t'))
        {
            prepared.included.entry(seed.to_owned()).or_default().bound = Some(bound.to_owned());
            continue;
        }
        if let Some(seed) = line.strip_prefix(ALIAS) {
            prepared.included.entry(seed.to_owned()).or_default().alias = true;
            continue;
        }
        if let Some(seed) = line.strip_prefix(PRIVATE) {
            prepared
                .included
                .entry(seed.to_owned())
                .or_default()
                .private = true;
            continue;
        }
        if let Some((spelled, bound)) = line.split_once(SPELLED) {
            prepared
                .spellings
                .insert(spelled.to_owned(), bound.to_owned());
            continue;
        }
        let Some((module, name)) = line.split_once('\t') else {
            prepared.paths.insert(line.to_owned());
            continue;
        };
        let path = module.split("::").map(ImmutableString::from).collect();
        prepared
            .modules
            .entry(path)
            .or_default()
            .insert(name.to_owned());
    }
    prepared
}

#[cfg(test)]
mod tests {
    /// A source file read once is read again when it changes, so a
    /// key the memo of its digest gives follows an edit.
    #[test]
    fn an_edited_source_changes_the_sources_digest() {
        use sha2::Digest as _;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-prepared-{}-sources", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("nested")).unwrap();
        std::fs::write(root.join("nested/a.rs"), "fn a() {}").unwrap();
        let digest = || {
            let mut digest = sha2::Sha256::new();
            super::sources(&root, &mut digest);
            digest.finalize()
        };
        let first = digest();
        assert_eq!(digest(), first);
        std::fs::write(root.join("nested/a.rs"), "fn a() { 1; }").unwrap();
        assert_ne!(digest(), first);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A set made from cells of one format is never read for those of
    /// another, whose records hold more (D1126.3).
    #[test]
    fn a_change_of_the_cells_format_changes_a_sets_key() {
        use sha2::Digest as _;
        let key = |set, cells| super::formatted(set, cells).finalize();
        assert_eq!(key(1, 2), key(1, 2));
        assert_ne!(key(1, 2), key(1, 3));
        assert_ne!(key(1, 2), key(2, 2));
    }

    /// A concrete trait impl's member reached only with its whole impl
    /// joins the set only for a type the direct dependencies make
    /// nameable; one a text or record names, a seed type's, and a
    /// destructor's rule stay as they were (D1158.2).
    #[test]
    fn a_tail_types_trait_impl_joins_only_by_what_a_record_names() {
        use super::super::index::scope::{Canonical, ItemId, ModuleId};
        use super::super::reach::{Reached, TraitImpl};
        let ty = |item| ItemId {
            module: ModuleId {
                package: 0,
                module: 0,
            },
            item,
        };
        let member = |self_type, joined| Reached {
            canonical: Canonical {
                package: "glam".to_owned(),
                module: Vec::new(),
                name: "impl#0::add".to_owned(),
            },
            kind: super::super::index::package::Kind::Fn,
            generic: false,
            file: std::path::PathBuf::new(),
            bytes: 0..0,
            trait_impl: Some(TraitImpl::Other),
            self_type: Some(self_type),
            joined,
            pathed_trait: false,
            receiver: true,
        };
        let seeds = [ty(0)].into_iter().collect();
        assert!(!super::tail_join(&member(ty(0), true), &seeds));
        assert!(super::tail_join(&member(ty(1), true), &seeds));
        assert!(!super::tail_join(&member(ty(1), false), &seeds));
        let inherent = Reached {
            trait_impl: None,
            ..member(ty(1), true)
        };
        assert!(!super::tail_join(&inherent, &seeds));
    }

    /// A seed type's impl of a trait it writes through a path, as iced_wgpu's
    /// `impl graphics::Compositor for Compositor`, gives two methods: the
    /// one a recorded call names is bound, and the one reached only with
    /// the whole impl is not, nor is the impl's associated function left
    /// out, whose signature takes no `self` (D1157, D1158.2, #2698).
    #[test]
    fn a_pathed_trait_impls_method_is_bound_only_where_a_record_names_it() {
        use super::super::index::scope::Canonical;
        use super::super::reach::{Reached, TraitImpl};
        let member = |name: &str, joined, receiver| Reached {
            canonical: Canonical {
                package: "iced_wgpu".to_owned(),
                module: vec!["window".to_owned(), "compositor".to_owned()],
                name: format!("impl#0::{name}"),
            },
            kind: super::super::index::package::Kind::Fn,
            generic: false,
            file: std::path::PathBuf::new(),
            bytes: 0..0,
            trait_impl: Some(TraitImpl::Other),
            self_type: None,
            joined,
            pathed_trait: true,
            receiver,
        };
        let unrecorded = super::unrecorded_pathed_method;
        assert!(unrecorded(&member("configure_surface", true, true)));
        assert!(!unrecorded(&member("present", false, true)));
        assert!(!unrecorded(&member("with_backend", true, false)));
        let through_name = Reached {
            pathed_trait: false,
            ..member("configure_surface", true, true)
        };
        assert!(!unrecorded(&through_name));
    }

    /// A type of a private module is spelled by its crate root's
    /// re-export, and one with no path another crate can write by none. A
    /// private type only generic code holds is spelled by none, as its
    /// instances are the class's (D1143.2), and one a native type holds by
    /// its own path.
    #[test]
    fn a_private_modules_type_is_spelled_by_its_roots_reexport() {
        use super::super::index::scope::{Canonical, Crates};
        use super::super::reach::fixed::Fixed;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-prepared-{}-spelled", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("shapes/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"spelled\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n\n[dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(
            root.join("shapes/Cargo.toml"),
            "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n",
        )
        .unwrap();
        std::fs::write(
            root.join("shapes/src/lib.rs"),
            "mod background { pub struct Background; pub struct Hidden; }\n\
             pub use background::Background;\n\
             enum Control { Exit }\n\
             pub fn run<P>() { let _ = Control::Exit; }\n\
             enum Latch { Up }\n\
             pub struct Latched { latch: Latch }\n",
        )
        .unwrap();
        let main = "fn main() {}\n";
        std::fs::write(root.join("src/main.rs"), main).unwrap();
        let graph = super::super::located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
        let crates =
            Crates::new(graph, &[(Vec::new(), root.join("src/main.rs"), main)], None).unwrap();
        let shapes = (0..crates.graph().package_ids().count())
            .find(|index| !crates.is_program(*index))
            .unwrap();
        let roots = std::iter::once((shapes, "shapes".into())).collect();
        let direct = std::iter::once("shapes".to_owned()).collect();
        let fixed = |module: &[&str], name: &str| {
            Fixed::Item(
                Canonical {
                    package: crates.graph().package(shapes).id.clone(),
                    module: module.iter().map(|segment| (*segment).to_owned()).collect(),
                    name: name.to_owned(),
                },
                Vec::new(),
            )
        };
        let spelled = |module: &[&str], name: &str| {
            super::spelled(&crates, &roots, &direct, &fixed(module, name))
        };
        let background = spelled(&["background"], "Background");
        let hidden = spelled(&["background"], "Hidden");
        let control = spelled(&[], "Control");
        let latch = spelled(&[], "Latch");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(background.as_deref(), Some("shapes::Background"));
        assert_eq!(hidden, None);
        assert_eq!(control, None);
        assert_eq!(latch.as_deref(), Some("shapes::Latch"));
    }

    /// A module no other crate can name has no route, as iced_core's
    /// `overlay::group`, whose `Group` its parent re-exports: its crate is
    /// compiled unchanged (D1197.1). A public module's route is its own
    /// path.
    #[test]
    fn a_private_module_has_no_route_another_crate_reads() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-prepared-{}-routed", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("shapes/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"routed\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n\n[dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(
            root.join("shapes/Cargo.toml"),
            "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n",
        )
        .unwrap();
        std::fs::write(
            root.join("shapes/src/lib.rs"),
            "pub mod overlay { mod group { pub struct Group<T>(pub T); } pub use group::Group; }\n",
        )
        .unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        let graph = super::super::located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
        let route = |path: &[&str]| {
            graph
                .routed(
                    &path
                        .iter()
                        .map(|&segment| segment.into())
                        .collect::<Vec<_>>(),
                )
                .map(|route| route.join("::"))
        };
        let (private, public) = (
            route(&["shapes", "overlay", "group"]),
            route(&["shapes", "overlay"]),
        );
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(private, None);
        assert_eq!(public.as_deref(), Some("overlay"));
    }

    /// An opened module's `use` of a function the build binds only once a
    /// seed includes it is found: a from-source one, public or not, and a
    /// native one a private `use` names that the set binds nowhere. A bound
    /// native function and a public `use` of a native one stay (#2698).
    #[test]
    fn a_use_of_a_function_no_build_binds_unseeded_is_found() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-prepared-{}-unbound", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("shapes/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"unbound\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n\n[dependencies]\nshapes = { path = \"shapes\" }\n\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(
            root.join("shapes/Cargo.toml"),
            "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n",
        )
        .unwrap();
        std::fs::write(
            root.join("shapes/src/lib.rs"),
            "pub fn never<T>(value: T) -> T { value }\npub fn exit() {}\n\
             mod scale { pub(crate) fn compute() {} pub(crate) fn bound() {} }\n\
             pub mod metrics {\n    pub(crate) use crate::scale::{bound, compute};\n    \
             pub use crate::{exit, never};\n}\n",
        )
        .unwrap();
        let main = "fn main() {}\n";
        std::fs::write(root.join("src/main.rs"), main).unwrap();
        let graph = super::super::located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
        let package = graph
            .dependencies_of(graph.root_package().expect("the program's package"))
            .find(|(name, _)| *name == "shapes")
            .map(|(_, index)| index)
            .expect("the shapes package");
        let crates =
            super::Crates::new(graph, &[(Vec::new(), root.join("src/main.rs"), main)], None)
                .expect("the crates' index");
        let roots = std::collections::BTreeMap::from([(
            package,
            rawr_runtime::ImmutableString::from("shapes"),
        )]);
        let scale: Box<[rawr_runtime::ImmutableString]> =
            Box::from(["shapes".into(), "scale".into()]);
        let modules = std::collections::BTreeMap::from([(
            scale.clone(),
            std::collections::BTreeSet::from(["bound".to_owned()]),
        )]);
        let opened = std::collections::BTreeSet::from([(package, vec!["metrics".to_owned()])]);
        let mut unbound = super::unbound_uses(&crates, &roots, &modules, opened);
        let _ = std::fs::remove_dir_all(&root);
        unbound.sort();
        assert_eq!(
            unbound,
            [
                (
                    "shapes::metrics::compute".to_owned(),
                    (scale, "compute".to_owned())
                ),
                (
                    "shapes::metrics::never".to_owned(),
                    (Box::from(["shapes".into()]), "never".to_owned())
                ),
            ]
        );
    }

    /// A route whose item runs from source keeps that item's module and
    /// name through the set's file, so a later start reads which of a
    /// kept module's re-exports no seed includes (#2698).
    #[test]
    fn a_from_source_route_keeps_its_items_place_through_the_file() {
        let mut prepared = super::Prepared::default();
        let module = Box::from([rawr_runtime::ImmutableString::from("iced_core")]);
        prepared
            .sourced
            .insert("iced::never".to_owned(), (module, "never".to_owned()));
        prepared.routes.insert(
            "iced::never".to_owned(),
            "__rawr_source_iced_core::never".to_owned(),
        );
        // A type a crate's body coerces to a trait's object, with the trait
        // (D1157.2).
        prepared.objected.insert((
            "__rawr_source_iced_core::text::Input".to_owned(),
            "__rawr_source_iced_core::widget::operation::Focusable".to_owned(),
        ));
        let read = super::read(&super::written(&prepared));
        assert_eq!(read.objected, prepared.objected);
        assert_eq!(read.sourced, prepared.sourced);
        assert_eq!(read.routes, prepared.routes);
        assert!(read.modules.is_empty());
    }

    /// An item the check refused is bound no more in its configuration,
    /// and refusing it again adds nothing (D1120.4).
    #[test]
    fn a_refused_item_is_bound_no_more() {
        let directory =
            std::env::temp_dir().join(format!("rawr-prepared-refused-{}", std::process::id()));
        let refusals = directory.join("set.refused");
        let _ = std::fs::remove_file(&refusals);
        let module = ["objc2".into(), "__macro_helpers".into()];
        let mut prepared =
            super::read("objc2::__macro_helpers\tAllocFamily\nobjc2::__macro_helpers\tretain\n");
        assert!(super::refuse(&refusals, &module, &["AllocFamily"]));
        assert!(!super::refuse(&refusals, &module, &["AllocFamily"]));
        prepared = super::without_refused(prepared, refusals.clone());
        assert_eq!(
            prepared.modules[&module[..]].iter().collect::<Vec<_>>(),
            ["retain"]
        );
        assert!(prepared.refused(&module, "AllocFamily"));
        assert_eq!(prepared.refusals.as_deref(), Some(refusals.as_path()));
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A set computed while cells of calls are missing is kept by which
    /// were missing and read back naming them, so a later start reads it
    /// rather than walking again, and one that finds a cell written reads
    /// another file (D1132.1).
    #[test]
    fn a_set_computed_with_missing_calls_is_kept_by_which_were_missing() {
        let directory =
            std::env::temp_dir().join(format!("rawr-prepared-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("set");
        let cell = |name: &str| {
            (
                directory.join(name),
                directory.join(format!("{name}.calls")),
            )
        };
        let both = [cell("a"), cell("b")];
        let one = [cell("a")];
        assert_eq!(super::missing_kept(&file, &[]), file);
        let kept = super::missing_kept(&file, &both);
        assert_ne!(kept, file);
        assert_eq!(super::missing_kept(&file, &both), kept);
        assert_ne!(super::missing_kept(&file, &one), kept);
        std::fs::write(&kept, "iced_core::shell\tShell\n").unwrap();
        let refusals = super::refusals_of(&file);
        let read = super::kept(&kept, &refusals, &both).unwrap();
        assert_eq!(read.called, both);
        assert_eq!(
            read.modules[&["iced_core".into(), "shell".into()][..]]
                .iter()
                .collect::<Vec<_>>(),
            ["Shell"]
        );
        assert!(super::kept(&super::missing_kept(&file, &one), &refusals, &one).is_none());
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A binding the check lowered without its uses is kept beside the
    /// refusals with why, as the floor's `Layout::iter_mut` consumer and
    /// container's `Catalog::default` were dropped with no word, and the
    /// refusals, an input of the check, are left as they were (#2698).
    #[test]
    fn a_dropped_binding_is_kept_with_why_beside_the_refusals() {
        let directory =
            std::env::temp_dir().join(format!("rawr-prepared-dropped-{}", std::process::id()));
        let refusals = directory.join("set.refused");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let module = ["iced_widget".into(), "container".into()];
        let reason = "mismatched types: expected `Box<dyn Fn(&Theme)\n-> Style>`";
        assert!(super::refuse_dropped(
            &refusals,
            &module,
            "impl#9::default",
            reason
        ));
        assert!(!super::refuse_dropped(
            &refusals,
            &module,
            "impl#9::default",
            reason
        ));
        let text = std::fs::read_to_string(super::dropped_of(&refusals)).unwrap();
        assert_eq!(
            text,
            "iced_widget::container\timpl#9::default\tmismatched types: expected `Box<dyn Fn(&Theme) -> Style>`\n"
        );
        // The check's own input, the refusals, is untouched.
        assert!(!refusals.exists());
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A refusal is kept by the crates' API and the check's predicate, never
    /// by the build of rawr that found it, so a rebuild of rawr binds the
    /// item no more without checking it again (D1156.4), and the paths its
    /// bindings demanded are kept beside it.
    #[test]
    fn a_refusal_outlives_the_build_that_found_it() {
        let directory =
            std::env::temp_dir().join(format!("rawr-prepared-rebuilt-{}", std::process::id()));
        let file = directory.join("set");
        let module = ["iced_core".into(), "shell".into()];
        let set = "iced_core::shell\tReceipt\niced_core::shell\tShell\n";
        let refusals = super::refusals_of(&file);
        assert!(!refusals.to_string_lossy().contains(crate::import::BUILD));
        assert!(super::refuse(&refusals, &module, &["Receipt"]));
        let refused = super::without_refused(super::read(set), super::refusals_of(&file));
        assert!(refused.refused(&module, "Receipt"));
        assert_eq!(
            refused.modules[&module[..]].iter().collect::<Vec<_>>(),
            ["Shell"]
        );
        assert_eq!(
            super::demand_beside(&refusals),
            directory.join(format!("set.r{}.demand", super::REFUSALS))
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A runner's build of rawr is another build than its check's, so it
    /// binds the program with the refusals of the check its snapshot holds,
    /// as the check bound it: a kept module's import the check refused is
    /// gone from the runner's text too.
    #[test]
    fn a_runner_binds_with_the_refusals_of_its_programs_check() {
        let home =
            std::env::temp_dir().join(format!("rawr-prepared-checked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let directory = home.join("prepared");
        let directory = directory.as_path();
        let module = ["events".into(), "framed".into()];
        let set = "events::framed\tFramed\n";
        let own = super::refusals_of(&directory.join("set"));
        let runner = std::sync::Arc::new(super::without_refused(super::read(set), own));
        assert!(!runner.refused(&module, "Framed"));
        let checked = directory.join("set.0123.refused");
        let other = directory.join("other.0123.refused");
        let text = "events::framed\tFramed\nevents::framed\tuse parts::tally::Pinned;@40\n";
        let refused = super::refused_as_checked(runner, |beside| {
            assert_eq!(beside, directory);
            vec![
                (other.as_path(), "events::framed\tShown\n"),
                (checked.as_path(), text),
            ]
        });
        assert!(refused.refused(&module, "use parts::tally::Pinned;@40"));
        assert!(!refused.refused(&module, "Shown"));
        assert!(refused.modules[&module[..]].is_empty());
        assert_eq!(refused.refused_text.as_deref(), Some(text));
        assert_eq!(refused.refusals.as_deref(), Some(checked.as_path()));
        // The home held no such file, as after a check the store replays:
        // the runner writes the refusals it binds where it binds them, and
        // none it doesn't bind.
        assert_eq!(
            std::fs::read_to_string(&checked).ok().as_deref(),
            Some(text)
        );
        assert!(!other.exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_profile_flag_or_a_rustflags_cfg_gives_another_toolchain_key() {
        let root = std::env::temp_dir().join(format!("rawr-toolchain-key-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        let project = |name: &str, manifest: &str, config: Option<&str>| {
            let directory = root.join(name);
            std::fs::create_dir_all(directory.join(".cargo")).unwrap();
            std::fs::write(
                directory.join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{manifest}"),
            )
            .unwrap();
            if let Some(config) = config {
                std::fs::write(directory.join(".cargo/config.toml"), config).unwrap();
            }
            super::toolchain(&directory)
        };
        let text = |toolchain: &super::Toolchain| toolchain.text().to_owned();
        let plain = text(&project("plain", "", None));
        let unchecked = text(&project(
            "unchecked",
            "[profile.dev]\ndebug-assertions = false\n",
            None,
        ));
        let flagged = text(&project(
            "flagged",
            "",
            Some("[build]\nrustflags = [\"--cfg\", \"rawr_key_test\"]\n"),
        ));
        // A project that builds for another target keys its entries by
        // that target and its options, never by the host's (D1153.7).
        let crossed = text(&project(
            "crossed",
            "",
            Some("[build]\ntarget = \"wasm32-unknown-unknown\"\n"),
        ));
        let keys: std::collections::BTreeSet<&str> =
            [&*plain, &*unchecked, &*flagged, &*crossed].into();
        assert_eq!(keys.len(), 4);
        assert!(plain.lines().any(|line| line == "debug_assertions"));
        assert!(!plain.lines().any(|line| line.starts_with("host:")));
        assert!(!unchecked.lines().any(|line| line == "debug_assertions"));
        assert!(flagged.lines().any(|line| line == "rawr_key_test"));
        assert!(crossed
            .lines()
            .any(|line| line == "target: wasm32-unknown-unknown"));
        assert!(crossed.lines().any(|line| line == "target_arch=\"wasm32\""));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `[profile.dev.package."*"]` sets the flags of every package outside
    /// the workspace and `[profile.dev.package.<name>]` one package's, so
    /// the key of a crate an override reaches is another (D1153.7).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_package_override_gives_its_crate_other_profile_flags() {
        let root =
            std::env::temp_dir().join(format!("rawr-toolchain-override-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"own\"\nversion = \"0.1.0\"\n\n\
             [profile.dev.package.\"*\"]\noverflow-checks = false\n\n\
             [profile.dev.package.own]\ndebug-assertions = false\n",
        )
        .unwrap();
        let toolchain = super::toolchain(&root);
        let flags = |name: &str, directory: std::path::PathBuf, source: Option<&str>| {
            let package = super::super::located::Package::fixture(name, directory, source);
            let flags = toolchain.profile_of(&package);
            [flags[1].clone(), flags[3].clone()]
        };
        assert_eq!(
            flags("own", root.clone(), None),
            ["debug-assertions=off", "overflow-checks=on"]
        );
        assert_eq!(
            flags(
                "serde",
                root.join("registry/serde"),
                Some("registry+https://index")
            ),
            ["debug-assertions=on", "overflow-checks=off"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The build binds a type of a private module at its crate root's
    /// re-export, a type of a public module at its own path, both from the
    /// program's hidden dependency on a crate it names by none of its own
    /// and from the crate's name where it does: one identity, whichever
    /// path wrote it (D1156.1).
    #[test]
    fn an_item_is_bound_at_its_crates_public_path_by_the_programs_name_for_the_crate() {
        use super::super::index::package::Namespace;
        use super::super::index::scope::{Crates, Resolved};
        use std::path::Path;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-prepared-{}-bound", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for directory in ["src", "outer/src", "shapes/src"] {
            std::fs::create_dir_all(root.join(directory)).unwrap();
        }
        let manifest = |name: &str, dependency: &str| {
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 publish = false\n\n[dependencies]\n{dependency}"
            )
        };
        std::fs::write(
            root.join("Cargo.toml"),
            manifest("program", "outer = { path = \"outer\" }\n\n[workspace]\n"),
        )
        .unwrap();
        std::fs::write(
            root.join("outer/Cargo.toml"),
            manifest("outer", "shapes = { path = \"../shapes\" }\n"),
        )
        .unwrap();
        std::fs::write(root.join("outer/src/lib.rs"), "pub use shapes;\n").unwrap();
        std::fs::write(root.join("shapes/Cargo.toml"), manifest("shapes", "")).unwrap();
        std::fs::write(
            root.join("shapes/src/lib.rs"),
            "mod size {\n    pub struct Size<T>(pub T);\n}\npub use size::Size;\n\
             pub mod tree {\n    pub struct Tree;\n}\n",
        )
        .unwrap();
        let main = "fn main() {}\n";
        std::fs::write(root.join("src/main.rs"), main).unwrap();
        let graph = super::super::located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
        let file = root.join("src/main.rs");
        let crates = Crates::new(graph, &[(Vec::new(), file, main)], None).unwrap();
        let shapes = crates
            .graph()
            .library_named("shapes")
            .expect("the shapes package");
        let canonical = |path: &[&str]| {
            let path = path
                .iter()
                .map(|segment| (*segment).to_owned())
                .collect::<Vec<_>>();
            let Some(Resolved::Item(item)) =
                crates.resolve(crates.root_of(shapes), &path, Namespace::Type)
            else {
                panic!("no {path:?}");
            };
            crates.canonical(item)
        };
        let size = canonical(&["Size"]);
        assert_eq!(size.module, ["size"]);
        let tree = canonical(&["tree", "Tree"]);
        let roots = std::collections::BTreeMap::new();
        let bound = |canonical, direct: &[&str]| {
            let direct = direct.iter().map(|name| (*name).to_owned()).collect();
            super::bound_at(&crates, &roots, &direct, canonical, Namespace::Type)
        };
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            bound(&size, &[]).as_deref(),
            Some("__rawr_source_shapes::Size")
        );
        assert_eq!(
            bound(&tree, &[]).as_deref(),
            Some("__rawr_source_shapes::tree::Tree")
        );
        assert_eq!(bound(&size, &["shapes"]).as_deref(), Some("shapes::Size"));
    }
}
