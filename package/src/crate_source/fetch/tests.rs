use std::path::Path;

use super::Configuration;
use crate::crate_source::index::package::Namespace;
use crate::crate_source::index::scope::Crates;
use crate::crate_source::located;

/// Each path the check may meet, as `module::name` from its defining
/// crate's root with `+` when it runs from source, or `-` when it names no
/// crate item.
fn met(paths: &[(&str, Namespace)]) -> Vec<String> {
    configured(|configuration| {
        paths
            .iter()
            .map(|(path, namespace)| {
                let path = path.split("::").map(String::from).collect::<Vec<_>>();
                let Some(fetched) = configuration.item(&path, *namespace) else {
                    return "-".to_owned();
                };
                // The bytes are the item's own, in its file's text and its
                // module's alike.
                let text = configuration.text(&fetched).unwrap();
                let written = &text[fetched.bytes.clone()];
                let name = fetched.canonical.name.rsplit("::").next().unwrap();
                assert!(written.contains(name), "{written}");
                let module = configuration.module_text(&fetched).unwrap();
                assert_eq!(&module[fetched.bytes.clone()], written);
                let mut shown = fetched.canonical.module.clone();
                shown.push(fetched.canonical.name.clone());
                format!(
                    "{}{}",
                    shown.join("::"),
                    if fetched.from_source { "+" } else { "" }
                )
            })
            .collect()
    })
}

/// How many copies of the fixture this process made, so each test reads its
/// own.
static COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What `read` reads of the configuration of a copy of the crossing
/// fixture's crates.
fn configured<R>(read: impl FnOnce(&Configuration) -> R) -> R {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!(
            "rawr-fetch-{}-{}",
            std::process::id(),
            COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    crate::crate_source::fixture::copy_crossing(&root);
    let main = "fn main() {}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let crates = Crates::new(graph, &[(Vec::new(), root.join("src/main.rs"), main)], None).unwrap();
    let configuration = Configuration::new(crates);
    let read = read(&configuration);
    let _ = std::fs::remove_dir_all(&root);
    read
}

/// An inline module's text holds its own items alone, at their places in
/// the file it shares with its crate's root (D1187.3): `events::widgets`
/// holds `Container`, never the root's `pub use parts::tally;`, which a
/// piece of `widgets` would declare a second time.
#[test]
fn an_inline_module_s_text_holds_its_own_items_alone() {
    let (file, module) = configured(|configuration| {
        let path = ["events", "widgets", "Container"].map(String::from);
        let container = configuration.item(&path, Namespace::Type).unwrap();
        (
            configuration.text(&container).unwrap(),
            configuration.module_text(&container).unwrap(),
        )
    });
    assert_eq!(module.len(), file.len());
    assert!(file.contains("pub use parts::tally;"));
    assert!(!module.contains("pub use parts::tally;"));
    assert!(module.contains("pub struct Container<"));
}

/// The impl a read of a trait's associated const selects at a type of a
/// crate the program names no path to is found in the self type's crate,
/// where Rust's orphan rule may put it beside the trait's, and gives the
/// const: `relay::lamp::Lamp<relay::lamp::Wick>` of relay's impl of parts's `Shaded`,
/// spelled from relay's own crate as iced_renderer's fallback `Renderer`
/// is spelled `iced_widget::renderer::fallback::Renderer<..>` (D1197.2).
#[test]
fn an_impl_in_its_self_types_crate_gives_its_associated_const() {
    let written = configured(|configuration| {
        let trait_path = ["__rawr_source_relay", "core", "shade", "Shaded"].map(String::from);
        let Some(super::Selected::Written(member)) =
            configuration.impl_member(&trait_path, "relay::lamp::Lamp<relay::lamp::Wick>", "SHADE")
        else {
            panic!("relay's impl gives the const");
        };
        let text = configuration.text(&member.fetched).unwrap();
        text[member.fetched.bytes.clone()].to_owned()
    });
    assert_eq!(written, "const SHADE: u8 = A::SHADE;");
}

/// A path through a crate's segment, as a facade writes a crate no root
/// re-exports, `iced::__rawr_crate_iced_core__0_15_0_dev_<id>::renderer::Renderer`,
/// names the crate before its package's version (4c28a234e), so the impl
/// a call of the trait's member selects is found: `events::Theme`'s impl of
/// `layering::Layers` leaves `with_layer` to the trait.
#[test]
fn a_path_through_a_versioned_crate_segment_names_its_crate() {
    let selected = configured(|configuration| {
        let trait_path = [
            "events",
            "__rawr_crate_events__0_1_0_aad00aa3d23c6b8f",
            "layering",
            "Layers",
        ]
        .map(String::from);
        configuration.impl_member(&trait_path, "events::Theme", "with_layer")
    });
    assert!(matches!(selected, Some(super::Selected::Default)));
}

/// A path resolves to the item it means, whatever spells it: a generic
/// function runs from source and a concrete one stays native, a concrete
/// type's generic inherent method runs from source and its concrete one
/// stays native, a re-export is the defining crate's item, a trait's
/// provided member runs from source, and a std path names no crate item.
#[test]
fn a_path_the_check_meets_is_the_item_it_means() {
    let value = Namespace::Value;
    assert_eq!(
        met(&[
            ("events::tinted::shade", value),
            ("events::tinted::plain", value),
            ("events::tinted::Style::retinted", value),
            ("events::tinted::Style::tint", value),
            ("events::tally::tallied", value),
            ("events::framed::Shown::held", value),
            ("events::framed::Shown::shown", value),
            ("std::mem::take", value),
        ]),
        [
            "tinted::shade+",
            "tinted::plain",
            "tinted::impl#2::retinted+",
            "tinted::impl#2::tint",
            "tally::tallied+",
            "framed::Shown::held+",
            "framed::Shown::shown",
            "-",
        ]
    );
}

/// A crate module's re-export of std's macro names std's macro, as rustc
/// resolves it: the crossing fixture's `parts::__private_api` writes `pub
/// use std::{format_args, stringify};`, as log's does, so
/// `$crate::__private_api::format_args!` is std's `format_args!`. A name
/// the module doesn't import from std names none.
#[test]
fn a_crate_modules_reexport_of_a_std_macro_is_std_s() {
    let found = configured(|configuration| {
        [
            "__rawr_source_parts::__private_api::format_args",
            "__rawr_source_parts::__private_api::print",
            "__rawr_source_parts::traced",
        ]
        .map(|path| {
            let path = path.split("::").map(String::from).collect::<Vec<_>>();
            configuration.std_macro(&path).map(|std| std.join("::"))
        })
    });
    assert_eq!(found, [Some("std::format_args".to_owned()), None, None]);
}

/// The impl a call of a trait's provided member selects for a private
/// type of another crate than the trait's, spelled through the program's
/// hidden dependency on its crate as a crate type run from source is
/// (`__rawr_source_relay::listed::Choice`), is found in that crate, where
/// the type's own module sees it (D1197.2), and leaves the member to the
/// trait, as iced_widget's private `overlay::menu::List` leaves iced_core's
/// `Widget::overlay`.
#[test]
fn a_private_types_impl_of_another_crates_trait_leaves_its_member_to_it() {
    let selected = configured(|configuration| {
        let trait_path = ["__rawr_source_relay", "core", "laid", "Laid"].map(String::from);
        configuration.impl_member(&trait_path, "__rawr_source_relay::listed::Choice", "laid")
    });
    assert!(matches!(selected, Some(super::Selected::Default)));
}
