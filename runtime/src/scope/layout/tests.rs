use std::any::{type_name, TypeId};
use std::cell::Cell;
use std::mem::offset_of;
use std::rc::Rc;

use super::{family, Error, Layouts, Literal, Malformed, Refused};
use crate::scope::{self, Family, Fixed, Mut};
use crate::std_value::type_id::Key;

const FLOOR: &str = "floor-a";

/// A record file's header, of the floor `FLOOR`.
fn header() -> String {
    format!("rawr.layout/v1\t{FLOOR}\n")
}

/// The `type` line of `T`, recorded as `key` of the family `family`, as
/// rustc lays it out here.
fn type_line<T>(key: &str, family: &str, drops: &str) -> String {
    format!(
        "type\t{key}\t{family}\t{}\t{}\t{}\t{drops}\n",
        type_name::<T>(),
        size_of::<T>(),
        align_of::<T>()
    )
}

/// The `field` line of a field `name` of the type `F` at `offset`, of the
/// family `family`.
fn field_line<F>(name: &str, offset: usize, family: &str) -> String {
    format!(
        "field\t{name}\t{offset}\t{}\t{}\t{}\t{family}\n",
        size_of::<F>(),
        align_of::<F>(),
        u8::from(std::mem::needs_drop::<F>())
    )
}

fn admit(text: &str) -> Layouts {
    // SAFETY: each test writes its records from rustc's own layout of its
    // types, with `offset_of!`, `size_of` and `align_of`.
    unsafe { Layouts::admit(text, FLOOR) }.expect("the test's records are well formed")
}

fn key(text: &str) -> Key {
    Key::new(text)
}

/// A crate's struct whose field `secret` is of a private type, which
/// rawr's crates can't name.
struct Tree {
    size: u32,
    secret: Secret,
}

struct Secret {
    depth: u16,
    weight: u64,
}

fn tree_records() -> String {
    [
        header(),
        type_line::<Tree>("dep::Tree", "dep::Tree", "none"),
        field_line::<u32>("size", offset_of!(Tree, size), "u32"),
        field_line::<Secret>("secret", offset_of!(Tree, secret), "dep::Secret"),
        type_line::<Secret>("dep::Secret", "dep::Secret", "none"),
        field_line::<u16>("depth", offset_of!(Secret, depth), "u16"),
        field_line::<u64>("weight", offset_of!(Secret, weight), "u64"),
    ]
    .concat()
}

/// A private field's token, minted from its record, projects the field
/// of a lent value at rustc's offset, and so does a field of a private
/// type's field, whose frames take a marker key. A typed token of the
/// same field finds the same frame (D1197.3–4, D1163.3).
#[test]
fn a_recorded_token_projects_a_private_field() {
    let layouts = admit(&tree_records());
    // SAFETY: `Fixed<Tree>::Of<'x>` is `Tree`, which `dep::Tree` names.
    unsafe { layouts.bind::<Fixed<Tree>>(&family::Key::new("dep::Tree")) }.unwrap();
    // SAFETY: as above; the bind is refused, since `u64` is not the
    // recorded `Tree`.
    let unlike = unsafe { layouts.bind::<Fixed<u64>>(&family::Key::new("dep::Tree")) };
    assert!(matches!(unlike, Err(Error::Unlike { .. })));

    let size = layouts.token(&key("dep::Tree"), "size").unwrap();
    assert_eq!(size.offset(), offset_of!(Tree, size));
    assert_eq!(size.name(), "Tree.size");
    let secret = layouts.token(&key("dep::Tree"), "secret").unwrap();
    assert_eq!(secret.offset(), offset_of!(Tree, secret));
    let weight = layouts.token(&key("dep::Secret"), "weight").unwrap();
    assert_eq!(weight.offset(), offset_of!(Secret, weight));
    assert_eq!(
        layouts.token(&key("dep::Tree"), "missing").unwrap_err(),
        Error::NoField {
            owner: key("dep::Tree"),
            field: "missing".into()
        }
    );

    let mut tree = Tree {
        size: 1,
        secret: Secret {
            depth: 2,
            weight: 3,
        },
    };
    scope::lend::<Fixed<Tree>, _>(&mut tree, |n| {
        let size_frame = scope::keyed_field(n, size).unwrap().unwrap();
        let typed = rawr_field::field!(Tree, size);
        assert_eq!(scope::field(n, typed), Ok(Some(size_frame)));
        let secret_frame = scope::keyed_field(n, secret).unwrap().unwrap();
        let weight_frame = scope::keyed_field(secret_frame, weight).unwrap().unwrap();
        scope::with::<Fixed<u32>, _>(size_frame, |size| {
            scope::with::<Fixed<u64>, _>(weight_frame, |weight| *weight += 10).unwrap();
            *size = 7;
        })
        .unwrap();
        // The private type's frame is claimed by its marker key alone.
        let claim = scope::claim(secret_frame, secret.field(), true).unwrap();
        // SAFETY: the claim is shared and the frame holds the `Secret` the
        // record's offset projects.
        let depth = unsafe { (*claim.place().cast::<Secret>()).depth };
        assert_eq!(depth, 2);
        drop(claim);
        assert_eq!(scope::keyed_field(size_frame, weight), Ok(None));
    });
    assert_eq!((tree.size, tree.secret.weight), (7, 13));
}

#[derive(Default)]
struct Bus(Vec<u32>);

/// A crate's struct that carries a lifetime, with a private reference
/// field.
struct Shell<'a> {
    bus: &'a mut Bus,
    status: u8,
}

struct ShellF;

impl Family for ShellF {
    type Of<'x> = Shell<'x>;
}

/// A private `&'a mut Bus` field's token, from its record, is a pointer's
/// frame whose referent `scope::deref` reborrows, as `self.bus.push(m)`
/// does, beside a sibling field (D1193.4, D1197.3).
#[test]
fn a_recorded_reference_field_reaches_its_referent() {
    let text = [
        header(),
        type_line::<Shell<'static>>("dep::Shell", "dep::Shell<'x>", "none"),
        field_line::<&mut Bus>("bus", offset_of!(Shell<'static>, bus), "&'x mut dep::Bus"),
        field_line::<u8>("status", offset_of!(Shell<'static>, status), "u8"),
    ]
    .concat();
    let layouts = admit(&text);
    // SAFETY: `ShellF::Of<'x>` is `Shell<'x>`, and `Mut<Fixed<Bus>>::Of<'x>`
    // is `&'x mut Bus`, the types the families spell.
    unsafe {
        layouts
            .bind::<ShellF>(&family::Key::new("dep::Shell<'x>"))
            .unwrap();
        layouts
            .bind::<Mut<Fixed<Bus>>>(&family::Key::new("&'x mut dep::Bus"))
            .unwrap();
    }
    let bus = layouts.token(&key("dep::Shell"), "bus").unwrap();
    let status = layouts.token(&key("dep::Shell"), "status").unwrap();

    let mut held = Bus::default();
    let mut shell = Shell {
        bus: &mut held,
        status: 0,
    };
    scope::lend::<ShellF, _>(&mut shell, |n| {
        let pointer = scope::keyed_field(n, bus).unwrap().unwrap();
        let referent = scope::deref::<Mut<Fixed<Bus>>>(pointer).unwrap();
        let status = scope::keyed_field(n, status).unwrap().unwrap();
        scope::with::<Fixed<Bus>, _>(referent, |bus| {
            scope::with::<Fixed<u8>, _>(status, |status| *status = 1).unwrap();
            assert_eq!(
                scope::with_ref::<Mut<Fixed<Bus>>, _>(pointer, |_| ()),
                Err(scope::Error::Busy)
            );
            bus.0.push(3);
        })
        .unwrap();
    });
    assert_eq!(shell.status, 1);
    assert_eq!(held.0, [3]);
}

/// iced's `Tag(TypeId)`, whose field is private.
struct Tag(TypeId);

/// A private literal native code holds is built in native storage at its
/// recorded offset, and passes to native code by value (D1197.3).
#[test]
fn a_private_literal_is_built_in_native_storage() {
    let text = [
        header(),
        type_line::<Tag>("dep::Tag", "dep::Tag", "none"),
        field_line::<TypeId>("0", offset_of!(Tag, 0), "core::any::TypeId"),
    ]
    .concat();
    let layouts = admit(&text);
    // SAFETY: `Fixed<Tag>::Of<'x>` is `Tag`.
    unsafe { layouts.bind::<Fixed<Tag>>(&family::Key::new("dep::Tag")) }.unwrap();

    let mut literal = Literal::new(&layouts, &key("dep::Tag")).unwrap();
    assert!(matches!(
        literal.write("0", 5_u32),
        Err(Error::Mismatch(place)) if &*place == "Tag.0"
    ));
    literal.write("0", TypeId::of::<u8>()).unwrap();
    assert_eq!(
        literal.write("0", TypeId::of::<u16>()),
        Err(Error::Written("Tag.0"))
    );
    let tag = literal.finish().unwrap();
    assert_eq!(tag.key(), &key("dep::Tag"));
    let tag = tag.take::<Tag>().unwrap();
    assert_eq!(tag.0, TypeId::of::<u8>());
}

/// Counts its drops.
struct Counted(Rc<Cell<usize>>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

/// A private type whose fields alone need a drop.
struct Pair {
    left: Counted,
    right: Counted,
}

/// A struct that holds a private type's value.
struct Holder {
    pair: Pair,
    tag: u8,
}

/// A private type that implements `Drop`.
struct Guard {
    inner: Counted,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.inner.0.set(self.inner.0.get() + 100);
    }
}

fn drop_records() -> Layouts {
    let text = [
        header(),
        type_line::<Pair>("dep::Pair", "dep::Pair", "fields"),
        field_line::<Counted>("left", offset_of!(Pair, left), "dep::Counted"),
        field_line::<Counted>("right", offset_of!(Pair, right), "dep::Counted"),
        type_line::<Holder>("dep::Holder", "dep::Holder", "fields"),
        field_line::<Pair>("pair", offset_of!(Holder, pair), "dep::Pair"),
        field_line::<u8>("tag", offset_of!(Holder, tag), "u8"),
        type_line::<Guard>("dep::Guard", "dep::Guard", "own"),
        field_line::<Counted>("inner", offset_of!(Guard, inner), "dep::Counted"),
    ]
    .concat();
    let layouts = admit(&text);
    // SAFETY: `Fixed<Counted>::Of<'x>` is `Counted`.
    unsafe { layouts.bind::<Fixed<Counted>>(&family::Key::new("dep::Counted")) }.unwrap();
    layouts
}

/// A pair literal of the counter `drops`, finished.
fn pair<'l>(layouts: &'l Layouts, drops: &Rc<Cell<usize>>) -> super::Native<'l> {
    let mut pair = Literal::new(layouts, &key("dep::Pair")).unwrap();
    pair.write("left", Counted(drops.clone())).unwrap();
    pair.write("right", Counted(drops.clone())).unwrap();
    pair.finish().unwrap()
}

/// Each field written into native storage is dropped exactly once: with
/// an unfinished literal, with a finished value native code doesn't take,
/// through a private type's literal moved into another, and by native
/// code when it takes the value (D1197.3).
#[test]
fn a_native_literals_fields_drop_exactly_once() {
    let drops = Rc::new(Cell::new(0));

    let layouts = drop_records();
    let mut unfinished = Literal::new(&layouts, &key("dep::Pair")).unwrap();
    unfinished.write("left", Counted(drops.clone())).unwrap();
    assert_eq!(
        unfinished.finish().err(),
        Some(Error::Unwritten("Pair.right"))
    );
    assert_eq!(drops.replace(0), 1);

    // `Pair` is private here: its frames and literals take a marker, and
    // its value drops field by field.
    drop(pair(&layouts, &drops));
    assert_eq!(drops.replace(0), 2);

    let mut holder = Literal::new(&layouts, &key("dep::Holder")).unwrap();
    holder.put("pair", pair(&layouts, &drops)).unwrap();
    holder.write("tag", 4_u8).unwrap();
    drop(holder.finish().unwrap());
    assert_eq!(drops.replace(0), 2);

    let mut holder = Literal::new(&layouts, &key("dep::Holder")).unwrap();
    holder.put("pair", pair(&layouts, &drops)).unwrap();
    drop(holder);
    assert_eq!(drops.replace(0), 2);

    // `Guard` implements `Drop` and nothing binds it, so rawr can't drop
    // it, and builds none.
    assert_eq!(
        Literal::new(&layouts, &key("dep::Guard")).err(),
        Some(Error::Undroppable(key("dep::Guard")))
    );

    let layouts = drop_records();
    // SAFETY: each `Fixed<T>::Of<'x>` is `T`, which the family names.
    unsafe {
        layouts
            .bind::<Fixed<Holder>>(&family::Key::new("dep::Holder"))
            .unwrap();
        layouts
            .bind::<Fixed<Pair>>(&family::Key::new("dep::Pair"))
            .unwrap();
        layouts
            .bind::<Fixed<Guard>>(&family::Key::new("dep::Guard"))
            .unwrap();
    }
    let taken = pair(&layouts, &drops).take::<Pair>().unwrap();
    assert_eq!(drops.get(), 0);
    drop(taken);
    assert_eq!(drops.replace(0), 2);

    let mut holder = Literal::new(&layouts, &key("dep::Holder")).unwrap();
    holder.put("pair", pair(&layouts, &drops)).unwrap();
    holder.write("tag", 4_u8).unwrap();
    let holder = holder.finish().unwrap().take::<Holder>().unwrap();
    assert_eq!((holder.tag, drops.get()), (4, 0));
    drop(holder);
    assert_eq!(drops.replace(0), 2);

    let mut guard = Literal::new(&layouts, &key("dep::Guard")).unwrap();
    guard.write("inner", Counted(drops.clone())).unwrap();
    drop(guard.finish().unwrap());
    assert_eq!(drops.replace(0), 101);
}

/// Records of another floor's build are refused whole, and so is a
/// record whose fields overlap (D1149.3, D1197.3).
#[test]
fn records_of_another_floor_are_refused() {
    let other = tree_records().replace(FLOOR, "floor-b");
    // SAFETY: refused before any record is read.
    let refused = unsafe { Layouts::admit(&other, FLOOR) }.err();
    assert!(matches!(
        refused,
        Some(Refused::Digest { recorded, floor }) if &*recorded == "floor-b" && &*floor == FLOOR
    ));

    let overlapping = [
        header(),
        type_line::<Tree>("dep::Tree", "dep::Tree", "none"),
        field_line::<u32>("size", offset_of!(Tree, size), "u32"),
        field_line::<u32>("again", offset_of!(Tree, size), "u32"),
    ]
    .concat();
    // SAFETY: refused before any record is read.
    let refused = unsafe { Layouts::admit(&overlapping, FLOOR) }.err();
    assert!(matches!(
        refused,
        Some(Refused::Malformed {
            line: 2,
            reason: Malformed::Overlap
        })
    ));
}

/// A field's token is typed at the families its record's are bound to,
/// as a runner's adapter names them, and finds the frame `field!`'s does;
/// one read before any binding is no token of those families, and its
/// family stays the marker it took (D1197.4, D1163.4).
#[test]
fn a_bound_members_token_is_typed_at_its_families() {
    let layouts = admit(&tree_records());
    // SAFETY: `Fixed<Tree>::Of<'x>` is `Tree`, which `dep::Tree` keys, and
    // `Fixed<u32>::Of<'x>` is `u32`, the type of its field `size`.
    unsafe { layouts.bind_member::<Fixed<Tree>, Fixed<u32>>(&key("dep::Tree"), "size") }.unwrap();
    let size = layouts
        .member::<Fixed<Tree>, Fixed<u32>>(&key("dep::Tree"), "size")
        .unwrap();
    assert_eq!(size.offset(), offset_of!(Tree, size));
    let mut tree = Tree {
        size: 1,
        secret: Secret {
            depth: 2,
            weight: 3,
        },
    };
    assert_eq!(*size.of(&tree), 1);
    scope::lend::<Fixed<Tree>, _>(&mut tree, |n| {
        let typed = scope::field(n, rawr_field::field!(Tree, size)).unwrap();
        assert_eq!(scope::field(n, size), Ok(typed));
    });
    assert!(matches!(
        layouts.member::<Fixed<Tree>, Fixed<u64>>(&key("dep::Tree"), "size"),
        Err(Error::Unbound { owner, field }) if owner == key("dep::Tree") && &*field == "size"
    ));

    let unbound = admit(&tree_records());
    assert!(matches!(
        unbound.member::<Fixed<Tree>, Fixed<u32>>(&key("dep::Tree"), "size"),
        Err(Error::Unbound { .. })
    ));
    // SAFETY: as above.
    let late = unsafe { unbound.bind_member::<Fixed<Tree>, Fixed<u32>>(&key("dep::Tree"), "size") };
    assert_eq!(late, Err(Error::Fixed(family::Key::new("dep::Tree"))));
}

/// A record whose offset of a field rawr's crate names differs from the
/// running build's `offset_of!` mints nothing again, and one that agrees
/// still mints (D1197's conditions).
#[test]
fn a_record_unlike_offset_of_mints_nothing() {
    let layouts = admit(&tree_records());
    let size = offset_of!(Tree, size);
    assert_eq!(layouts.check(&key("dep::Tree"), "size", size), Ok(()));
    assert!(layouts.token(&key("dep::Tree"), "secret").is_ok());
    let wrong = size + 1;
    assert_eq!(
        layouts.check(&key("dep::Tree"), "size", wrong),
        Err(Error::Offset {
            owner: key("dep::Tree"),
            field: "size".into(),
            recorded: size,
            compiled: wrong,
        })
    );
    assert!(matches!(
        layouts.token(&key("dep::Tree"), "secret"),
        Err(Error::Offset { .. })
    ));
    // Another record is untouched.
    assert!(layouts.token(&key("dep::Secret"), "depth").is_ok());
}
