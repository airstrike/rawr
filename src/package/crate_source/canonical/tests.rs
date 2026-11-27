/// A crate's root file keeps its text and visibility, and gains a child
/// `__rawr` with a forwarder of its private function, constant, inherent
/// method and fields, its inline module's child before that module's
/// brace, a module naming each child's own, and the registry: a public
/// item, a private type and a generic function get none, and an item's
/// `cfg` holds for its forwarder.
#[test]
fn a_crate_root_gains_the_forwarders_of_its_private_items_and_the_registry() {
    let text = "#![deny(missing_docs)]\n\
                //! fixture\n\
                /// t\n\
                pub struct Tinted { inner: u8, pub cache: u32 }\n\
                struct Cache(u8);\n\
                fn helper(x: u32) -> u32 { x + 1 }\n\
                pub fn shown() -> u32 { 1 }\n\
                fn picked<T>(value: T) -> T { value }\n\
                #[cfg(unix)]\n\
                const LIMIT: u32 = 3;\n\
                impl Tinted { fn darker(&self, by: u8) -> u8 { self.inner - by } }\n\
                mod b {\n\
                    fn deeper(cache: &super::Tinted) -> u8 { 4 }\n\
                }\n\
                mod c;\n\
                mod gone;\n";
    let file = super::file(text, true, &|path| path == ["c"]);
    let (before, after) = text.split_once("mod b {").unwrap_or_default();
    assert!(file.starts_with(before), "{file}");
    assert!(after.ends_with("}\nmod c;\nmod gone;\n"), "{text}");
    assert!(file.contains("}\nmod c;\nmod gone;\n"), "{file}");
    let generated = &file[file.find("pub(crate) mod __rawr").unwrap_or_default()..];
    for expected in [
        "pub(crate) mod __rawr {",
        "use super::*;",
        "pub fn helper(__a0: u32) -> u32 { super::helper(__a0) }",
        "#[cfg(unix)]\npub const LIMIT: u32 = super::LIMIT;",
        "pub fn Tinted__darker(__a0: &Tinted, __a1: u8) -> u8 { Tinted::darker(__a0, __a1) }",
        "pub fn Tinted__inner(value: &Tinted) -> &u8 { &value.inner }",
        "pub fn Tinted__new(__a0: u8, __a1: u32) -> Tinted { Tinted { inner: __a0, cache: __a1 } }",
        "pub mod b { pub use super::super::b::__rawr::*; }",
        "pub mod c { pub use super::super::c::__rawr::*; }",
        "pub mod __rawr_registry { pub use crate::__rawr::*; }",
    ] {
        assert!(generated.contains(expected), "{expected}\n{file}");
    }
    for absent in [
        "fn shown",
        "fn picked",
        "Cache",
        "Tinted__cache",
        "mod gone",
    ] {
        assert!(!generated.contains(absent), "{absent}\n{file}");
    }
    // The inline module's own child, its `super::` one step deeper.
    assert!(
        file.contains(
            "pub(super) mod __rawr {\n#[allow(unused_imports)]\nuse super::*;\n\
             pub fn deeper(__a0: &super::super::Tinted) -> u8 { super::deeper(__a0) }\n}\n}"
        ),
        "{file}"
    );
}
