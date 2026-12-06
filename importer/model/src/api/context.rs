//! A graph's context made from the plain values a pipeline read.

use super::{Account, Context, Result, Selection, CANONICALIZER_VERSION};

/// The plain values a [`Context`] is made of: the digests and names Cargo
/// and the toolchain gave, and the selections. They prove nothing: a context
/// names what the build it was read from says.
pub struct Parts<'a> {
    /// The toolchain's graph schema.
    pub graph_schema: u32,
    /// The toolchain's probe schema.
    pub probe_schema: u32,
    /// The digest of Cargo's metadata.
    pub metadata: [u8; 32],
    /// The digest of Cargo's unit graph.
    pub build_unit: [u8; 32],
    /// The toolchain's channel.
    pub toolchain_channel: &'a str,
    /// rustc's commit.
    pub compiler_commit: &'a str,
    /// Cargo's commit.
    pub cargo_commit: &'a str,
    /// The host triple.
    pub host: &'a str,
    /// The target triple.
    pub target: &'a str,
    /// The build profile.
    pub profile: &'a str,
    /// The universe the build resolved in, when it resolved in one.
    pub universe: Option<Universe>,
    /// The selected dependencies.
    pub selections: &'a [Selected<'a>],
}

/// The universe a build resolved in: its digest as it resolves, so another
/// rawr build of the same universe names the same API, its complete proof
/// and the lockfile it settled.
#[derive(Clone, Copy)]
pub struct Universe {
    /// The universe's digest as it resolves.
    pub semantic: [u8; 32],
    /// The digest of the universe's complete proof.
    pub complete: [u8; 32],
    /// The digest of the lockfile it settled.
    pub final_lock: [u8; 32],
}

/// One selected dependency: its alias, its package and its roles.
pub struct Selected<'a> {
    /// The alias the dependency is selected by.
    pub alias: &'a str,
    /// Cargo's package id.
    pub package_id: &'a str,
    /// The roles it was selected in.
    pub roles: &'a [&'a str],
}

impl Context {
    /// The context `parts` name, each owned value charged to `account`,
    /// its selections in alias order.
    ///
    /// # Errors
    ///
    /// What `account` refuses.
    pub fn new(parts: &Parts<'_>, account: &mut Account) -> Result<Self> {
        account.items(1)?;
        let mut selections = Vec::new();
        account.reserve(&mut selections, parts.selections.len())?;
        for selected in parts.selections {
            account.items(1)?;
            let mut roles = Vec::new();
            for role in selected.roles {
                account.reserve(&mut roles, 1)?;
                roles.push(account.owned(role)?);
            }
            selections.push(Selection {
                alias: account.owned(selected.alias)?,
                package_id: account.owned(selected.package_id)?,
                roles: roles.into_boxed_slice(),
            });
        }
        selections.sort_unstable_by(|left, right| left.alias.cmp(&right.alias));
        Ok(Self {
            graph_schema: parts.graph_schema,
            probe_schema: parts.probe_schema,
            canonicalizer: CANONICALIZER_VERSION,
            metadata: parts.metadata,
            build_unit: parts.build_unit,
            toolchain_channel: account.owned(parts.toolchain_channel)?,
            compiler_commit: account.owned(parts.compiler_commit)?,
            cargo_commit: account.owned(parts.cargo_commit)?,
            host: account.owned(parts.host)?,
            target: account.owned(parts.target)?,
            profile: account.owned(parts.profile)?,
            resolution_universe: parts.universe.map_or([0; 32], |universe| universe.semantic),
            resolution_proof: parts.universe.map_or([0; 32], |universe| universe.complete),
            final_lock: parts.universe.map(|universe| universe.final_lock),
            selections: selections.into_boxed_slice(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Parts, Selected, Universe};
    use crate::api::{Account, Context};

    /// A context names its selections in alias order, and its owned values
    /// are what its account was charged.
    #[test]
    fn a_context_orders_its_selections_and_charges_its_values() {
        let selections = [
            Selected {
                alias: "serde",
                package_id: "registry+serde@1.0.0",
                roles: &["library"],
            },
            Selected {
                alias: "iced",
                package_id: "registry+iced@0.14.0",
                roles: &["library", "runtime"],
            },
        ];
        let parts = Parts {
            graph_schema: 1,
            probe_schema: 2,
            metadata: [3; 32],
            build_unit: [4; 32],
            toolchain_channel: "nightly",
            compiler_commit: "rustc",
            cargo_commit: "cargo",
            host: "host",
            target: "target",
            profile: "dev",
            universe: Some(Universe {
                semantic: [5; 32],
                complete: [6; 32],
                final_lock: [7; 32],
            }),
            selections: &selections,
        };
        let mut account = Account::new();
        let context = Context::new(&parts, &mut account).expect("the context is made");
        assert_eq!(
            context.selected_package("iced"),
            Some("registry+iced@0.14.0")
        );
        assert_eq!(context.selections[0].alias.as_ref(), "iced");
        assert_eq!(context.resolution_universe(), Some([5; 32]));
        let owned = ["library", "runtime", "iced", "registry+iced@0.14.0"]
            .into_iter()
            .chain(["library", "serde", "registry+serde@1.0.0"])
            .chain(["nightly", "rustc", "cargo", "host", "target", "dev"]);
        let (strings, bytes) = owned.fold((0, 0), |(count, bytes), value| {
            (count + 1, bytes + value.len())
        });
        // The context, the selections' room, each selection and each
        // role's room, then each owned value.
        assert_eq!(account.usage(), (1 + 2 + 2 + 3 + strings, bytes));

        let mut refused = Account::new();
        refused.refuse();
        assert!(Context::new(&parts, &mut refused).is_err());
    }
}
