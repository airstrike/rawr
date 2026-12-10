//! `TypeId::of::<T>()` (D1191): the id the process's table holds for `T`,
//! read by `T`'s key (`rawr_runtime::std_value::type_id`). The key is the
//! type's canonical identity with its arguments (D1143.5), the same text
//! however the program names the type: a program type by its path from
//! the program's root, a crate type rawr reads from source by its path
//! from its crate's root, a crate type that stays native by its
//! definition's identity, and a builtin as rustc spells it. The id is
//! Rust's own `TypeId`, which native code compares, as iced's `Tree::diff`
//! compares a widget's `Tag` with the one its tree holds.

use super::origin;
use super::{span, ParsedExpr, Parser, PreludeOp, Ty};
use rawr_resolve::Error;
use rawr_runtime::func::FnCallArgs;
use rawr_runtime::std_table::{self, Namespace, Resolved};
use rawr_runtime::std_value::type_id;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::{Dynamic, EvalAltResult, ImmutableString, Position, RawrResult, Span};

/// The root of the program's hidden dependency on a crate whose modules
/// run from source: `__rawr_source_iced_widget` is `iced_widget`.
pub(super) const SOURCE_CRATE: &str = "__rawr_source_";

/// How a type is spelled ([`Parser::spelled`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Spelling {
    /// As rustc's `type_name` spells it, for a reader.
    TypeName,
    /// As its key in the process's table of ids: one text per type.
    Key,
}

/// The key of a crate type that stays native: its definition's identity,
/// which each of its paths shares.
#[cfg(feature = "rust-import")]
pub(super) fn identity_key(identity: &rawr_runtime::host::type_def::import::Identity) -> String {
    let mut key = String::from("#");
    for byte in identity.as_bytes() {
        key.push_str(&format!("{byte:02x}"));
    }
    key
}

/// `TypeIdOf(key, name)`: the id of the type `key` names, which the
/// program writes as `name`.
pub(super) fn invoke(args: &mut FnCallArgs) -> RawrResult {
    let key = args[0].clone_cast::<ImmutableString>();
    let name = args[1].clone_cast::<ImmutableString>();
    type_id::of(&type_id::Key::new(&key), &name)
        .map(Dynamic::from)
        .map_err(|unbound| {
            EvalAltResult::ErrorRuntime(unbound.to_string().into(), Position::NONE).into()
        })
}

impl Parser<'_> {
    /// How many tokens after its first segment `name` the path ahead names
    /// std's `TypeId` before its `of` and turbofish, when it is
    /// `TypeId::of::<T>()` by any of std's paths: `any::TypeId::of` after
    /// `use std::any;`, as iced_core's `Tag::of` writes it.
    pub(super) fn type_id_path(&self, name: &str, name_span: Span) -> Option<usize> {
        if self.bindings.contains_key(name)
            || self.generics.contains_key(name)
            || self.models.get(name).is_some()
            || self.models.function(name).is_some()
        {
            return None;
        }
        let (written, _, next) = self.peek_path(name, name_span);
        let skip = 2 * (written.split("::").count() - 1);
        if !matches!(next, Some(Token::DoubleColon)) || !self.called_after_turbofish(skip) {
            return None;
        }
        // A `use` of std's `TypeId` binds Rawr's std's, which is std's own
        // at its `std` path.
        let binding = self.models.import(name).map(|binding| {
            match binding
                .qualified
                .strip_prefix(rawr_runtime::std_facade::ROOT)
                .and_then(|rest| rest.strip_prefix("::"))
            {
                Some(rest) => format!("std::{rest}"),
                None => binding.qualified.to_string(),
            }
        });
        if binding.as_deref().is_some_and(|binding| {
            !std_table::is_root(binding.split("::").next().unwrap_or_default())
        }) {
            return None;
        }
        let qualified = rawr_resolve::std_path::qualified(&written, binding.as_deref())?;
        let (owner, "of") = qualified.rsplit_once("::")? else {
            return None;
        };
        let segments = owner.split("::").collect::<Vec<_>>();
        let Resolved::Path(path) = std_table::resolve(&segments, Namespace::Type).ok()? else {
            return None;
        };
        (path.definition == "core::any::TypeId").then_some(skip)
    }

    /// `TypeId::of::<T>()`, from its first segment, `skip` tokens before
    /// its turbofish ([`Self::type_id_path`]): the id the process's table
    /// holds for `T`. Here `T` is the instance's type, as a monomorphised
    /// body knows it (D1144.5); a type rawr can't key, as a parameter of
    /// an erased body, has no id, which its run refuses.
    pub(super) fn parse_type_id_of(
        &mut self,
        skip: usize,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        for _ in 0..skip {
            self.next();
        }
        // `::<`, then the type.
        self.next();
        self.next();
        let types = self.parse_turbofish_types()?;
        let (arguments, end) = self.parse_call_arguments("`TypeId::of` arguments")?;
        let call = span(name_span.start(), end);
        if !arguments.is_empty() {
            return Err(Error::argument_count(
                rawr_resolve::Callee::Function,
                "TypeId::of",
                0,
                arguments.len(),
                call,
            ));
        }
        let [ty] = types.as_slice() else {
            return Err(Error::NotYet {
                path: "`TypeId::of` with other than one type argument".into(),
                reference: call,
            });
        };
        let ty = self.inference.resolve(ty);
        let Some(type_id) = self.std_held("any::TypeId") else {
            return Err(Error::NotYet {
                path: "`std::any::TypeId`".into(),
                reference: call,
            });
        };
        let source = self.type_id_of(&ty);
        self.flow().set_origins(call, Vec::new());
        Ok(self.operator_expr(source, type_id, call))
    }

    /// The id of `ty` at runtime, by its key.
    pub(super) fn type_id_of(&mut self, ty: &Ty) -> origin::Fragment {
        let key = self.spelled(ty, Spelling::Key).unwrap_or_default();
        let name = ty.name(&self.models);
        self.prelude_op(
            PreludeOp::TypeIdOf,
            [format!("{key:?}").into(), format!("{name:?}").into()],
        )
    }
}
