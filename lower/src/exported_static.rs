//! A crate body's static bound where native code holds it (D1198.3): the
//! place of the static rustc exported from the floor at `symbol`, which the
//! running floor's record gave its site, with the witness of its type. Its
//! initializer never runs; the crate's compiled code already holds its one
//! instance, so a body run from source counts with the same one.

use super::{FnCallArgs, NativeCallContext};
use rawr_runtime::host::runtime::type_ref::Type;
use rawr_runtime::{ImmutableString, RawrResult};
use std::collections::BTreeSet;

/// The read of one exported static, by its symbol and its type.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) struct Read {
    symbol: ImmutableString,
    name: ImmutableString,
    ty: Option<Type>,
}

impl Read {
    /// The read of the static `name` at `symbol`, of type `ty` when it has
    /// a runtime type.
    pub(super) const fn new(
        symbol: ImmutableString,
        name: ImmutableString,
        ty: Option<Type>,
    ) -> Self {
        Self { symbol, name, ty }
    }

    pub(super) fn dependencies(&self) -> BTreeSet<rawr_runtime::host::facade::Dependency> {
        let mut dependencies = BTreeSet::new();
        if let Some(ty) = &self.ty {
            ty.collect_dependencies(&mut dependencies);
        }
        dependencies
    }

    /// This read with each program type's schema as `schema` gives it
    /// (`Type::renewed`).
    pub(super) fn renewed(
        &self,
        schema: &dyn Fn(
            &rawr_runtime::type_def::Identity,
        ) -> Option<rawr_runtime::program::schema::Fingerprint>,
    ) -> Option<Self> {
        Some(Self {
            symbol: self.symbol.clone(),
            name: self.name.clone(),
            ty: match &self.ty {
                Some(ty) => Some(ty.renewed(schema)?),
                None => None,
            },
        })
    }

    /// The private function's name, one per static.
    pub(super) fn name(&self) -> String {
        format!(
            "\0rawr.static.exported.{}.{:016x}",
            self.symbol,
            rawr_runtime::program::schema::symbol_id(&self.ty)
        )
    }

    /// The static's place: where the running floor holds it.
    pub(super) fn invoke(
        &self,
        context: Option<&NativeCallContext<'_>>,
        _arguments: &mut FnCallArgs,
    ) -> RawrResult {
        let unbound = |reason: &dyn std::fmt::Display| {
            rawr_runtime::place::failure(format!(
                "the static `{}` is native code's, and rawr can't reach it: {reason} (#2798)",
                self.name
            ))
        };
        let (Some(ty), Some(runtime)) =
            (&self.ty, context.and_then(|context| context.host_runtime()))
        else {
            return Err(unbound(&"its type has no witness"));
        };
        #[cfg(all(unix, not(target_arch = "wasm32")))]
        {
            let exports = rawr_runtime::place::exported::Exports::running()
                .map_err(|error| unbound(&error))?;
            exports.place(&self.symbol, &runtime.witness_for(ty))
        }
        #[cfg(not(all(unix, not(target_arch = "wasm32"))))]
        {
            let _ = (ty, runtime);
            Err(unbound(&"this target binds no floor's statics"))
        }
    }
}
