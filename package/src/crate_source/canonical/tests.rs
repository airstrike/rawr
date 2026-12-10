/// A crate's root file keeps its text and visibility, and gains a child
/// `__rawr` with a forwarder of its private function, constant, inherent
/// method and fields, its inline module's child before that module's
/// brace, a module naming each child's own, and the registry: a public
/// item and a generic function get none, and an item's `cfg` holds for
/// its forwarder. A tuple struct's private field is named by its index,
/// and an unsized one has no literal. A
/// private type a forwarder takes or gives, or a private static's, crosses
/// as its wrapper, whose methods are the type's; a forwarder that holds it
/// any other way is left out.
#[test]
fn a_crate_root_gains_the_forwarders_of_its_private_items_and_the_registry() {
    let text = "#![deny(missing_docs)]\n\
                //! fixture\n\
                /// t\n\
                pub struct Tinted { inner: u8, pub cache: u32 }\n\
                struct Cache(u8);\n\
                pub struct Slice(#[doc = \"s\"] [u8]);\n\
                fn helper(x: u32) -> u32 { x + 1 }\n\
                pub fn shown() -> u32 { 1 }\n\
                fn picked<T>(value: T) -> T { value }\n\
                #[cfg(unix)]\n\
                const LIMIT: u32 = 3;\n\
                impl Tinted { fn darker(&self, by: u8) -> u8 { self.inner - by } }\n\
                struct Counter { count: u32 }\n\
                impl Counter { fn bump(&self) -> u32 { self.count } }\n\
                static SHADED: Counter = Counter { count: 0 };\n\
                fn made() -> Counter { Counter { count: 5 } }\n\
                fn held(counters: Vec<Counter>) -> usize { counters.len() }\n\
                mod b {\n\
                    fn deeper(cache: &super::Tinted) -> u8 { 4 }\n\
                }\n\
                mod c;\n\
                mod gone;\n";
    let file = super::file(
        text,
        true,
        &|path| (path == ["c"]).then(String::new),
        &|path| path == ["b"],
    );
    let (before, after) = text.split_once("mod b {").unwrap_or_default();
    assert!(
        file.starts_with(&before.replacen("deny", "warn", 1)),
        "{file}"
    );
    assert!(after.ends_with("}\nmod c;\nmod gone;\n"), "{text}");
    assert!(file.contains("}\nmod c;\nmod gone;\n"), "{file}");
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub(crate) mod __rawr {",
        "use super::*;",
        "pub fn helper(__a0: u32) -> u32 { super::helper(__a0) }",
        "#[cfg(unix)]\npub const LIMIT: u32 = super::LIMIT;",
        "pub fn Tinted__darker(__a0: &Tinted, __a1: u8) -> u8 { Tinted::darker(__a0, __a1) }",
        "impl super::Tinted {\npub fn __rawr_field__inner(&self) -> &u8 { &self.inner }\n\
         pub fn __rawr_field_mut__inner(&mut self) -> &mut u8 { &mut self.inner }\n}",
        "pub fn __rawr_new__Tinted__inner__cache(__a0: u8, __a1: u32) -> Tinted { super::Tinted { inner: __a0, cache: __a1 } }",
        "pub fn __rawr_with__Tinted__cache(mut base: Tinted, value: u32) -> Tinted { base.cache = value; base }",
        "pub static SHADED: &'static Counter = unsafe { &*(&super::SHADED as *const super::Counter as *const Counter) };",
        "pub fn made() -> Counter { Counter(super::made()) }",
        "pub fn __rawr_field__count(&self) -> &u32 { &self.0.count }",
        "pub fn __rawr_new__Counter__count(__a0: u32) -> Counter { Counter(super::Counter { count: __a0 }) }",
        "pub fn __rawr_new__Cache__0(__a0: u8) -> Cache { Cache(super::Cache { 0: __a0 }) }",
        "pub fn __rawr_field__0(&self) -> &u8 { &self.0.0 }",
        "pub fn __rawr_with__Cache__0(mut base: Cache, value: u8) -> Cache { base.0.0 = value; base }",
        "impl super::Slice {\npub fn __rawr_field__0(&self) -> &[u8] { &self.0 }",
        "pub fn __rawr_with__Counter__count(mut base: Counter, value: u32) -> Counter { base.0.count = value; base }",
        "#[repr(transparent)]\npub struct Counter(super::Counter);",
        "pub fn bump(&self) -> u32 { super::Counter::bump(&self.0) }",
        "pub mod b { pub use super::super::b::__rawr::*; }",
        "pub mod c { pub use super::super::c::__rawr::*; }",
        "pub mod __rawr_registry { pub use crate::__rawr::*; }",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
    for absent in [
        "fn shown",
        "fn picked",
        "__rawr_new__Slice",
        "__rawr_field__cache",
        "fn held",
        "mod gone",
        "__rawr_items",
    ] {
        assert!(!generated.contains(absent), "{absent}\n{file}");
    }
    // The inline module's own child, its `super::` one step deeper.
    assert!(
        file.contains(
            "pub(super) mod __rawr {\n#[allow(unused_imports)]\nuse super::*;\n\
             pub mod __rawr_items { pub use super::super::*; }\n\
             pub fn deeper(__a0: &super::super::Tinted) -> u8 { super::deeper(__a0) }\n}\n}"
        ),
        "{file}"
    );
}

/// A private enum a public type's field holds gains its structural surface
/// (D1130.3) through its wrapper, as iced_runtime's `InternalHandle` in
/// `Handle`: a tuple variant's constructor and a unit variant's constant,
/// then its wrapper's methods, the discriminant read, each variant field's
/// projection shared and mutable, and its consuming into fields, which a
/// `Drop` impl takes away; an entry holding a field that can't cross is
/// left out. The public type's private field lends it as its method. A private
/// enum only generic code holds runs from source as
/// itself and gains none (D1143.1).
#[test]
fn a_private_enum_a_public_type_holds_gains_its_structural_surface() {
    let text = "pub struct Handle { internal: Internal }\n\
                enum Internal { Manual(Flag), #[default] Idle, Shared { flag: Arc<Flag> }, Looped(Box<Self>), Pair(u8, Flag) }\n\
                pub struct Kept { dropped: Dropped }\n\
                enum Dropped { One(u8) }\n\
                impl Drop for Dropped { fn drop(&mut self) {} }\n\
                enum Control { Exit }\n\
                fn run<P>(control: Control) {}\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub fn Internal__Manual(__a0: Flag) -> Internal { Internal(super::Internal::Manual(__a0)) }",
        "pub const Internal__Idle: Internal = Internal(super::Internal::Idle);",
        "pub fn __rawr_is__Manual(&self) -> bool { matches!(self.0, super::Internal::Manual { .. }) }",
        "pub fn __rawr_field__Manual__0(&self) -> Option<&Flag> { match &self.0 { super::Internal::Manual { 0: field, .. } => Some(field), _ => None } }",
        "pub fn __rawr_field_mut__Shared__flag(&mut self) -> Option<&mut Arc<Flag>> { match &mut self.0 { super::Internal::Shared { flag: field, .. } => Some(field), _ => None } }",
        "pub fn __rawr_take__Manual(self) -> (Flag,) { match self.0 { super::Internal::Manual { 0: __a0 } => (__a0,), _ => unreachable!() } }",
        "#[repr(transparent)]\npub struct Internal(super::Internal);",
        "pub fn __rawr_field__internal(&self) -> &Internal { Internal::__rawr_of(&self.internal) }",
        "pub fn Dropped__One(__a0: u8) -> Dropped { Dropped(super::Dropped::One(__a0)) }",
        "pub fn __rawr_is__One(&self) -> bool",
        "pub fn __rawr_discriminant__Manual__Idle__Shared__Looped__Pair(&self) -> usize { match &self.0 { super::Internal::Manual { .. } => 0, super::Internal::Idle { .. } => 1, super::Internal::Shared { .. } => 2, super::Internal::Looped { .. } => 3, super::Internal::Pair { .. } => 4 } }",
        "pub fn __rawr_fields_mut__Pair(&mut self) -> Option<(&mut u8,&mut Flag,)> { match &mut self.0 { super::Internal::Pair { 0: __a0, 1: __a1 } => Some((__a0,__a1,)), _ => None } }",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
    // A field that holds the enum other than as itself can't cross.
    for absent in [
        "__rawr_take__One",
        "pub struct Control(",
        "Control__Exit",
        "fn Internal__Shared(",
        "fn Internal__Looped(",
        "__rawr_field__Looped__0",
        "__rawr_take__Looped",
    ] {
        assert!(!generated.contains(absent), "{absent}\n{file}");
    }
}

/// A crate's inner attributes that deny or forbid lints warn of them in
/// its copy, in the same bytes, so a copy of a crate that writes
/// `#![deny(missing_docs)]` or `#![forbid(unsafe_code)]` builds with its
/// generated items. An outer attribute and any other level stay as written.
#[test]
fn a_copys_denied_or_forbidden_lints_warn_in_the_same_bytes() {
    let text = "#![forbid(unsafe_code)]\n#![deny(missing_docs, warnings)]\n#![allow(dead_code)]\n\
                //! fixture\n\
                #[deny(unused)]\n\
                fn hidden() {}\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    let relaxed =
        "#![warn  (unsafe_code)]\n#![warn(missing_docs, warnings)]\n#![allow(dead_code)]\n\
                   //! fixture\n\
                   #[deny(unused)]\n\
                   fn hidden() {}\n";
    assert_eq!(relaxed.len(), text.len());
    assert!(file.starts_with(relaxed), "{file}");
}

/// A child module whose own file starts with `#![cfg(..)]` is named by its
/// parent's child under that `cfg`, as rustc compiles the module only
/// where it holds, and an unnamed `const _` gets no forwarder.
#[test]
fn a_child_files_own_cfg_holds_for_the_module_that_names_it() {
    assert_eq!(
        super::own_cfgs("#![cfg(feature = \"serde\")]\n#![allow(unused)]\nuse x::y;\n"),
        "#[cfg(feature = \"serde\")]\n"
    );
    let text =
        "mod serde;\nmod r#ref;\nconst _: () = ();\npub struct Node { next: Option<Box<Self>> }\n\
         pub struct Valid { types: Vec<r#ref::Info> }\n\
         #[cfg(feature = \"x\")]\nstruct Hidden { a: u8 }\n\
         #[cfg(feature = \"x\")]\nfn hidden(value: &Hidden) -> u8 { value.a }\n\
         struct Context<'a> { a: &'a u8 }\n\
         fn read(context: &Context) -> u8 { *context.a }\n";
    let file = super::file(
        text,
        true,
        &|path| match path {
            ["serde"] => Some("#[cfg(feature = \"serde\")]\n".to_owned()),
            ["ref"] => Some(String::new()),
            _ => None,
        },
        &|_| false,
    );
    assert!(
        file.contains("#[cfg(feature = \"serde\")]\npub mod serde {"),
        "{file}"
    );
    assert!(!file.contains("super::_"), "{file}");
    assert!(
        file.contains("pub mod r#ref { pub use super::super::r#ref::"),
        "{file}"
    );
    assert!(file.contains("-> &Option<Box<Node>>"), "{file}");
    assert!(file.contains("&Vec<super::r#ref::Info>"), "{file}");
    assert!(
        file.contains("#[cfg(feature = \"x\")]\n#[repr(transparent)]\npub struct Hidden("),
        "{file}"
    );
    assert!(!file.contains("pub struct Context("), "{file}");
}

/// A copy's manifest warns of each lint its `[lints]` denies or forbids,
/// in both of its forms, and keeps the rest.
#[test]
fn a_copys_manifest_lints_warn_where_they_forbid() {
    let text = "[package]\nname = \"held\"\n\n[workspace.lints.rust]\nunsafe_op_in_unsafe_fn = \"forbid\"\n\n[lints.rust]\nunsafe_code = \"forbid\"\nmissing_docs = { level = \"deny\", priority = -1 }\nunused = \"allow\"\n";
    let copied = super::manifest(text, std::path::Path::new("/held"), &[]);
    assert!(copied.contains("unsafe_code = \"warn\""), "{copied}");
    assert!(copied.contains("level = \"warn\""), "{copied}");
    assert!(copied.contains("unused = \"allow\""), "{copied}");
    assert!(!copied.contains("forbid"), "{copied}");
}

/// A copy's path dependency on another linked crate names that crate's
/// copy, so the program and the copy use one package; any other path
/// dependency names its original, absolute.
#[test]
fn a_copys_path_dependency_on_a_linked_crate_names_its_copy() {
    let text = "[package]\nname = \"natives\"\n\n[dependencies]\nparts = { path = \"/held/../parts\" }\nwidgets = { path = \"../widgets\" }\n";
    let opened = [(
        std::path::PathBuf::from("/held/../parts"),
        std::path::PathBuf::from("/rawr/opened-parts"),
    )];
    let copied = super::manifest(text, std::path::Path::new("/held"), &opened);
    assert!(copied.contains("path = \"/rawr/opened-parts\""), "{copied}");
    assert!(copied.contains("path = \"/held/../widgets\""), "{copied}");
}

/// Every copy depends on rawr's field crate at any version, which the
/// build patches in, so the copy names no path of rawr's (D1194.1); a
/// workspace's own manifest is left as it is.
#[test]
fn a_copy_depends_on_rawrs_field_crate() {
    let text = "[package]\nname = \"natives\"\n";
    let copied = super::manifest(text, std::path::Path::new("/held"), &[]);
    assert!(
        copied.contains("__rawr_field = { package = \"rawr-field\", version = \"*\" }"),
        "{copied}"
    );
    let text = "[workspace]\nmembers = [\"core\"]\n";
    let copied = super::manifest(text, std::path::Path::new("/held"), &[]);
    assert!(!copied.contains("__rawr_field"), "{copied}");
}

/// A copied member of a tree's workspace names its root, so Cargo reads
/// the copy's root wherever the copy lives, though a workspace above the
/// copy is read first (winit's `dpi` below a home in rawr's `target`). A
/// root and a package of no workspace in the tree are left as written.
#[test]
fn a_copied_member_names_its_trees_workspace_root() {
    let tree = std::env::temp_dir().join(format!("rawr-canonical-rooted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tree);
    let copy = tree.with_extension("copy");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(tree.join("dpi")).unwrap();
    std::fs::create_dir_all(tree.join("tools/lone")).unwrap();
    std::fs::write(
        tree.join("Cargo.toml"),
        "[package]\nname = \"winit\"\n\n[workspace]\nmembers = [\"dpi\"]\nexclude = [\"tools\"]\n\n[workspace.package]\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        tree.join("dpi/Cargo.toml"),
        "[package]\nname = \"dpi\"\nedition.workspace = true\n",
    )
    .unwrap();
    std::fs::write(
        tree.join("tools/lone/Cargo.toml"),
        "[package]\nname = \"lone\"\n",
    )
    .unwrap();
    super::linked(&tree, &copy, &std::collections::BTreeMap::new(), None).unwrap();
    let read = |path: &str| std::fs::read_to_string(copy.join(path)).unwrap();
    let named = format!("workspace = \"{}\"", copy.display());
    assert!(
        read("dpi/Cargo.toml").contains(&named),
        "{}",
        read("dpi/Cargo.toml")
    );
    assert!(
        !read("Cargo.toml").contains("workspace = \""),
        "{}",
        read("Cargo.toml")
    );
    assert!(
        !read("tools/lone/Cargo.toml").contains("workspace"),
        "{}",
        read("tools/lone/Cargo.toml")
    );
    let _ = std::fs::remove_dir_all(&tree);
    let _ = std::fs::remove_dir_all(&copy);
}

/// A git checkout's copy names a sibling by the checkout's git source,
/// as Cargo reads a path dependency within a checkout, so a project's
/// `[patch]` of that source still replaces it (?play's shell in place of
/// iced's `iced_winit`). A path out of the tree stays a path.
#[test]
fn a_checkout_s_copy_names_its_siblings_by_their_git_source() {
    let tree = std::env::temp_dir().join(format!("rawr-canonical-git-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tree);
    let copy = tree.with_extension("copy");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(tree.join("core")).unwrap();
    std::fs::write(
        tree.join("Cargo.toml"),
        "[package]\nname = \"iced\"\n\n[dependencies]\niced_winit.workspace = true\n\n         [workspace]\nmembers = [\"core\", \"winit\"]\n\n[workspace.dependencies]\n         iced_winit = { version = \"0.15.0-dev\", path = \"winit\" }\n",
    )
    .unwrap();
    std::fs::write(
        tree.join("core/Cargo.toml"),
        "[package]\nname = \"iced_core\"\n\n[dependencies]\n         iced_futures = { path = \"../futures\" }\noutside = { path = \"../../outside\" }\n",
    )
    .unwrap();
    let git = super::Git::of(
        "git+https://github.com/iced-rs/iced?rev=be88873#be88873d38544455e26c7a104eb757da2cbbac6b",
    );
    super::linked(
        &tree,
        &copy,
        &std::collections::BTreeMap::new(),
        git.as_ref(),
    )
    .unwrap();
    let read = |path: &str| std::fs::read_to_string(copy.join(path)).unwrap();
    let named = "git = \"https://github.com/iced-rs/iced\", rev = \"be88873d38544455e26c7a104eb757da2cbbac6b\"";
    assert!(
        read("Cargo.toml").contains(&format!(
            "iced_winit = {{ version = \"0.15.0-dev\", {named} }}"
        )),
        "{}",
        read("Cargo.toml")
    );
    let core = read("core/Cargo.toml");
    assert!(
        core.contains(&format!("iced_futures = {{ {named} }}")),
        "{core}"
    );
    assert!(
        core.contains("outside = { path = \"../../outside\" }"),
        "{core}"
    );
    let _ = std::fs::remove_dir_all(&tree);
    let _ = std::fs::remove_dir_all(&copy);
}

/// A private type's method keeps its receiver's borrow as the crate
/// declares it, as crossbeam-utils' `SeqLock::write(&'static self)` gives a
/// guard that holds the `&'static` borrow, so its wrapper's method borrows
/// its receiver for as long and the copy builds.
#[test]
fn a_wrappers_method_keeps_its_receivers_declared_lifetime() {
    let text = "pub struct Cell { lock: SeqLock }\n\
                struct SeqLock { state: usize }\n\
                struct Guard { lock: &'static SeqLock }\n\
                impl SeqLock {\n    \
                    fn write(&'static self) -> Guard { Guard { lock: self } }\n    \
                    fn read(&self) -> usize { self.state }\n}\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub fn write(&'static self) -> Guard { Guard(super::SeqLock::write(&self.0)) }",
        "pub fn read(&self) -> usize { super::SeqLock::read(&self.0) }",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
}

/// A private enum's variant field with a doc comment is named without it,
/// as png's `FormatErrorInner::CrcMismatch { /// Stored CRC32 value
/// crc_val: u32 }`, and a private function whose parameters carry a `cfg`,
/// as async-io's `set_nonblocking(#[cfg(unix)] fd: BorrowedFd<'_>,
/// #[cfg(windows)] fd: BorrowedSocket<'_>)`, forwards with the parameter
/// whose `cfg` holds at the target, as rustc reads it.
#[test]
fn a_documented_variant_field_and_a_cfg_parameter_forward_as_rust_reads_them() {
    let text = "pub struct Error { inner: Inner }\n\
                enum Inner {\n    \
                    /// A mismatch.\n    \
                    Mismatch {\n        \
                        /// Stored value\n        \
                        stored: u32,\n        \
                        /* computed */ computed: u32,\n    },\n}\n\
                fn set(#[cfg(unix)] fd: u32, #[cfg(windows)] fd: u64) -> u8 { 0 }\n\
                fn plain(fd: u32) -> u8 { 0 }\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub fn __rawr_field__Mismatch__stored(&self) -> Option<&u32>",
        "pub fn __rawr_field__Mismatch__computed(&self) -> Option<&u32>",
        "pub fn plain(",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
    assert!(!generated.contains("Stored value"), "{file}");
    // The parameter whose `cfg` holds at the target is the forwarder's.
    let held = if cfg!(unix) { "u32" } else { "u64" };
    assert!(
        generated.contains(&format!(
            "pub fn set(__a0: {held}) -> u8 {{ super::set(__a0) }}"
        )),
        "{file}"
    );
    // A feature's `cfg`, which the copy shared by every configuration can't
    // settle, leaves the function out.
    let featured = "fn by_feature(#[cfg(feature = \"x\")] fd: u32) -> u8 { 0 }\n";
    let file = super::file(featured, true, &|_| None, &|_| false);
    assert!(!file.contains("pub fn by_feature("), "{file}");
}

/// A field whose array length shifts, as zune-jpeg's `lookup: [i32; 1 <<
/// HUFF_LOOKAHEAD]`, ends at its own `,`: a shift opens no generic
/// arguments, so the next field is its own, in a struct and in a variant.
#[test]
fn a_shift_in_an_array_length_ends_no_field_but_its_own() {
    let text = "pub struct Table {\n    \
                    lookup: [i32; 1 << LOOKAHEAD],\n    \
                    ac: Option<[i16; 1 << LOOKAHEAD]>,\n    \
                    values: [u8; 256],\n}\n\
                pub struct Kept { inner: Inner }\n\
                enum Inner { Shifted { lookup: [i32; 1 << LOOKAHEAD], values: Vec<u8> } }\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub fn __rawr_field__lookup(&self) -> &[i32; 1 << LOOKAHEAD]",
        "pub fn __rawr_field__ac(&self) -> &Option<[i16; 1 << LOOKAHEAD]>",
        "pub fn __rawr_field__values(&self) -> &[u8; 256]",
        "pub fn __rawr_field__Shifted__values(&self) -> Option<&Vec<u8>>",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
}

/// The shapes one start's keep-going build found in the union of iced's
/// examples' crates, each read as rustc reads it: an enum of no variants
/// (chrono's `Void`) gets no surface, a lint level under `cfg_attr`
/// (pulldown-cmark's `forbid(unsafe_code)`) warns as a plain one does, an
/// output a comment follows (exr's `-> Result<(usize, usize)> // ..`) ends
/// before it, and a type the module declares once per `cfg` (pulldown-
/// cmark's `struct LookupTable` beside `type LookupTable`) crosses no
/// forwarder, which a copy every configuration shares can't spell.
#[test]
fn the_unions_crate_shapes_copy_as_rustc_reads_them() {
    let text = "#![cfg_attr(not(feature = \"simd\"), forbid(unsafe_code))]\n\
                pub struct Held { void: Void }\n\
                enum Void {}\n\
                fn range(__a0: &mut [u64]) -> Result<(usize, usize), ()> // max and min\n{ Ok((0, 0)) }\n\
                #[cfg(feature = \"simd\")]\nstruct Table { simd: [u8; 16] }\n\
                #[cfg(not(feature = \"simd\"))]\ntype Table = [bool; 256];\n\
                fn create() -> Table { todo!() }\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    assert!(
        file.starts_with("#![cfg_attr(not(feature = \"simd\"), warn  (unsafe_code))]"),
        "{file}"
    );
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    assert!(!generated.contains("__rawr_discriminant"), "{file}");
    assert!(
        generated.contains(
            "pub fn range(__a0: &mut [u64]) -> Result<(usize, usize), ()> { super::range(__a0) }"
        ),
        "{file}"
    );
    assert!(!generated.contains("pub fn create("), "{file}");
}

/// A packed struct's field has no aligned place to borrow (E0793), so it is
/// read by copy, as aho-corasick's `#[derive(Clone, Copy)] #[repr(packed)]
/// struct Transition` is: a `Copy` field's accessor gives its value, and a
/// field that is no `Copy` type, or a `&mut` accessor, has none.
#[test]
fn a_packed_structs_copy_field_is_read_by_value() {
    let text = "pub struct Held { transition: Transition, named: Named }\n\
                #[derive(Clone, Copy, Default)]\n#[repr(packed)]\n\
                struct Transition { byte: u8, next: StateID }\n\
                #[repr(C, packed(2))]\n\
                struct Named { len: u32, name: String }\n";
    let file = super::file(text, true, &|_| None, &|_| false);
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub fn __rawr_field__next(&self) -> StateID { self.0.next }",
        "pub fn __rawr_field__byte(&self) -> u8 { self.0.byte }",
        "pub fn __rawr_field__len(&self) -> u32 { self.0.len }",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
    for absent in [
        "__rawr_field_mut__next",
        "__rawr_field__name(",
        "&self.0.next",
    ] {
        assert!(!generated.contains(absent), "{absent}\n{file}");
    }
}

/// A module whose declaration picks its file by `cfg_attr(.., path =
/// "..")`, as time's `sys::local_offset_at::imp` does, has each file it
/// may pick instrumented with its child, so the parent's child names one
/// whichever file rustc reads.
#[test]
fn each_file_a_cfg_attr_path_picks_for_a_module_gains_its_child() {
    let tree = std::env::temp_dir().join(format!("rawr-canonical-picked-{}", std::process::id()));
    let sys = tree.join("src/sys");
    std::fs::create_dir_all(&sys).unwrap();
    std::fs::write(
        tree.join("Cargo.toml"),
        "[package]\nname = \"picked\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        tree.join("src/lib.rs"),
        "mod sys;\npub fn at() -> u8 { sys::at() }\n",
    )
    .unwrap();
    std::fs::write(
        sys.join("mod.rs"),
        "#[cfg_attr(target_family = \"windows\", path = \"windows.rs\")]\n\
         #[cfg_attr(all(target_family = \"unix\", not(miri)), path = \"unix.rs\")]\n\
         mod imp;\npub(crate) fn at() -> u8 { imp::at() }\n",
    )
    .unwrap();
    for (name, value) in [("imp", 0), ("unix", 1), ("windows", 2)] {
        std::fs::write(
            sys.join(format!("{name}.rs")),
            format!("pub(super) fn at() -> u8 {{ helper() }}\nfn helper() -> u8 {{ {value} }}\n"),
        )
        .unwrap();
    }
    let instrumented = super::instrumented(&tree);
    std::fs::remove_dir_all(&tree).unwrap();
    for name in ["imp", "unix", "windows"] {
        let file = instrumented
            .get(&sys.join(format!("{name}.rs")))
            .unwrap_or_else(|| panic!("{name}.rs: {:?}", instrumented.keys()));
        assert!(
            file.contains("pub(super) mod __rawr {"),
            "{name}.rs\n{file}"
        );
        assert!(
            file.contains("pub fn helper() -> u8 { super::helper() }"),
            "{name}.rs\n{file}"
        );
    }
}

/// The conformance fixture's canonical copy builds with the places of
/// every field of every struct, public and private (D1193.2, D1193.6), and
/// code outside the crate finds each field where its offset says: the
/// projection's place is the parent's moved by the offset, at instances
/// that name only types, and the offset of a public field is rustc's.
#[test]
fn the_conformance_fixtures_copy_builds_with_every_place() {
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../importer/tests/fixtures/places-api")
        .canonicalize()
        .expect("the conformance fixture exists");
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "rawr-places-{}-{}",
        std::process::id(),
        line!()
    )));
    let copy = scratch.0.join("copy");
    for (path, text) in super::files(&fixture, &copy, &[]).expect("the fixture reads") {
        std::fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the copy's directory is made");
        std::fs::write(&path, text).expect("the copy's file is written");
    }
    let library = std::fs::read_to_string(copy.join("src/lib.rs")).expect("the copy's root reads");
    // A private-typed field's projection is written, though only its own
    // crate can name its type; an unsized field has no offset and a packed
    // field no projection.
    for written in [
        "fn __rawr_place__Concrete__secret",
        "fn __rawr_place__Shell__secret",
        "fn __rawr_place__Tagged__1",
        "fn __rawr_place__Holder__hidden",
        "fn __rawr_place__Hidden__depth",
        // A private-typed field's token is minted too, though only its own
        // crate can hold it (D1194.3).
        "fn __rawr_token__Concrete__secret",
        "fn __rawr_token__Hidden__depth",
    ] {
        assert!(library.contains(written), "{written}\n{library}");
    }
    for absent in [
        "__rawr_offset__Unsized__data",
        "__rawr_place__Packed",
        "__rawr_token__Unsized",
        "__rawr_token__Packed",
    ] {
        assert!(!library.contains(absent), "{absent}\n{library}");
    }
    let out = scratch.0.join("out");
    std::fs::create_dir_all(&out).expect("the output directory is made");
    let rustc = |arguments: &[&std::ffi::OsStr]| {
        let output = std::process::Command::new("rustc")
            .args(arguments)
            .output()
            .expect("rustc runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    // Every copy depends on rawr's field crate, its tokens' (D1194.1).
    let field = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../field/src/lib.rs");
    rustc(&[
        "--edition".as_ref(),
        "2024".as_ref(),
        "--crate-type".as_ref(),
        "rlib".as_ref(),
        "--crate-name".as_ref(),
        "rawr_field".as_ref(),
        "--out-dir".as_ref(),
        out.as_os_str(),
        field.as_os_str(),
    ]);
    let field = out.join("librawr_field.rlib");
    let aliased = format!("__rawr_field={}", field.display());
    let searched = format!("dependency={}", out.display());
    rustc(&[
        "--edition".as_ref(),
        "2024".as_ref(),
        "--crate-type".as_ref(),
        "rlib".as_ref(),
        "--crate-name".as_ref(),
        "places_api".as_ref(),
        "--extern".as_ref(),
        aliased.as_ref(),
        "--out-dir".as_ref(),
        out.as_os_str(),
        copy.join("src/lib.rs").as_os_str(),
    ]);
    let consumer = scratch.0.join("consumer.rs");
    std::fs::write(&consumer, CONSUMER).expect("the consumer is written");
    let rlib = out.join("libplaces_api.rlib");
    let extern_ = format!("places_api={}", rlib.display());
    let binary = out.join("consumer");
    let field = format!("rawr_field={}", field.display());
    rustc(&[
        "--edition".as_ref(),
        "2024".as_ref(),
        "--extern".as_ref(),
        extern_.as_ref(),
        "--extern".as_ref(),
        field.as_ref(),
        "-L".as_ref(),
        searched.as_ref(),
        "-o".as_ref(),
        binary.as_os_str(),
        consumer.as_os_str(),
    ]);
    let run = std::process::Command::new(&binary)
        .output()
        .expect("the consumer runs");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

/// Code outside the conformance fixture that reads each field through
/// its places, as the runner will, naming only type and const arguments.
const CONSUMER: &str = r#"
use core::mem::offset_of;
use places_api::__rawr_registry as r;
use places_api::*;

/// Where `field` sits in `parent`, in bytes.
fn at<P: ?Sized, F: ?Sized>(parent: &P, field: &F) -> usize {
    field as *const F as *const u8 as usize - parent as *const P as *const u8 as usize
}

macro_rules! placed {
    ($value:expr, $place:expr, $offset:expr) => {{
        let value = &$value;
        assert_eq!(at(value, $place(value)), $offset, stringify!($place));
    }};
}

struct Plain;
impl Window for Plain {}

fn main() {
    let concrete = made::concrete();
    placed!(concrete, r::__rawr_place__Concrete__count, r::__rawr_offset__Concrete__count());
    placed!(concrete, r::__rawr_place__Concrete__status, r::__rawr_offset__Concrete__status());
    placed!(concrete, r::__rawr_place__Concrete__name, r::__rawr_offset__Concrete__name());
    placed!(concrete, r::__rawr_place__Concrete__label, r::__rawr_offset__Concrete__label());
    placed!(concrete, r::__rawr_place__Concrete__boxed, r::__rawr_offset__Concrete__boxed());
    placed!(concrete, r::__rawr_place__Concrete__hidden, r::__rawr_offset__Concrete__hidden());
    placed!(concrete, r::__rawr_place__Concrete__marker, r::__rawr_offset__Concrete__marker());
    assert_eq!(*r::__rawr_place__Concrete__label(&concrete), "label");
    assert_eq!(**r::__rawr_place__Concrete__hidden(&concrete), 4);
    assert_eq!(r::__rawr_offset__Concrete__count(), offset_of!(Concrete, count));
    assert_eq!(r::__rawr_offset__Concrete__name(), offset_of!(Concrete, name));
    assert_eq!(r::__rawr_offset__Concrete__boxed(), offset_of!(Concrete, boxed));
    assert!(r::__rawr_offset__Concrete__secret() < size_of::<Concrete>());

    let generic = made::generic::<u16, 3>();
    placed!(generic, r::__rawr_place__Generic__items::<u16, 3>, r::__rawr_offset__Generic__items::<u16, 3>());
    placed!(generic, r::__rawr_place__Generic__first::<u16, 3>, r::__rawr_offset__Generic__first::<u16, 3>());
    placed!(generic, r::__rawr_place__Generic__boxed::<u16, 3>, r::__rawr_offset__Generic__boxed::<u16, 3>());
    placed!(generic, r::__rawr_place__Generic__marker::<u16, 3>, r::__rawr_offset__Generic__marker::<u16, 3>());
    assert_eq!(r::__rawr_offset__Generic__items::<u16, 3>(), offset_of!(Generic<u16, 3>, items));

    let mut bus = made::bus::<u16>();
    placed!(bus, r::__rawr_place__Bus__queue::<u16>, r::__rawr_offset__Bus__queue::<u16>());
    let (window, seen) = (Plain, 5_u32);
    let shell = made::shell(&mut bus, &window, &seen);
    // The struct's lifetimes are late: an instance names its types alone.
    let bus_place: for<'p, 'a> fn(&'p Shell<'a, u16>) -> &'p &'a mut Bus<u16> =
        r::__rawr_place__Shell__bus::<u16>;
    placed!(shell, bus_place, r::__rawr_offset__Shell__bus::<u16>());
    placed!(shell, r::__rawr_place__Shell__window::<u16>, r::__rawr_offset__Shell__window::<u16>());
    placed!(shell, r::__rawr_place__Shell__status::<u16>, r::__rawr_offset__Shell__status::<u16>());
    placed!(shell, r::__rawr_place__Shell__seen::<u16>, r::__rawr_offset__Shell__seen::<u16>());
    assert_eq!(**r::__rawr_place__Shell__seen::<u16>(&shell), 5);
    assert_eq!(r::__rawr_offset__Shell__status::<u16>(), offset_of!(Shell<'_, u16>, status));
    assert!(r::__rawr_offset__Shell__secret::<u16>() < size_of::<Shell<'_, u16>>());

    let tagged = made::tagged();
    placed!(tagged, r::__rawr_place__Tagged__0, r::__rawr_offset__Tagged__0());
    placed!(tagged, r::__rawr_place__Tagged__2, r::__rawr_offset__Tagged__2());
    assert_eq!(&**r::__rawr_place__Tagged__2(&tagged), "tag");
    assert!(r::__rawr_offset__Tagged__1() < size_of::<Tagged>());

    let _: fn(&Unsized) -> &[u8] = r::__rawr_place__Unsized__data;
    assert_eq!(r::__rawr_offset__Unsized__len(), 0);

    let sized = made::tail([1_u8, 2, 3]);
    placed!(*sized, r::__rawr_place__Tail__count::<[u8; 3]>, r::__rawr_offset__Tail__count::<[u8; 3]>());
    placed!(*sized, r::__rawr_place__Tail__tail::<[u8; 3]>, r::__rawr_offset__Tail__tail::<[u8; 3]>());
    let unsized_: Box<Tail<[u8]>> = sized;
    assert_eq!(r::__rawr_place__Tail__tail::<[u8]>(&unsized_), &[1, 2, 3]);
    assert_eq!(*r::__rawr_place__Tail__count::<[u8]>(&unsized_), 10);
    assert_eq!(r::__rawr_offset__Tail__count::<[u8]>(), offset_of!(Tail<[u8]>, count));

    let _ = made::packed();
    assert_eq!(r::__rawr_offset__Packed__tag(), 0);
    assert_eq!(r::__rawr_offset__Packed__size(), offset_of!(Packed, size));
    assert_eq!(r::__rawr_offset__Packed__size(), 1);

    let holder = made::holder();
    placed!(holder, r::nested::__rawr_place__Holder__level, r::nested::__rawr_offset__Holder__level());
    assert_eq!(*r::nested::__rawr_place__Holder__level(&holder), 14);
    assert!(r::nested::__rawr_offset__Holder__hidden() < size_of::<nested::Holder>());
    assert_eq!(r::nested::__rawr_offset__Hidden__depth(), 0);

    // Each field's token, minted in its own module, sits at the field's
    // offset and reads it, a lifetime-carrying struct's under its one
    // family (D1194.2, D1193.4).
    let count: rawr_field::Field<Concrete, u32> = r::__rawr_token__Concrete__count();
    assert_eq!(count.offset(), r::__rawr_offset__Concrete__count());
    assert_eq!(count.name(), "Concrete.count");
    assert_eq!(*count.of(&concrete), 1);
    assert_eq!(**r::__rawr_token__Concrete__hidden().of(&concrete), 4);
    assert_eq!(r::__rawr_token__Concrete__marker().offset(), r::__rawr_offset__Concrete__marker());
    assert_eq!(*r::__rawr_token__Concrete__label().of(&concrete), "label");
    let items = r::__rawr_token__Generic__items::<u16, 3>();
    assert_eq!(items.offset(), offset_of!(Generic<u16, 3>, items));
    let bus: rawr_field::Member<
        r::__RawrFamily__Shell<u16>,
        rawr_field::Mut<rawr_field::Fixed<Bus<u16>>>,
    > = r::__rawr_token__Shell__bus::<u16>();
    assert_eq!(bus.offset(), r::__rawr_offset__Shell__bus::<u16>());
    assert_eq!(bus.name(), "Shell.bus");
    assert_eq!(*r::__rawr_token__Shell__status::<u16>().of(&shell), 6);
    assert_eq!(**r::__rawr_token__Shell__seen::<u16>().of(&shell), 5);
    // A field of a family of its own, no more visible than its module, is
    // held outside its crate by its key.
    assert_eq!(
        r::__rawr_keyed__Shell__window::<u16>().offset(),
        r::__rawr_offset__Shell__window::<u16>()
    );
    assert_eq!(&**r::__rawr_token__Tagged__2().of(&tagged), "tag");
    assert_eq!(
        r::__rawr_token__Tail__tail::<[u8; 3]>().offset(),
        r::__rawr_offset__Tail__tail::<[u8; 3]>()
    );
    assert_eq!(*r::nested::__rawr_token__Holder__level().of(&holder), 14);

    // A private-typed field's keyed token names no type, so code outside
    // the crate holds it, and it keys the frame its token's families do
    // (D1194.3).
    let secret: rawr_field::Keyed = r::__rawr_keyed__Concrete__secret();
    assert_eq!(secret.offset(), r::__rawr_offset__Concrete__secret());
    assert_eq!(secret.name(), "Concrete.secret");
    assert_eq!(r::__rawr_keyed__Tagged__1().offset(), r::__rawr_offset__Tagged__1());
    assert_eq!(r::nested::__rawr_keyed__Hidden__depth().offset(), 0);
    let keyed = r::__rawr_keyed__Shell__bus::<u16>();
    assert_eq!(keyed.parent(), std::any::TypeId::of::<r::__RawrFamily__Shell<u16>>());
    assert_eq!(keyed.field(), bus.keyed().field());
}
"#;
