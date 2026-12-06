//! std's own paths, kinds, stability, generics and impls, read from the
//! sysroot of the pinned toolchain (D711 step 1, D714.2). This crate holds
//! only the data, so rawr's runtime and rawr-import both embed it without
//! depending on each other (D1173); rawr's `std_table` reads it.
//!
//! The table is three sorted, tab-separated files and a stamp, which
//! `scripts/std-table.sh` writes with the importer's driver:
//!
//! - `paths.tsv`: `path  namespace  kind  stability  definition`, one line
//!   for every path a program can write into `std`, `core` and `alloc`,
//!   through every re-export. The namespace is `t`ype, `v`alue or `m`acro.
//!   A unit or tuple struct's constructor is its path in the value
//!   namespace, of kind `unit-struct` or `tuple-struct`, whose definition
//!   is the struct's.
//!   The definition is `=` when the path is the item's own.
//! - `items.tsv`: `definition  kind  stability  extra`, one line for each
//!   definition and each of its members (a trait's items, a type's inherent
//!   items, an enum's variants, a primitive's methods as `i64::pow`). For a
//!   type, trait or function, `extra` is its generics, as
//!   `K V S=std::hash::RandomState A=std::alloc::Global?allocator_api#32838`
//!   (a default after `=`, an unstable parameter's feature and issue after
//!   `?` and `#`); for a trait's member, `provided` or `required`; for an
//!   enum's variant, its position in the enum's declaration, then one more
//!   field, its declaration (`Left`, `Start(u64)`). A `#[non_exhaustive]`
//!   enum has one more field too, `non_exhaustive`. A trait
//!   and its members have one more field (D711 step 2): the trait's
//!   supertraits (`Eq + PartialOrd`), and each member's declaration as a
//!   program writes it (`fn from_str(s: &str) -> Result<Self, Self::Err>`,
//!   `type IntoIter: Iterator<Item = Self::Item>`), naming types by their
//!   public paths, bare for the prelude's. A type's inherent function
//!   (D711 step 4) has its impl's self type in `extra` where it isn't the
//!   type's own (`Option<&T>` of `copied`), and its declaration with its
//!   lifetimes and its impl's bounds: `fn iter(&self) -> std::slice::Iter<'_,
//!   T>`, `fn sort(&mut self) where T: Ord`. A free function has its
//!   declaration too, `fn read<P: AsRef<std::path::Path>>(path: P) ->
//!   Result<Vec<u8>, std::io::Error>`, and a type alias the type it names,
//!   `Result<T, std::io::Error>` (D711 step 6). A free or inherent
//!   constant has its declaration, `const UNIX_EPOCH:
//!   std::time::SystemTime`. Each impl that declares an inherent name
//!   gives it a line of its own, with its self type, so a member has as
//!   many lines as impls declare it: `fetch_add` of `Atomic<i8>`, of
//!   `Atomic<usize>`, ... A struct's public field has its position, then
//!   its declaration, `status: std::process::ExitStatus`.
//!
//! - `impls.tsv` (D711 step 3): `trait  key  self  arguments  generics
//!   where  associated`, one line per impl of a stable trait that stable
//!   Rust can name: the trait's definition, the self type's simplified key
//!   (a primitive's name, an ADT's definition, `&`, `&mut`, `[]`, `[;]`,
//!   `()`, or `_` for a blanket impl), the self type and the trait's
//!   arguments as a program writes them, the impl's type and const
//!   parameters (`T U const:N`), its where-clauses (`T: PartialEq<U>`) and
//!   its associated types (`Target = str`). Lists are split by `, ` outside
//!   brackets.
//!
//! A stability is `s`, or `u feature issue reason` with `-` for no issue
//! or reason. What differs by target (`arch`, `simd`, `os`) is left out.
//! `TOOLCHAIN` names the pinned nightly and the target the table was taken
//! for; the importer's tests check it is `CHANNEL`.

#![no_std]

/// `paths.tsv`: every path a program can write into `std`, `core` and
/// `alloc`.
pub static PATHS: &str = include_str!("paths.tsv");

/// `items.tsv`: each definition and each of its members.
pub static ITEMS: &str = include_str!("items.tsv");

/// `impls.tsv`: each impl of a stable trait that stable Rust can name.
pub static IMPLS: &str = include_str!("impls.tsv");

/// `TOOLCHAIN`: the pinned nightly and the target the table was taken for.
pub static TOOLCHAIN: &str = include_str!("TOOLCHAIN");
