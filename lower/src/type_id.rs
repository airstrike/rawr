//! `TypeId::of::<T>()` (D1191): the id the process's table holds for `T`,
//! read by `T`'s key (`rawr_runtime::std_value::type_id`). The key is the
//! type's canonical identity with its arguments (D1143.5), the same text
//! however the program names the type: a program type by its path from
//! the program's root, a crate type the floor holds by its definition's
//! identity whether rawr reads it from source or it stays native, one the
//! floor doesn't hold by its path from its crate's root, and a builtin as
//! rustc spells it. The id is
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

/// The longest key a type is written by in full; a longer one is its
/// digest ([`Parser::type_key`]).
pub(super) const KEY_WIDTH: usize = 96;

/// What a type rawr can't key, as a parameter of a generic body lowered
/// once (#2766), is in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unkeyed {
    /// Nothing: `TypeId::of` of it is refused where it runs.
    Refused,
    /// Its parameter's name: a `dyn Any` of it and a downcast to it at
    /// that name agree, as they did before the table.
    ByName,
}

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

/// `TypeIdOf(key, name, real)`: the id of the type `key` names, which the
/// program writes as `name`, with the real id the floor exports for it, or
/// `()` where it exports none.
pub(super) fn invoke(args: &mut FnCallArgs) -> RawrResult {
    let key = args[0].clone_cast::<ImmutableString>();
    let name = args[1].clone_cast::<ImmutableString>();
    let real = args[2].clone().try_cast::<std::any::TypeId>();
    type_id::of(&type_id::Key::new(&key), &name, real)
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
        let source = self.type_id_of(&ty, Unkeyed::Refused, call)?;
        self.flow().set_origins(call, Vec::new());
        Ok(self.operator_expr(source, type_id, call))
    }

    /// The id of `ty` at runtime, by its key, with the real id the floor
    /// exports for it where the floor compiled it (D1191.2): the table
    /// fixes that one at its first read, so native code and a body run
    /// from source compare one id. `call` is where the program asks.
    pub(super) fn type_id_of(
        &mut self,
        ty: &Ty,
        unkeyed: Unkeyed,
        call: Span,
    ) -> Result<origin::Fragment, Error> {
        let key = self.type_key(ty, unkeyed);
        let name = ty.name(&self.models);
        #[cfg(feature = "rust-import")]
        let real = match self.exported(ty) {
            Some((items, owner)) => self
                .call_host_function(&items, owner, Vec::new(), call)?
                .rendered_source(),
            None => origin::Fragment::plain("()"),
        };
        #[cfg(not(feature = "rust-import"))]
        let real = {
            let _ = call;
            origin::Fragment::plain("()")
        };
        Ok(self.prelude_op(
            PreludeOp::TypeIdOf,
            [format!("{key:?}").into(), format!("{name:?}").into(), real],
        ))
    }

    /// The key of `ty` in the process's table: its spelling, or its digest
    /// when that is longer than [`KEY_WIDTH`], so a downcast written
    /// before its type is known has room for it. A type rawr can't key is
    /// as `unkeyed` says.
    pub(super) fn type_key(&self, ty: &Ty, unkeyed: Unkeyed) -> String {
        let Some(key) = self.spelled(&self.inference.resolve(ty), Spelling::Key) else {
            return match unkeyed {
                Unkeyed::Refused => String::new(),
                Unkeyed::ByName => format!("?{}", ty.name(&self.models)),
            };
        };
        if key.len() <= KEY_WIDTH {
            return key;
        }
        use sha2::Digest as _;
        sha2::Sha256::digest(key.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The identity of the crate type rawr reads from source at `modules`,
    /// from the program's hidden dependency on its crate, and `name`, when
    /// the floor holds it: the identity its native form is keyed by
    /// ([`identity_key`]), so both forms of it read one entry (D1191.1). A
    /// type of a module no other crate names is held at its registry's
    /// [`rawr_runtime::naming::ITEMS`].
    #[cfg(feature = "rust-import")]
    pub(super) fn floor_identity(
        &self,
        modules: &[ImmutableString],
        name: &str,
    ) -> Option<rawr_runtime::host::type_def::import::Identity> {
        let (root, inner) = modules.split_first()?;
        let inner = inner.iter().map(ImmutableString::as_str);
        let public = std::iter::once(root.as_str())
            .chain(inner.clone())
            .chain(std::iter::once(name))
            .collect::<Vec<_>>()
            .join("::");
        let registry = std::iter::once(root.as_str())
            .chain(std::iter::once(rawr_runtime::naming::REGISTRY))
            .chain(inner)
            .chain([rawr_runtime::naming::ITEMS, name])
            .collect::<Vec<_>>()
            .join("::");
        [public, registry]
            .iter()
            .find_map(|path| self.models.host.type_(path)?.identity().imported().copied())
    }

    /// The floor's export of `ty`'s real id: the forwarder its module's
    /// `__rawr` child declares for a concrete type (`crate_source::
    /// forwarded::identity`), at its crate's registry, when the runner
    /// binds it. A crate type read from source names it through the
    /// program's hidden dependency on its crate; a native one through any
    /// of its paths whose module is the one declaring it.
    #[cfg(feature = "rust-import")]
    fn exported(
        &self,
        ty: &Ty,
    ) -> Option<(
        Vec<rawr_runtime::host::item::Definition>,
        Option<rawr_runtime::host::facade::Dependency>,
    )> {
        let paths: Vec<String> = match ty {
            Ty::Script(definition, arguments) if arguments.is_empty() => {
                let key = self
                    .models
                    .definition(*definition)
                    .definition()
                    .key()
                    .clone();
                let modules = key.modules();
                if !modules
                    .first()
                    .is_some_and(|root| root.starts_with(SOURCE_CRATE))
                {
                    return None;
                }
                let path = modules
                    .iter()
                    .map(ImmutableString::as_str)
                    .chain(std::iter::once(key.name()))
                    .collect::<Vec<_>>()
                    .join("::");
                vec![path]
            }
            Ty::Host { proof, arguments } if arguments.is_empty() => {
                let identity = proof.definition.identity().imported()?;
                std::iter::once(proof.definition.path().to_string())
                    .chain(self.models.host.imported_type_paths_anywhere(identity))
                    .collect()
            }
            _ => return None,
        };
        paths.iter().find_map(|path| {
            let forwarder = export_path(path)?;
            let items = self.models.host_items(&forwarder)?.to_vec();
            Some((items, self.models.item_owner(&forwarder).cloned()))
        })
    }
}

/// The path of the floor's export of the id of the type at `path`, a path
/// from its crate's root through its declaring module: that module's at
/// its crate's registry, `iced_widget::__rawr_registry::button::
/// __rawr_type_id__State` of `iced_widget::button::State`.
#[cfg(feature = "rust-import")]
fn export_path(path: &str) -> Option<String> {
    let segments = path
        .split("::")
        .filter(|segment| {
            *segment != rawr_runtime::naming::REGISTRY && *segment != rawr_runtime::naming::ITEMS
        })
        .collect::<Vec<_>>();
    let (name, rest) = segments.split_last()?;
    let (root, modules) = rest.split_first()?;
    let mut export = format!("{root}::{}", rawr_runtime::naming::REGISTRY);
    for module in modules {
        export.push_str("::");
        export.push_str(module);
    }
    export.push_str("::");
    export.push_str(&super::naming::type_id_of(name));
    Some(export)
}
