//! Concrete native place descriptors, shared by all callbacks in a runner.

use super::{concrete_type, convert, request};
use std::collections::BTreeMap;

thread_local! {
    static POLICIES: std::cell::RefCell<BTreeMap<convert::Type, (String, String)>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static VECTORS: std::cell::RefCell<BTreeMap<convert::Type, String>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
}

pub(super) fn clear() {
    POLICIES.with_borrow_mut(BTreeMap::clear);
    VECTORS.with_borrow_mut(BTreeMap::clear);
}

/// Each descriptor's source.
pub(super) fn render_policies(output: &mut Vec<u8>) {
    POLICIES.with_borrow(|policies| {
        for (_, source) in policies.values() {
            output.extend_from_slice(source.as_bytes());
        }
    });
}

/// What registers each sequence's type, one statement or two each: the
/// body of the function the runner calls at its start, whose crate is the
/// one that names the type (`program`). A descriptor's own policy holds
/// what it reads.
pub(super) fn registrations() -> Vec<String> {
    let mut registrations = Vec::new();
    VECTORS.with_borrow(|vectors| {
        for (ty, element) in vectors {
            let key = serde_json::to_vec(ty).expect("a concrete conversion type serializes");
            let rust = concrete_type(ty).expect("a native sequence descriptor has a concrete type");
            // A script makes a native vector of builtin values where it is
            // written (D651). One of library values stays a script array
            // until native code takes it: script code still keeps such
            // values in its arena, which a native vector can't lend from.
            let factory = if holds_nominal(ty) {
                String::new()
            } else {
                format!("    __rawr_runtime::place::sequence::register::<{element}>(&{key:?}).expect(\"unique generated native sequence descriptor\");\n")
            };
            registrations.push(format!(
                "{factory}    __rawr_runtime::place::sequence::register_capabilities::<{rust}>(
        (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_sequence_cloning(),
        (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_sequence_copying(),
        (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_sequence_comparing(),
    );\n"
            ));
        }
    });
    registrations
}

fn holds_nominal(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Nominal { .. } => true,
        convert::Type::Sequence { element, .. } => holds_nominal(element),
        _ => false,
    }
}

fn arena(expression: &str) -> String {
    format!(
        "with_arena(|arena| {{ let mut none: [&mut Dynamic; 0] = []; let arguments = &mut Arguments {{ values: &mut none, arena }}; {expression} }}).map_err(|error| -> Box<__rawr_runtime::EvalAltResult> {{ __rawr_runtime::EvalAltResult::ErrorRuntime(format!(\"native place conversion: {{error:?}}\").into(), __rawr_runtime::Position::NONE).into() }})"
    )
}

/// Whether this concrete descriptor is available. Other already supported
/// owned inputs retain their existing codec while their place policies are
/// added; installing native ownership must not narrow ordinary call admission.
pub(super) fn available(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Builtin(builtin) => {
            *builtin == convert::Builtin::String || builtin.rust_name().is_some()
        }
        convert::Type::Sequence {
            element,
            owned: true,
            length: None,
        } => available(element),
        // A tuple of such members, as a heap's `Vec<(u64, usize)>` holds
        // (#2807).
        convert::Type::Tuple(members) => !members.is_empty() && members.iter().all(available),
        // One of std's types Rawr's std holds as its Rust value crosses as
        // that value (`crossing::Std`), never as a crate's native place.
        convert::Type::Nominal { arguments, .. } => {
            super::std_value(ty).is_none()
                && !super::carries_lifetime(ty)
                && arguments.iter().all(available)
        }
        _ => false,
    }
}

/// Whether a crate value of `ty` that a slice lends is reached in place
/// ([`available`]), or `ty` is a crate type whose arguments are the
/// program's own types beside those, as `Item<State, Message>` of a
/// program's `State`: its element is the Rust value the runner holds them
/// in, and its descriptor doesn't check those arguments (`policy`).
pub(super) fn lendable(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Nominal { arguments, .. } => {
            super::std_value(ty).is_none()
                && !super::carries_lifetime(ty)
                && arguments.iter().all(|argument| {
                    matches!(argument, convert::Type::Script { .. }) || available(argument)
                })
        }
        ty => available(ty),
    }
}

/// Whether a private field of `ty` that its record places is reached in
/// place ([`available`]), where the program's own type may stand among a
/// collection's elements, as iced_core's `Bus<Message>::messages:
/// Vec<(Message, Receipt)>` holds the runner's class beside a crate value
/// (#2810): the class is the one Rust type the runner holds the program's
/// values in, and its descriptor accepts it by that type (`policy`).
pub(super) fn recorded(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Script { arguments, .. } => arguments.is_empty(),
        convert::Type::Sequence {
            element,
            owned: true,
            length: None,
        } => recorded(element),
        convert::Type::Tuple(members) => !members.is_empty() && members.iter().all(recorded),
        ty => available(ty),
    }
}

pub(super) fn around(
    places: &[(usize, bool, String)],
    witnesses: &str,
    mut call: String,
) -> String {
    if places.is_empty() {
        return call;
    }
    for (position, mutable, policy) in places.iter().rev() {
        let borrow = if *mutable { "borrow" } else { "borrow_ref" };
        call = format!(
            "__rawr_runtime::place::{borrow}::<{policy}, _>(input_{position}, place_witnesses.get({position}).and_then(Option::as_ref).expect(\"checked native sequence parameter witness\"), |place_{position}| {{ {call} }}).unwrap_or_else(|error| panic!(\"rawr: native place: {{error}}\"))"
        );
    }
    format!("let place_witnesses = {witnesses};\n        {call}")
}

/// `call` inside a lend of each `&[T]` of `slices` (its input's position
/// and its element's descriptor), as the place `place_{position}` the call
/// reads: the slice itself, for as long as the call runs. Each is `kept`
/// where the call's output borrows what native code lent it, so a crate
/// call whose output keeps the slice borrows it past one operation
/// (`place::slice::borrow_kept`).
pub(super) fn around_slices(
    slices: &[(usize, String)],
    kept: bool,
    witnesses: &str,
    mut call: String,
) -> String {
    if slices.is_empty() {
        return call;
    }
    let borrow = if kept { "borrow_kept" } else { "borrow_ref" };
    for (position, element) in slices.iter().rev() {
        call = format!(
            "__rawr_runtime::place::slice::{borrow}::<{element}, _>(input_{position}, slice_witnesses.get({position}).and_then(Option::as_ref).expect(\"checked native slice parameter witness\"), |place_{position}| {{ {call} }}).unwrap_or_else(|error| panic!(\"rawr: native place: {{error}}\"))"
        );
    }
    format!("let slice_witnesses = {witnesses};\n        {call}")
}

/// Whether a value of `ty` is `Copy`, as a tuple's descriptor reads its
/// members: a builtin number, `bool` or `char`, a crate type the runner
/// knows is `Copy`, or a tuple of those.
fn copies(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Builtin(builtin) => {
            *builtin != convert::Builtin::String && builtin.rust_name().is_some()
        }
        convert::Type::Nominal { definition, .. } => {
            super::COPY_TYPES.with_borrow(|types| types.contains(definition.as_bytes()))
        }
        convert::Type::Tuple(members) => members.iter().all(copies),
        _ => false,
    }
}

/// The descriptor for an exact native value, with generated codecs only for
/// real ownership transfers. Merely lending its storage invokes neither codec.
pub(super) fn policy(ty: &convert::Type) -> Result<String, request::Error> {
    let drift = || request::drift("a native place descriptor's concrete type");
    match ty {
        convert::Type::Builtin(convert::Builtin::String) => {
            return Ok("__rawr_runtime::place::text::Text".into());
        }
        convert::Type::Sequence {
            element,
            owned: true,
            length: None,
        } => {
            let element = policy(element)?;
            VECTORS.with_borrow_mut(|vectors| vectors.insert(ty.clone(), element.clone()));
            return Ok(format!(
                "__rawr_runtime::place::sequence::Vector<{element}>"
            ));
        }
        _ => {}
    }
    if let Some(name) =
        POLICIES.with_borrow(|policies| policies.get(ty).map(|(name, _)| name.clone()))
    {
        return Ok(name);
    }
    let rust = concrete_type(ty).ok_or_else(drift)?;
    let (accepts, copy, nominal) = match ty {
        convert::Type::Builtin(builtin) if builtin.rust_name().is_some() => {
            let builtin = match builtin {
                convert::Builtin::Bool => "bool",
                convert::Builtin::Char => "char",
                convert::Builtin::F32 | convert::Builtin::F64 => "f64",
                _ => "i64",
            };
            (format!("witness.is_builtin({builtin:?})"), true, false)
        }
        convert::Type::Nominal {
            definition,
            arguments,
        } if !super::carries_lifetime(ty) => {
            let mut accepts = format!("witness.is_imported(&{:?})", definition.as_bytes());
            for (at, argument) in arguments.iter().enumerate() {
                // A program's own type is held as the one Rust type the
                // runner names it by (`lendable`), which reaching the
                // element as its concrete type checks.
                if matches!(argument, convert::Type::Script { .. }) {
                    continue;
                }
                let descriptor = policy(argument)?;
                accepts.push_str(&format!(
                    " && witness.argument_witness({at}).is_some_and(|witness| <{descriptor} as __rawr_runtime::place::Policy>::accepts(&witness))"
                ));
            }
            let copy = super::COPY_TYPES.with_borrow(|types| types.contains(definition.as_bytes()));
            (accepts, copy, true)
        }
        // The program's own type, held as the one Rust type the runner
        // names it by, which reaching the element as its concrete type
        // checks (`recorded`).
        convert::Type::Script { arguments, .. } if arguments.is_empty() => {
            ("true".to_owned(), false, false)
        }
        // A tuple is checked member by member, and is `Copy` where each
        // member is, as rustc derives it (#2807).
        convert::Type::Tuple(members) if !members.is_empty() => {
            let mut accepts = format!("witness.is_tuple({})", members.len());
            for (at, member) in members.iter().enumerate() {
                let descriptor = policy(member)?;
                accepts.push_str(&format!(
                    " && witness.argument_witness({at}).is_some_and(|witness| <{descriptor} as __rawr_runtime::place::Policy>::accepts(&witness))"
                ));
            }
            (accepts, members.iter().all(copies), false)
        }
        _ => return Err(drift()),
    };
    let key = serde_json::to_vec(ty).expect("a concrete conversion type serializes");
    let name = format!("NativePlace{}", super::content_name(&key));
    let mut decoded = String::new();
    super::render_from_dynamic(ty, "value", 0, &mut decoded)?;
    let decoded = arena(&decoded);
    let mut encoded = String::new();
    super::render_to_dynamic(ty, "value", 0, &mut encoded)?;
    let encoded = arena(&format!(
        "let value = ({encoded})?; attest_nested(arguments.arena, value, witness)"
    ));
    let copied = if copy {
        "Self::into_dynamic(*value.read(), witness)".to_owned()
    } else {
        "Err(__rawr_runtime::EvalAltResult::ErrorRuntime(\"the native element does not implement Copy\".into(), __rawr_runtime::Position::NONE).into())".to_owned()
    };
    let copy_operand = if !copy {
        "Err(__rawr_runtime::EvalAltResult::ErrorRuntime(\"the native element does not implement Copy\".into(), __rawr_runtime::Position::NONE).into())".to_owned()
    } else if nominal {
        arena(&format!("let handle = value.clone().try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch)?; arguments.arena.shared::<{rust}, _>(handle, |value| *value)"))
    } else {
        "Self::from_dynamic(value.clone(), witness)".to_owned()
    };
    let borrowed = if nominal {
        format!("with_arena(|arena| {{ let handle = value.clone().try_cast_result::<NativeHandle>().map_err(|_| Error::TypeMismatch)?; arena.shared::<{rust}, _>(handle, |value| visit(value)) }}).map_err(place_error)?")
    } else {
        "let value = Self::from_dynamic(value.clone(), witness)?; visit(&value)".to_owned()
    };
    let duplicated = arena("guard_copy!(value.read())");
    let writes = super::written::attached(&rust, nominal);
    let lending = if nominal {
        format!(
            "
    fn lend(value: &mut {rust}, _witness: &__rawr_runtime::host::runtime::Witness, rest: &mut __rawr_runtime::scope::Rest<'_>) -> Result<Dynamic, Box<__rawr_runtime::EvalAltResult>> {{
        __rawr_runtime::scope::lend::<__rawr_runtime::scope::Fixed<{rust}>, _>(value, |nonce| rest(Dynamic::from(__rawr_runtime::scope::Lent::new(nonce, {rust:?}, Some(&Self::MUTABLE), Some(&Self::SHARED)){writes})))
    }}
    fn lend_ref(value: &{rust}, _witness: &__rawr_runtime::host::runtime::Witness, rest: &mut __rawr_runtime::scope::Rest<'_>) -> Result<Dynamic, Box<__rawr_runtime::EvalAltResult>> {{
        __rawr_runtime::scope::lend_ref::<__rawr_runtime::scope::Fixed<{rust}>, _>(value, |nonce| rest(Dynamic::from(__rawr_runtime::scope::Lent::new(nonce, {rust:?}, None, Some(&Self::SHARED)))))
    }}
"
        )
    } else {
        String::new()
    };
    let family = if nominal {
        format!(
            "
impl __rawr_runtime::scope::Family for {name} {{ type Of<'a> = {rust}; }}
impl {name} {{
    pub const SHARED: fn(u64, &mut dyn FnMut(&{rust})) -> Result<(), u8> = |nonce, visit| __rawr_runtime::scope::with_ref::<__rawr_runtime::scope::Fixed<{rust}>, _>(__rawr_runtime::scope::nonce(nonce), |value| visit(value)).map_err(__rawr_runtime::scope::Error::code);
    pub const MUTABLE: fn(u64, &mut dyn FnMut(&mut {rust})) -> Result<(), u8> = |nonce, visit| __rawr_runtime::scope::with::<__rawr_runtime::scope::Fixed<{rust}>, _>(__rawr_runtime::scope::nonce(nonce), |value| visit(value)).map_err(__rawr_runtime::scope::Error::code);
}}
"
        )
    } else {
        String::new()
    };
    // A tuple that holds a crate value or the program's own, which need
    // not be `Send`, as `(Message, Receipt)` of iced_core's `Bus` holds an
    // `Rc`, is owned in the arena on its thread too (#2810).
    let arena_owned = nominal
        || matches!(ty, convert::Type::Tuple(members) if members.iter().any(|member| {
            matches!(member, convert::Type::Nominal { .. } | convert::Type::Script { .. })
        }));
    let owner = if arena_owned {
        format!("PlaceOwner<{rust}>")
    } else {
        "__rawr_runtime::place::ownership::Native".to_owned()
    };
    let source = format!(
        "
#[allow(dead_code)]
pub struct {name};
#[allow(clippy::all, unused_variables)]
impl __rawr_runtime::place::Policy for {name} {{
    type Value = {rust};
    type Owner = {owner};
    fn accepts(witness: &__rawr_runtime::host::runtime::Witness) -> bool {{ {accepts} }}
    fn from_dynamic(value: Dynamic, witness: &__rawr_runtime::host::runtime::Witness) -> Result<{rust}, Box<__rawr_runtime::EvalAltResult>> {{
        if let Some(place) = __rawr_runtime::place::get(&value) {{ return __rawr_runtime::place::take::<Self>(&place, witness); }}
        {decoded}
    }}
    fn into_dynamic(value: {rust}, witness: &__rawr_runtime::host::runtime::Witness) -> Result<Dynamic, Box<__rawr_runtime::EvalAltResult>> {{ {encoded} }}
    fn cloning() -> Option<&'static __rawr_runtime::place::sequence::Cloning<{rust}>> {{
        static CLONING: std::sync::LazyLock<Option<__rawr_runtime::place::sequence::Cloning<{rust}>>> = std::sync::LazyLock::new(|| {{
            #[allow(unused_imports)]
            use crate::__rawr_runner::{{ViaSequenceClone as _, WithoutSequenceClone as _}};
            (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_sequence_cloning()
        }});
        CLONING.as_ref()
    }}
    fn copying() -> Option<&'static __rawr_runtime::place::sequence::Copying<{rust}>> {{
        static COPYING: std::sync::LazyLock<Option<__rawr_runtime::place::sequence::Copying<{rust}>>> = std::sync::LazyLock::new(|| {{
            #[allow(unused_imports)]
            use crate::__rawr_runner::{{ViaSequenceCopy as _, WithoutSequenceCopy as _}};
            (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_sequence_copying()
        }});
        COPYING.as_ref()
    }}
    fn comparing() -> Option<&'static __rawr_runtime::place::sequence::Comparing<{rust}>> {{
        static COMPARING: std::sync::LazyLock<Option<__rawr_runtime::place::sequence::Comparing<{rust}>>> = std::sync::LazyLock::new(|| {{
            #[allow(unused_imports)]
            use crate::__rawr_runner::{{ViaSequenceEqual as _, WithoutSequenceEqual as _}};
            (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_sequence_comparing()
        }});
        COMPARING.as_ref()
    }}
    fn reading() -> Option<&'static __rawr_runtime::place::reading::Reading<{rust}>> {{
        static READING: std::sync::LazyLock<__rawr_runtime::place::reading::Reading<{rust}>> = std::sync::LazyLock::new(|| {{
            #[allow(unused_imports)]
            use crate::__rawr_runner::{{ViaPlaceDebug as _, WithoutPlaceDebug as _, ViaPlaceDisplay as _, WithoutPlaceDisplay as _, ViaPlacePartial as _, WithoutPlacePartial as _, ViaPlaceTotal as _, WithoutPlaceTotal as _}};
            __rawr_runtime::place::reading::Reading::from_traits(
                (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_place_debugging(),
                (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_place_displaying(),
                (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_place_partial(),
                (&DebugProbe::<{rust}>(std::marker::PhantomData)).native_place_total(),
            )
        }});
        Some(&READING)
    }}
    fn with_dynamic<R>(value: &Dynamic, witness: &__rawr_runtime::host::runtime::Witness, visit: impl FnOnce(&{rust}) -> Result<R, Box<__rawr_runtime::EvalAltResult>>) -> Result<R, Box<__rawr_runtime::EvalAltResult>> {{
        if let Some(place) = __rawr_runtime::place::get(value) {{
            return __rawr_runtime::place::reach::<Self, _>(&place, witness, false, |value| visit(value.read()));
        }}
        {borrowed}
    }}
    fn copy_dynamic(value: &Dynamic, witness: &__rawr_runtime::host::runtime::Witness) -> Result<{rust}, Box<__rawr_runtime::EvalAltResult>> {{
        if let Some(place) = __rawr_runtime::place::get(value) {{
            let value = place.invoke(__rawr_runtime::place::Operation::Copy, &mut [])?;
            return Self::from_dynamic(value, witness);
        }}
        {copy_operand}
    }}
    fn invoke(mut value: __rawr_runtime::place::Access<'_, {rust}>, witness: &__rawr_runtime::host::runtime::Witness, operation: __rawr_runtime::place::Operation, arguments: &mut [Dynamic], _rest: Option<&mut __rawr_runtime::scope::Rest<'_>>) -> Result<Dynamic, Box<__rawr_runtime::EvalAltResult>> {{
        match operation {{
            __rawr_runtime::place::Operation::Copy => {{ {copied} }}
            __rawr_runtime::place::Operation::Clone => {{ let copied = ({duplicated})?; Self::into_dynamic(copied, witness) }}
            __rawr_runtime::place::Operation::Store => {{
                let incoming = arguments.get_mut(0).ok_or_else(|| __rawr_runtime::EvalAltResult::ErrorRuntime(\"missing native store operand\".into(), __rawr_runtime::Position::NONE))?.take();
                let incoming = Self::from_dynamic(incoming, witness)?;
                *value.write()? = incoming;
                Ok(Dynamic::UNIT)
            }}
            _ => __rawr_runtime::place::reading::invoke::<Self>(value, witness, operation, arguments),
        }}
    }}{lending}
}}
{family}
"
    );
    POLICIES.with_borrow_mut(|policies| policies.insert(ty.clone(), (name.clone(), source)));
    Ok(name)
}
