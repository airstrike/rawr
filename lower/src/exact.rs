//! The exact native instances the runner compiles, bound up front
//! (#2698). A call of a crate trait's method over its `Self`, as `column!`'s
//! `Widget::<Message, Theme, Renderer>::_boxed` of iced's `Text`, fixes the
//! trait's arguments to types the runner holds: the crates' own and its
//! stand-ins for the program's, as `crate::Message`. Every native impl of
//! the trait at those arguments whose own parameters they fix, and whose
//! where-clause bounds hold, is then an instance the runner can compile
//! whatever the program writes next, so each member of it is bound: the
//! impl's own methods, and every member of the trait over `Self` at the
//! impl's self type, which a generic body's call through its bound
//! selects. An impl parameter neither the trait's arguments nor the self
//! type fixes, which the impl bounds by the trait itself, as `W` of
//! `impl<W, ..> Widget<..> for Row<W>`, is each settled type the trait's
//! own members over `Self` give there that implements it, as `_boxed`
//! gives `Element`: `row!` boxes each child so, and the runner then holds
//! `Row<Element>`. Each member is bound once, by the item it defines and its
//! types, whichever of the trait's paths spells it (D1118): a trait iced
//! re-exports under a dozen chains is one set of adapters, and a use
//! spelled through any of them is that adapter's. A later save whose
//! source runs a generic body over such a value,
//! as iced's `Container<Text>::draw` calls `self.content.draw(..)`, then
//! finds the member in the runner. Each native self type an instance
//! settles so has its inherent members bound at it too, as `row!`'s
//! `Row::with_children` and the `.spacing(..)` after it are (decision 5).
//! This binds native items only and makes no instance of the program's.

use super::demand::Asked;
use super::surface::{fixed_parameter, fixed_surface_type, imported_surface_type};
use super::ty::{contains_inference, reaches_param, Spelling, Ty};
use super::Parser;
use rawr_resolve::imported_use::ImportedUse;
use rawr_runtime::host::defined::crate_item;
use rawr_runtime::host::facade::{Dependency, ImplHeader};
use rawr_runtime::host::type_ref::Shape;
use rawr_runtime::ImmutableString;
use rawr_runtime::Span;
use std::collections::BTreeMap;

/// How deep a bound's own bounds are followed before one is taken to hold.
const BOUND_DEPTH: usize = 4;

impl Parser<'_> {
    /// Binds each member of every native impl of the trait whose method
    /// over `Self` is `item`, at the trait arguments the call gives in
    /// `requirements`, when each is settled. `coerced` names each parameter
    /// whose argument is a program's value the call coerces to an object
    /// (`IntrinsicOperation::coerced`).
    pub(super) fn bind_exact_instances(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        (requirements, coerced): (
            &[(ImmutableString, Ty, rawr_runtime::capability::Set)],
            &[ImmutableString],
        ),
        span: Span,
    ) {
        let path = item.path();
        if !rawr_import_vocabulary::surface::member::declared(&path) {
            return;
        }
        let Some(trait_path) = path.rsplitn(3, "::").nth(2) else {
            return;
        };
        let Ok(parsed) = rawr_runtime::host::path::Path::parse(trait_path) else {
            return;
        };
        let host = self.models.host.clone();
        let Some(header) = host.trait_header(&parsed) else {
            return;
        };
        let identity = header.identity();
        let written = header
            .parameters()
            .iter()
            .map(|name| {
                let (_, ty, _) = requirements.iter().find(|(own, ..)| own == name)?;
                Some(self.inference.resolve(ty))
            })
            .collect::<Option<Vec<_>>>();
        // A reading for the program's instances leaves the arguments the
        // body's bound on the receiver gives to the check: they are the
        // bound's, as rustc selects a where-clause first.
        let given = written.and_then(|written| {
            if written.iter().all(settled) {
                return Some(written);
            }
            let own =
                rawr_import_vocabulary::classify::representability::signature::argument_impl_name(
                    0,
                );
            let (_, receiver, _) = requirements.iter().find(|(name, ..)| **name == *own)?;
            let receiver = self.inference.resolve(receiver);
            self.param_env_arguments(&receiver, identity)
                .filter(|bound| bound.len() == written.len() && bound.iter().all(settled))
        });
        let Some(given) = given else {
            return;
        };
        // A reading for the program's instances seeds the demand reads of
        // the opened impls of the trait the use fixes (decision 3); the
        // check, and a demand read itself, bind the native ones.
        if self.collecting_instances {
            self.seed_demand(identity, &given);
        }
        if self.demand.is_some() {
            // A demand read binds each instance once.
            let arguments = given
                .iter()
                .map(|ty| ty.spelled(&self.models, Spelling::Identity))
                .collect::<Box<[_]>>();
            let whole = Asked::Trait {
                identity,
                arguments: arguments.clone(),
            };
            if self.demand_bound.insert(whole) {
                self.bind_trait_cell(identity, &given, Proof::Unproven, span);
            }
            let member = ImmutableString::from(path.as_str());
            self.bind_through_bound(
                item,
                requirements,
                (identity, &given),
                (member, arguments),
                span,
            );
        } else if !self.collecting_instances && self.revealing.is_none() {
            // A reveal of an opaque output keeps its output alone and
            // drops its uses, so it binds no instance: the lowering that
            // keeps its uses binds them, from the cell where one holds.
            // Binding there filled only the cell, and on a save whose
            // lowerings all hit their kept parts it bound a trait's whole
            // inventory for nothing (#2698).
            //
            // Another call at the same arguments and proof, as each child
            // `column!` boxes, binds what the first bound: once is enough.
            // The arguments are compared as types, never by name: two
            // modules' `Message`s are two types.
            let proof = self.proof(requirements, coerced);
            // A native `Self`'s impl is compiled whole into the adapter of
            // the call itself, as `_boxed::<Text>` builds `Text`'s vtable:
            // each slot a dispatch calls there is native code calling
            // native code, and no rawr adapter stands between them.
            if proof == Proof::Native {
                return;
            }
            let bound = (identity, given.into_boxed_slice(), proof);
            if !self.exact_bound.contains(&bound) {
                self.bind_trait_cell(bound.0, &bound.1, bound.2, span);
                self.exact_bound.push(bound);
            }
        }
    }

    /// What the call of a crate trait's member over `Self` whose types are
    /// `requirements` proves the executable dispatches through the trait's
    /// native impls (#2698). Only an executable's reveal and lowering
    /// narrow: the native build's plan binds the whole inventory it
    /// prepares.
    fn proof(
        &mut self,
        requirements: &[(ImmutableString, Ty, rawr_runtime::capability::Set)],
        coerced: &[ImmutableString],
    ) -> Proof {
        use rawr_import_vocabulary::classify::representability::signature::argument_impl_name;
        if self.models.collecting == Collecting::Inventory {
            return Proof::Unproven;
        }
        let own = argument_impl_name(0);
        let Some((_, receiver, _)) = requirements.iter().find(|(name, ..)| **name == *own) else {
            return Proof::Unproven;
        };
        match self.inference.resolve(receiver) {
            Ty::Script(..) => Proof::Program,
            // A program's value the call coerces is the trait's object by
            // now (`finish_stand_ins`), as `column!`'s `_boxed` of a widget
            // run from its crate's source is.
            Ty::Dyn(..) if coerced.iter().any(|name| **name == *own) => Proof::Program,
            // Any other object's `Self` is whatever made it, which any
            // impl may be.
            Ty::Dyn(..) => Proof::Unproven,
            receiver if settled(&receiver) => Proof::Native,
            _ => Proof::Unproven,
        }
    }

    /// A demand read's call of the trait's member `item` over `Self` on an
    /// open parameter bounded by the trait at `given`, as `self.content
    /// .operate(..)` of `W: Widget<..>` in `Container`'s impl, bound at the
    /// self type of each native impl of the trait at `given` (decision 2)
    /// with the call's other types, as rustc compiles it for each `W` the
    /// runner holds. The call gives what the trait's members alone don't,
    /// as the object `dyn Operation<()>` the `&mut dyn Operation` input is.
    /// Each call at one set of types binds once in a read, keyed by the
    /// trait, the member, `arguments`, the identities of `given`, and the
    /// call's other types, which the binding reads.
    fn bind_through_bound(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        requirements: &[(ImmutableString, Ty, rawr_runtime::capability::Set)],
        (identity, given): ([u8; 32], &[Ty]),
        (member, arguments): (ImmutableString, Box<[ImmutableString]>),
        span: Span,
    ) {
        use rawr_import_vocabulary::classify::representability::signature::argument_impl_name;
        let own = argument_impl_name(0);
        let mut receiver = None;
        let mut types = Vec::with_capacity(requirements.len());
        for (name, ty, _) in requirements {
            let ty = self.inference.resolve(ty);
            if **name == *own {
                receiver = Some(ty);
            } else if settled(&ty) {
                types.push((name.clone(), ty));
            } else {
                return;
            }
        }
        if !matches!(receiver, Some(Ty::Param(..))) {
            return;
        }
        let asked = Asked::Through {
            identity,
            member,
            arguments,
            types: types
                .iter()
                .map(|(name, ty)| (name.clone(), ty.spelled(&self.models, Spelling::Identity)))
                .collect(),
        };
        if !self.demand_bound.insert(asked) {
            return;
        }
        let host = self.models.host.clone();
        let mut headers = Vec::<(&ImplHeader, Option<&Dependency>)>::new();
        for (header, owner) in host.owned_impl_headers(identity) {
            if !headers.iter().any(|(kept, _)| *kept == header) {
                headers.push((header, owner));
            }
        }
        let order = item
            .signature()
            .declared_type_parameters()
            .collect::<Vec<_>>();
        let filling = self.filling(identity, given);
        for &(header, owner) in &headers {
            let alike = headers
                .iter()
                .filter(|(other, _)| other.self_type() == header.self_type())
                .count();
            if alike > 1 {
                continue;
            }
            for found in self.exact_instances(header, owner, given, None, &filling) {
                if found.self_type.is_text() {
                    self.bind_text_members(item, header, &found, &types, span);
                    continue;
                }
                let mut at = types.clone();
                self.bind_inherent_members(&found.self_type, span);
                at.push((own.as_ref().into(), found.self_type));
                at.sort_by_key(|(name, _)| order.iter().position(|declared| declared == name));
                self.bind_member(item, Some(at), None, span);
            }
        }
    }

    /// Each script impl of the crate trait `identity` from an opened
    /// module that the trait arguments `given` fit, with the impl's own
    /// parameters they fix and whose bounds hold there: a demand read's
    /// seed (decision 3). A parameter they leave open, as the content `W`
    /// of iced's `impl Widget<Message, Theme, Renderer> for Container<'_,
    /// W, Theme>`, stays the impl's, read through its bound.
    fn seed_demand(&mut self, identity: [u8; 32], given: &[Ty]) {
        let host = self.models.host.clone();
        let scripts = self
            .models
            .script_impls
            .iter()
            .filter(|script| {
                rawr_runtime::host::path::Path::parse(script.path.as_str())
                    .ok()
                    .and_then(|path| host.trait_header(&path))
                    .is_some_and(|header| header.identity() == identity)
            })
            .cloned()
            .collect::<Vec<_>>();
        for script in &scripts {
            let checkpoint = self.inference.checkpoint();
            let fixed = self.fixed_parameters(script, identity, given);
            self.inference.rollback(checkpoint);
            let Some(fixed) = fixed.filter(|fixed| !fixed.is_empty()) else {
                continue;
            };
            let seed = super::demand::Seed {
                methods: script.methods.clone(),
                fixed,
            };
            if !self.demand_seeds.contains(&seed) {
                self.demand_seeds.push(seed);
            }
        }
    }

    /// The parameters of `script` that `given` fixes to settled types, when
    /// it fits and the crate bound on each holds there.
    fn fixed_parameters(
        &mut self,
        script: &super::models::ScriptTraitImpl,
        identity: [u8; 32],
        given: &[Ty],
    ) -> Option<Vec<(ImmutableString, Ty)>> {
        let owner = self.inference.fresh();
        let (types, _) = self.apply_script_impl(script, &owner, identity, given)?;
        let substitution = types.iter().cloned().collect::<BTreeMap<_, _>>();
        let host = self.models.host.clone();
        for (name, bound) in script.crate_bounds.iter() {
            let bounded = self.inference.resolve(&substitution[name]);
            if !settled(&bounded) {
                continue;
            }
            let Some(header) = bound
                .opaque_trait()
                .and_then(|path| rawr_runtime::host::path::Path::parse(path).ok())
                .and_then(|path| host.trait_header(&path))
            else {
                continue;
            };
            let arguments = bound
                .opaque_arguments()
                .into_iter()
                .map(|argument| {
                    super::generics::instantiate(&Ty::from_resolved(argument), &substitution)
                })
                .collect::<Vec<_>>();
            if !self.bound_holds(&bounded, header.identity(), &arguments, None, 0) {
                return None;
            }
        }
        Some(
            types
                .into_iter()
                .filter_map(|(name, ty)| {
                    let ty = self.inference.resolve(&ty);
                    settled(&ty).then_some((name, ty))
                })
                .collect(),
        )
    }

    /// Binds each member of every native impl of the crate trait
    /// `identity` at the trait arguments `given`, as `bind_trait_instance`
    /// does, from the instance's cell (D1152.1): the uses it made the first
    /// time, kept by the trait and the arguments' types as the runner
    /// holds them, while the program's marked types are the ones they were
    /// bound against and each query the binding made of the registry
    /// answers the same (D1167.2, D1166): a growth that installs facades
    /// keeps each cell none of whose queries it answers otherwise. A save
    /// that edits a body, and lowering after reveal in one save, bind no
    /// instance again. What it binds is what `proof` proves (`bind_proven`),
    /// and the cell is kept by it too.
    fn bind_trait_cell(&mut self, identity: [u8; 32], given: &[Ty], proof: Proof, span: Span) {
        let Some(key) = self.trait_cell_key(identity, given, proof) else {
            self.bind_proven(identity, given, proof, span);
            return;
        };
        let registry = self.models.host.clone();
        let kept = cells(|cells| {
            // A crate type the program marks is its mirror where an impl
            // header names it, so the cells hold while the marks do.
            if cells.mirrors != self.models.mirrors {
                cells.mirrors.clone_from(&self.models.mirrors);
                cells.by.clear();
            }
            let kept = cells.by.get_mut(&key)?;
            // Made against another registry, it holds while what it asked
            // of that one answers the same here, which only then is asked.
            if !rawr_runtime::Shared::ptr_eq(&kept.made, &registry) {
                if !kept.made.answers_same(&registry, &kept.reads) {
                    cells.by.remove(&key);
                    return None;
                }
                kept.made = registry.clone();
            }
            rawr_runtime::host::Registry::read_again(&kept.reads);
            Some(kept.cell.clone())
        });
        let cell = kept.unwrap_or_else(|| {
            let before = std::mem::take(&mut self.demand_bound);
            // The cell's uses go where it is replayed, and nowhere else:
            // a read that makes the cell gives what one that reuses it does.
            let length = self.imported.as_ref().map(|context| context.uses.len());
            self.binding = Some(Vec::new());
            let ((), reads) = rawr_runtime::host::Registry::recording(|| {
                self.bind_proven(identity, given, proof, span);
            });
            let uses = self.binding.take().unwrap_or_default();
            if let (Some(context), Some(length)) = (self.imported.as_mut(), length) {
                context.uses.truncate(length);
                self.members.forget();
            }
            let inherent = std::mem::replace(&mut self.demand_bound, before);
            let cell = std::sync::Arc::new(Cell {
                uses: uses.into_boxed_slice(),
                inherent,
            });
            // Another thread's reading may have made it meanwhile, from the
            // same reads: the first stands.
            cells(|cells| match cells.by.entry(key.clone()) {
                std::collections::btree_map::Entry::Occupied(kept) => kept.get().cell.clone(),
                std::collections::btree_map::Entry::Vacant(vacant) => {
                    cells.made += 1;
                    vacant
                        .insert(Kept {
                            cell,
                            reads,
                            made: registry,
                        })
                        .cell
                        .clone()
                }
            })
        });
        self.demand_bound.extend(cell.inherent.iter().cloned());
        // A demand read names the cell, which its pass replays once
        // whichever reads ask for it (D1166.1).
        if self.demand.is_some() {
            self.demand_cells.push(Given { key, cell, span });
            return;
        }
        let Some(context) = self.imported.as_mut() else {
            return;
        };
        cell.replay(context.uses, &mut self.members, context.source, span);
    }

    /// The key of the instance of the crate trait `identity` at `given`,
    /// bound as `proof` proves: the arguments as the runner holds them, so
    /// two modules' `Message`s are two keys, whether the trait is the
    /// crate's here, which a program trait of its name shadows, and what
    /// the proof reaches. `None` without an imported lowering under way,
    /// which binds nothing a cell could keep.
    fn trait_cell_key(&mut self, identity: [u8; 32], given: &[Ty], proof: Proof) -> Option<Key> {
        let native = self
            .models
            .host
            .trait_name(&identity)
            .is_some_and(|name| self.models.native_trait(&name));
        let context = self.imported.as_mut()?;
        let types = given
            .iter()
            .map(|ty| {
                imported_surface_type(&self.inference, &self.models, ty, Span::NONE, context).ok()
            })
            .collect::<Option<Box<[_]>>>()?;
        let reach = match proof {
            Proof::Native | Proof::Program => Reach::Program,
            Proof::Unproven => Reach::Every,
        };
        Some(Key {
            identity,
            arguments: types,
            native,
            reach,
        })
    }

    /// Binds what `proof` proves of the crate trait `identity`'s native
    /// impls at the trait arguments `given` (#2698). A program's own `Self`
    /// crosses at the trait's stand-in, whose members are bound; a native
    /// one needs nothing past the call's own adapter. Anything else binds
    /// every impl that fits (`Scope::Inventory`).
    fn bind_proven(&mut self, identity: [u8; 32], given: &[Ty], proof: Proof, span: Span) {
        match proof {
            Proof::Native => {}
            Proof::Program => {
                let host = self.models.host.clone();
                let paths = host.trait_paths(&identity);
                let Some(first) = paths.first() else {
                    return;
                };
                let names = header_names(&host, first);
                self.bind_stand_in_members(identity, given, &paths, &names, span);
            }
            Proof::Unproven => {
                self.bind_trait_instance(identity, given, None, span, Scope::Inventory);
            }
        }
    }

    /// Binds each member of every native impl of the crate trait
    /// `identity` at the trait arguments `given`, for the self type `fixed`
    /// when there is one, as far as `scope` reaches. A scope that follows
    /// bounds binds each where-clause bound of a fitting impl at settled
    /// types as such an instance too, for its bounded type, one level
    /// down: an opened impl's body runs from source and calls through
    /// them, as `Container`'s `draw` calls `Catalog::style` at iced's
    /// `Theme` and `Renderer::fill_quad` at its renderer, and rustc
    /// compiles each for the impl's instance.
    fn bind_trait_instance(
        &mut self,
        identity: [u8; 32],
        given: &[Ty],
        fixed: Option<&Ty>,
        span: Span,
        scope: Scope,
    ) {
        let host = self.models.host.clone();
        let paths = host.trait_paths(&identity);
        let Some(first) = paths.first() else {
            return;
        };
        let names = header_names(&host, first);
        // The trait's stand-in is the runner's one type for a program's
        // value of it at these arguments, as a program's widget given to
        // `column!`'s `_boxed` is: each member over `Self` that takes the
        // value itself is bound at it.
        if scope.stand_in() {
            self.bind_stand_in_members(identity, given, &paths, &names, span);
        }
        let mut headers = Vec::<(&ImplHeader, Option<&Dependency>)>::new();
        for (header, owner) in host.owned_impl_headers(identity) {
            if !headers.iter().any(|(kept, _)| *kept == header) {
                headers.push((header, owner));
            }
        }
        let filling = self.filling(identity, given);
        let found = headers
            .iter()
            .flat_map(|&(header, owner)| {
                self.exact_instances(header, owner, given, fixed, &filling)
                    .into_iter()
                    .map(move |found| (header, found))
            })
            .collect::<Vec<_>>();
        for (header, found) in found {
            // A trait's impl for `&str` gives Rawr's string its members as
            // functions of the string (`surface::text`), each bound at the
            // impl's parameters.
            if found.self_type.is_text() {
                for written in &paths {
                    for member in host.members(&format!("{written}::__rawr_str")) {
                        if member.trait_of() == Some(&identity) {
                            let types = member_parameters(
                                member,
                                header.parameters(),
                                &found.parameters,
                                None,
                            );
                            self.bind_member(member, types, None, span);
                        }
                    }
                }
                continue;
            }
            let Ty::Host { proof, .. } = &found.self_type else {
                continue;
            };
            let owner_path = proof.definition.path();
            // Two impls of the trait for one type, at other arguments,
            // would share the type's members: neither is bound.
            let alike = headers
                .iter()
                .filter(|(other, _)| other.self_type() == header.self_type())
                .count();
            if alike > 1 {
                continue;
            }
            for member in host.members(&owner_path) {
                if member.trait_of() == Some(&identity) {
                    let mut known = found.parameters.clone();
                    known.extend(self.object_inputs(member, &found.parameters));
                    let types = member_parameters(member, header.parameters(), &known, None);
                    self.bind_member(member, types, None, span);
                }
            }
            // The trait's members over `Self`: a generic body's call through
            // its bound selects these where the impl leaves the member to
            // the trait, or its own member leaves a parameter open or has an
            // inherent namesake. A member the impl gives with all its
            // parameters fixed is the call's at this type, as
            // monomorphization calls it, so its form over `Self` is never
            // used (#2698). Each is bound once, under the first of the
            // trait's paths that has it (`bind_member` keys it by its item).
            let owner_parameters = proof
                .alias
                .as_ref()
                .unwrap_or(&proof.definition)
                .parameters();
            let self_leaves = self.impl_parameters_self_leaves(identity, &found.self_type);
            let impl_member = |name: &str| {
                let Some(self_leaves) = self_leaves.as_deref() else {
                    return false;
                };
                let mut own = host
                    .members(&owner_path)
                    .filter(|member| member.path_ref().name() == name)
                    .peekable();
                own.peek().is_some()
                    && own.all(|member| {
                        member.trait_of() == Some(&identity)
                            && !super::trait_call::leaves_parameter_open(
                                member,
                                owner_parameters,
                                self_leaves,
                            )
                    })
            };
            let trait_parameters = header_arguments(&names, given);
            for written in &paths {
                for member in host.members(&format!("{written}::__rawr_self")) {
                    if impl_member(member.path_ref().name()) {
                        continue;
                    }
                    let mut known = trait_parameters.clone();
                    known.extend(self.object_inputs(member, &trait_parameters));
                    let types = member_parameters(member, &[], &known, Some(&found.self_type));
                    self.bind_member(member, types, None, span);
                }
            }
            self.bind_inherent_members(&found.self_type, span);
            if let Some(bound) = scope.bound() {
                for (bounded, inner, arguments) in &found.bounds {
                    self.bind_trait_instance(*inner, arguments, Some(bounded), span, bound);
                }
            }
        }
    }

    /// Binds the member of a trait's impl for `&str` that `item`, the
    /// trait's member over `Self` a call through a bound makes, is at
    /// Rawr's string (`surface::text`), at the impl's parameters `found`
    /// fixes and the call's other `types`.
    fn bind_text_members(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        header: &ImplHeader,
        found: &Exact,
        types: &[(ImmutableString, Ty)],
        span: Span,
    ) {
        let path = item.path();
        let Some((trait_path, name)) = path.rsplit_once("::__rawr_self::") else {
            return;
        };
        let host = self.models.host.clone();
        let mut known = found.parameters.clone();
        known.extend(types.iter().cloned());
        for member in host.members(&format!("{trait_path}::__rawr_str")) {
            if member.path_ref().name() == name {
                let types = member_parameters(member, header.parameters(), &known, None);
                self.bind_member(member, types, None, span);
            }
        }
    }

    /// Binds each member of the native inherent impls of `self_type`, a
    /// type an exact instance settles, at that type (decision 5): a
    /// program makes and shapes such a value with them, as `row!` is
    /// `Row::with_children` and `.spacing(..)` follows it, both of `impl<W>
    /// Row<W>` at `Row<Element>`. A parameter of the member's own is each
    /// type a call can give it: one the signature erased, as the `impl
    /// IntoIterator<Item = W>` it reads as a `Vec<W>`, is left to the
    /// adapter, as the program's call leaves it, and one a crate trait's
    /// impls list in full is each type they're for, as `impl Into<Pixels>`
    /// is `u32` or `f32`, of which rustc selects one. A member that leaves
    /// any other type open, or takes a callable, isn't bound. Each type
    /// once.
    fn bind_inherent_members(&mut self, self_type: &Ty, span: Span) {
        let Ty::Host { proof, arguments } = self_type else {
            return;
        };
        let Some(identity) = proof.definition.identity().imported() else {
            return;
        };
        let asked = Asked::Inherent {
            definition: *identity.as_bytes(),
            ty: self_type.spelled(&self.models, Spelling::Identity),
        };
        if !self.demand_bound.insert(asked) {
            return;
        }
        let host = self.models.host.clone();
        let definition = proof.alias.as_ref().unwrap_or(&proof.definition);
        let mut owners = vec![proof.definition.path()];
        if definition.path() != owners[0] {
            owners.push(definition.path());
        }
        let owner = host.type_owner(&proof.definition.path()).cloned();
        let mut members = Vec::<&rawr_runtime::host::item::Definition>::new();
        for path in &owners {
            for member in host.members(path) {
                let inherent = member.trait_of().is_none()
                    && matches!(
                        member.kind(),
                        rawr_runtime::host::item::Kind::Method
                            | rawr_runtime::host::item::Kind::AssociatedFunction
                    );
                if inherent && !members.contains(&member) {
                    members.push(member);
                }
            }
        }
        for member in members {
            let checkpoint = self.inference.checkpoint();
            let mut parameters = member
                .receiver_parameters()
                .unwrap_or_else(|| definition.parameters())
                .iter()
                .cloned()
                .zip(arguments.iter().cloned())
                .collect::<BTreeMap<_, _>>();
            let fits = member.signature().instance().is_none_or(|instance| {
                self.instantiate_host_type(
                    instance,
                    &mut parameters,
                    "impl",
                    Span::NONE,
                    owner.as_ref(),
                    None,
                )
                .is_ok_and(|instance| self.unify_type(&instance, self_type))
            });
            let instances = fits
                .then(|| self.inherent_instances(member, &mut parameters, owner.as_ref()))
                .flatten()
                .unwrap_or_default();
            for types in instances {
                self.bind_member(member, Some(types), None, span);
            }
            self.inference.rollback(checkpoint);
        }
    }

    /// The instances of the inherent `member` at `parameters`, its impl's,
    /// each its declared parameters' types in order: a parameter of its
    /// own is each type `bind_inherent_members` says. `None` when one has
    /// none.
    fn inherent_instances(
        &mut self,
        member: &rawr_runtime::host::item::Definition,
        parameters: &mut BTreeMap<ImmutableString, Ty>,
        owner: Option<&Dependency>,
    ) -> Option<Vec<Vec<(ImmutableString, Ty)>>> {
        let mut instances = vec![Vec::new()];
        for name in member.signature().declared_type_parameters() {
            let choices = match parameters.get(&name) {
                Some(ty) => vec![self.inference.resolve(ty)],
                None if fixed_parameter(member, &name) || erased(member, &name) => {
                    vec![self.inference.fresh()]
                }
                None => self.listed_types(member, &name, parameters, owner)?,
            };
            let choices = choices
                .into_iter()
                .filter(|ty| matches!(ty, Ty::Infer(_)) || settled(ty))
                .collect::<Vec<_>>();
            if choices.is_empty() {
                return None;
            }
            instances = instances
                .into_iter()
                .flat_map(|types: Vec<(ImmutableString, Ty)>| {
                    let name = &name;
                    choices.iter().map(move |ty| {
                        let mut types = types.clone();
                        types.push((name.clone(), ty.clone()));
                        types
                    })
                })
                .collect();
        }
        Some(instances)
    }

    /// The types the impls of a crate trait list in full for the bound on
    /// `member`'s own parameter `name`, each a type with no parameter of
    /// its own (`impl Into<Pixels>`: `u32` and `f32`), in every such bound
    /// on it. `None` when no bound lists them.
    fn listed_types(
        &mut self,
        member: &rawr_runtime::host::item::Definition,
        name: &str,
        parameters: &mut BTreeMap<ImmutableString, Ty>,
        owner: Option<&Dependency>,
    ) -> Option<Vec<Ty>> {
        use rawr_runtime::host::signature::Pattern;
        let path = member.path();
        let mut listed: Option<Vec<Ty>> = None;
        for relation in member.signature().relations() {
            if relation.parameter() != name || !relation.is_exhaustive() {
                continue;
            }
            let mut types = Vec::new();
            for case in relation.cases() {
                if matches!(case.this(), Pattern::Variable(_) | Pattern::Parameter(_)) {
                    continue;
                }
                let ty = self
                    .pattern_type(
                        case.this(),
                        &mut BTreeMap::new(),
                        parameters,
                        (&path, Span::NONE),
                        owner,
                    )
                    .ok()
                    .map(|ty| self.inference.resolve(&ty));
                if let Some(ty) = ty.filter(|ty| settled(ty) && listable(ty))
                    && !types.contains(&ty)
                {
                    types.push(ty);
                }
            }
            listed = Some(match listed {
                Some(kept) => kept.into_iter().filter(|ty| types.contains(ty)).collect(),
                None => types,
            });
        }
        listed
    }

    /// The settled types the outputs of the crate trait `identity`'s own
    /// members over `Self` are at the trait arguments `given`, whatever
    /// `Self` is, that implement the trait there: iced's `Element<'_,
    /// Message, Theme, Renderer>`, which `Widget::_boxed` gives. Each
    /// fills an impl parameter only a bound by the trait constrains
    /// (`exact_instances`), as `W` of `impl<W, ..> Widget<..> for Row<W>`,
    /// so the runner holds `Row<Element>` that `row!` makes. Computed once
    /// per trait instance.
    fn filling(&mut self, identity: [u8; 32], given: &[Ty]) -> std::rc::Rc<[Ty]> {
        let names = given
            .iter()
            .map(|ty| ImmutableString::from(ty.name(&self.models).to_string()))
            .collect::<Box<[_]>>();
        let key = (identity, names);
        if let Some(found) = self.fillings.get(&key) {
            return found.clone();
        }
        let host = self.models.host.clone();
        let paths = host.trait_paths(&identity);
        let trait_parameters = paths
            .first()
            .map(|first| header_arguments(&header_names(&host, first), given))
            .unwrap_or_default();
        let headers = host.owned_impl_headers(identity).collect::<Vec<_>>();
        let mut found = Vec::<Ty>::new();
        for written in &paths {
            for member in host.members(&format!("{written}::__rawr_self")) {
                let owner = host.item_owner(&member.path()).cloned();
                let mut parameters = trait_parameters.clone();
                let checkpoint = self.inference.checkpoint();
                let output = self
                    .instantiate_host_type(
                        member.signature().output(),
                        &mut parameters,
                        "impl",
                        Span::NONE,
                        owner.as_ref(),
                        None,
                    )
                    .ok()
                    .map(|output| self.inference.resolve(&output));
                self.inference.rollback(checkpoint);
                let Some(output) = output.filter(|output| {
                    matches!(output, Ty::Host { .. }) && settled(output) && !found.contains(output)
                }) else {
                    continue;
                };
                let implements = headers.iter().any(|&(header, owner)| {
                    self.exact_instance(header, owner, given, Some(&output), &BTreeMap::new())
                        .is_some()
                });
                if implements {
                    found.push(output);
                }
            }
        }
        let found = std::rc::Rc::<[Ty]>::from(found);
        self.fillings.insert(key, found.clone());
        found
    }

    /// `header` at the trait arguments `given`, for the self type `fixed`
    /// when there is one, as `exact_instance` gives it. A parameter neither
    /// fixes, that the impl bounds by its own trait, as `W` of `impl<W,
    /// Message, Theme, Renderer> Widget<Message, Theme, Renderer> for
    /// Row<W> where W: Widget<Message, Theme, Renderer>`, is each of
    /// `filling` in turn.
    fn exact_instances(
        &mut self,
        header: &ImplHeader,
        owner: Option<&Dependency>,
        given: &[Ty],
        fixed: Option<&Ty>,
        filling: &[Ty],
    ) -> Vec<Exact> {
        if let Some(found) = self.exact_instance(header, owner, given, fixed, &BTreeMap::new()) {
            return vec![found];
        }
        if filling.is_empty() || header.arguments().len() != given.len() {
            return Vec::new();
        }
        let checkpoint = self.inference.checkpoint();
        let open =
            self.fit(header, owner, given, fixed, &BTreeMap::new())
                .map(|(parameters, _)| {
                    parameters
                        .into_iter()
                        .filter(|(_, ty)| !settled(&self.inference.resolve(ty)))
                        .map(|(name, _)| name)
                        .collect::<Vec<_>>()
                });
        self.inference.rollback(checkpoint);
        let Some(open) = open.filter(|open| !open.is_empty()) else {
            return Vec::new();
        };
        let bounded_by_its_trait = |name: &ImmutableString| {
            header.bounds().iter().any(|bound| {
                bound.trait_identity() == header.trait_identity()
                    && matches!(bound.ty().shape(), Shape::Parameter(own) if *own.to_string() == **name)
            })
        };
        if !open.iter().all(bounded_by_its_trait) {
            return Vec::new();
        }
        let mut fills = vec![BTreeMap::new()];
        for name in &open {
            fills = fills
                .into_iter()
                .flat_map(|fill: BTreeMap<ImmutableString, Ty>| {
                    filling.iter().map(move |ty| {
                        let mut fill = fill.clone();
                        fill.insert(name.clone(), ty.clone());
                        fill
                    })
                })
                .collect();
        }
        fills
            .iter()
            .filter_map(|fill| self.exact_instance(header, owner, given, fixed, fill))
            .collect()
    }

    /// Binds each member over `Self` of the trait `identity`, written at
    /// `paths` with the parameters `names`, that takes `Self` by value and
    /// names it nowhere else, at `given` with the trait's stand-in as
    /// `Self`, when the trait has an object (`object_stand_in.rs`).
    fn bind_stand_in_members(
        &mut self,
        identity: [u8; 32],
        given: &[Ty],
        paths: &[rawr_runtime::host::path::Path],
        names: &[ImmutableString],
        span: Span,
    ) {
        use rawr_import_vocabulary::classify::representability::signature::argument_impl_name;
        let host = self.models.host.clone();
        let Some(trait_name) = host.trait_name(&identity) else {
            return;
        };
        let has_object = rawr_runtime::host::path::Path::parse(&trait_name)
            .ok()
            .and_then(|path| host.trait_header(&path))
            .is_some_and(|header| header.object().is_some());
        if !has_object || !self.models.native_trait(&trait_name) {
            return;
        }
        let stand_in = Ty::Dyn(
            trait_name,
            given
                .iter()
                .enumerate()
                .map(|(index, argument)| (index.to_string().into(), argument.clone()))
                .collect(),
            super::ty::Auto::Unknown,
        );
        let own = argument_impl_name(0);
        let trait_parameters = header_arguments(names, given);
        for written in paths {
            for member in host.members(&format!("{written}::__rawr_self")) {
                let signature = member.signature();
                let by_value = signature.parameters().iter().any(|parameter| {
                    matches!(parameter.shape(), Shape::Parameter(name) if *name.to_string() == *own)
                });
                let named = signature
                    .parameters()
                    .iter()
                    .chain([signature.output()])
                    .filter(|ty| ty.mentions_parameter(&own))
                    .count();
                if !by_value || named != 1 {
                    continue;
                }
                let types = member_parameters(member, &[], &trait_parameters, Some(&stand_in));
                self.bind_member(member, types, Some(&own), span);
            }
        }
    }

    /// `header` at the trait arguments `given`, for the self type `fixed`
    /// when there is one: its self type, its own parameters and its
    /// where-clause bounds at settled types, when `given` fixes each
    /// parameter and the bounds hold.
    fn exact_instance(
        &mut self,
        header: &ImplHeader,
        owner: Option<&Dependency>,
        given: &[Ty],
        fixed: Option<&Ty>,
        fill: &BTreeMap<ImmutableString, Ty>,
    ) -> Option<Exact> {
        if header.arguments().len() != given.len() {
            return None;
        }
        let checkpoint = self.inference.checkpoint();
        let found = self.exact_at(header, owner, given, fixed, fill);
        self.inference.rollback(checkpoint);
        found
    }

    fn exact_at(
        &mut self,
        header: &ImplHeader,
        owner: Option<&Dependency>,
        given: &[Ty],
        fixed: Option<&Ty>,
        fill: &BTreeMap<ImmutableString, Ty>,
    ) -> Option<Exact> {
        let (parameters, self_type) = self.fit(header, owner, given, fixed, fill)?;
        let self_type = self.inference.resolve(&self_type);
        if !settled(&self_type) {
            return None;
        }
        let parameters = parameters
            .into_iter()
            .map(|(name, ty)| {
                let ty = self.inference.resolve(&ty);
                settled(&ty).then_some((name, ty))
            })
            .collect::<Option<BTreeMap<_, _>>>()?;
        let held = self.apply_impl(header, &self_type, given, owner)?;
        let mut bounds = Vec::with_capacity(held.traits.len());
        for (bounded, identity, arguments) in &held.traits {
            if !self.bound_holds(bounded, *identity, arguments, owner, 0) {
                return None;
            }
            let bounded = self.inference.resolve(bounded);
            let arguments = arguments
                .iter()
                .map(|argument| self.inference.resolve(argument))
                .collect::<Vec<_>>();
            if settled(&bounded) && arguments.iter().all(settled) {
                bounds.push((bounded, *identity, arguments));
            }
        }
        Some(Exact {
            self_type,
            parameters,
            bounds,
        })
    }

    /// Each borrowed trait-object input's own parameter of `member`, as
    /// `__rawr_object_0` of `Widget::operate`'s `&mut dyn Operation`, at
    /// the object of its bound: the trait at the bound's arguments, read at
    /// `known`, as a call that lends an object fills it (D872). An input
    /// whose bound leaves a type open fills none.
    fn object_inputs(
        &mut self,
        member: &rawr_runtime::host::item::Definition,
        known: &BTreeMap<ImmutableString, Ty>,
    ) -> BTreeMap<ImmutableString, Ty> {
        use rawr_import_vocabulary::classify::representability::signature::is_object_input;
        let path = member.path();
        let mut filled = BTreeMap::new();
        for (name, _) in member.signature().type_parameters() {
            if !is_object_input(&name) {
                continue;
            }
            // The one bound on it that names a trait: it needs no stand-in,
            // only the trait whose object fills it.
            let bounds = member
                .signature()
                .relations()
                .iter()
                .filter(|relation| relation.parameter() == name.as_str())
                .filter_map(|relation| {
                    let trait_name = self.models.host.trait_name(&relation.trait_identity()?)?;
                    Some((relation, trait_name))
                })
                .collect::<Vec<_>>();
            let [(relation, trait_name)] = &bounds[..] else {
                continue;
            };
            let mut parameters = known.clone();
            let checkpoint = self.inference.checkpoint();
            let arguments = relation
                .arguments()
                .iter()
                .map(|written| {
                    self.pattern_type(
                        written,
                        &mut BTreeMap::new(),
                        &mut parameters,
                        (&path, Span::NONE),
                        None,
                    )
                    .ok()
                    .map(|ty| self.inference.resolve(&ty))
                })
                .collect::<Option<Vec<_>>>();
            self.inference.rollback(checkpoint);
            if let Some(arguments) = arguments.filter(|arguments| arguments.iter().all(settled)) {
                let object = Ty::Dyn(
                    trait_name.clone(),
                    arguments
                        .into_iter()
                        .enumerate()
                        .map(|(index, argument)| (index.to_string().into(), argument))
                        .collect(),
                    super::ty::Auto::Unknown,
                );
                filled.insert(name, object);
            }
        }
        filled
    }

    /// The associated type `member` of the crate type `base` and its trait:
    /// the one the crate's impl of the trait that fits `base` gives, at
    /// the impl's parameters, as monomorphization reads `Renderer::
    /// Paragraph` of a body whose `Renderer` is iced's `fallback::
    /// Renderer<wgpu::Renderer, tiny_skia::Renderer>`. The trait is
    /// `written`, as `<Theme as Catalog>::Class` writes it, else the one
    /// trait declaring `member` whose impl fits. A value that is itself a
    /// projection on a crate type, as that impl's `A::Paragraph`, is read
    /// the same way. `None` when no one impl fits, or its value leaves a
    /// type open.
    pub(super) fn host_projection(
        &mut self,
        base: &Ty,
        written: Option<&str>,
        member: &str,
    ) -> Option<(ImmutableString, Ty)> {
        self.host_projection_at(base, written, member, BOUND_DEPTH)
    }

    fn host_projection_at(
        &mut self,
        base: &Ty,
        written: Option<&str>,
        member: &str,
        depth: usize,
    ) -> Option<(ImmutableString, Ty)> {
        let depth = depth.checked_sub(1)?;
        let base = self.inference.resolve(base);
        if !matches!(base, Ty::Host { .. }) || !settled(&base) {
            return None;
        }
        let host = self.models.host.clone();
        let identities = match written {
            Some(written) => {
                let parsed = rawr_runtime::host::path::Path::parse(written).ok()?;
                vec![host.trait_header(&parsed)?.identity()]
            }
            None => host.traits_declaring(member),
        };
        let mut found = Vec::<(ImmutableString, Ty)>::new();
        for identity in identities {
            let Some(trait_name) = host.trait_name(&identity) else {
                continue;
            };
            for (header, owner) in host.owned_impl_headers(identity) {
                let Some((_, value)) = header
                    .associated()
                    .iter()
                    .find(|(name, _)| name.as_str() == member)
                else {
                    continue;
                };
                let checkpoint = self.inference.checkpoint();
                let projected = self
                    .fit(header, owner, &[], Some(&base), &BTreeMap::new())
                    .and_then(|(mut parameters, _)| {
                        self.instantiate_host_type(
                            value,
                            &mut parameters,
                            "impl",
                            Span::NONE,
                            owner,
                            None,
                        )
                        .ok()
                    })
                    .map(|value| self.inference.resolve(&value));
                self.inference.rollback(checkpoint);
                let projected = match projected {
                    Some(Ty::Projection(inner, inner_trait, inner_member)) => self
                        .host_projection_at(
                            &inner,
                            (!inner_trait.is_empty()).then_some(inner_trait.as_str()),
                            &inner_member,
                            depth,
                        )
                        .map(|(_, ty)| ty),
                    projected => projected,
                };
                let Some(projected) = projected.filter(settled) else {
                    continue;
                };
                if !found
                    .iter()
                    .any(|(kept, ty)| *kept == trait_name && *ty == projected)
                {
                    found.push((trait_name.clone(), projected));
                }
            }
        }
        match <[_; 1]>::try_from(found) {
            Ok([found]) => Some(found),
            Err(_) => None,
        }
    }

    /// The parameters of the crate's impl of the trait `identity` for
    /// `self_type` that the type leaves open, as `Message`, `Theme` and
    /// `Renderer` of `impl<Message, Theme, Renderer> Widget<Message, Theme,
    /// Renderer> for Sized` are: only the trait's arguments give them, so
    /// only a call through the trait can (`leaves_parameter_open`). `None`
    /// unless one impl of the trait fits the type.
    pub(super) fn impl_parameters_self_leaves(
        &mut self,
        identity: [u8; 32],
        self_type: &Ty,
    ) -> Option<Vec<ImmutableString>> {
        let host = self.models.host.clone();
        let mut fitting = Vec::<Vec<ImmutableString>>::new();
        for (header, owner) in host.owned_impl_headers(identity) {
            let checkpoint = self.inference.checkpoint();
            if let Some((parameters, _)) =
                self.fit(header, owner, &[], Some(self_type), &BTreeMap::new())
            {
                let open = header
                    .parameters()
                    .iter()
                    .filter(|name| {
                        parameters
                            .get(*name)
                            .is_none_or(|ty| !settled(&self.inference.resolve(ty)))
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if !fitting.contains(&open) {
                    fitting.push(open);
                }
            }
            self.inference.rollback(checkpoint);
        }
        match <[_; 1]>::try_from(fitting) {
            Ok([open]) => Some(open),
            Err(_) => None,
        }
    }

    /// `header`'s parameters and self type, unified with the trait
    /// arguments `given` and the self type `fixed`, each parameter `fill`
    /// names at its type: what is left open stays open.
    fn fit(
        &mut self,
        header: &ImplHeader,
        owner: Option<&Dependency>,
        given: &[Ty],
        fixed: Option<&Ty>,
        fill: &BTreeMap<ImmutableString, Ty>,
    ) -> Option<(BTreeMap<ImmutableString, Ty>, Ty)> {
        let mut parameters = BTreeMap::new();
        for name in header.parameters() {
            let ty = fill
                .get(name)
                .cloned()
                .unwrap_or_else(|| self.inference.fresh());
            parameters.insert(name.clone(), ty);
        }
        for (written, argument) in header.arguments().iter().zip(given) {
            let written = self
                .instantiate_host_type(written, &mut parameters, "impl", Span::NONE, owner, None)
                .ok()?;
            if !self.unify_type(&written, argument) {
                return None;
            }
        }
        let self_type = self
            .instantiate_host_type(
                header.self_type(),
                &mut parameters,
                "impl",
                Span::NONE,
                owner,
                None,
            )
            .ok()?;
        if let Some(fixed) = fixed
            && !self.unify_type(&self_type, fixed)
        {
            return None;
        }
        Some((parameters, self_type))
    }

    /// Whether some impl of the crate trait `identity` at `arguments` fits
    /// `ty`, with its own bounds, as rustc proves an impl's where-clause.
    /// A trait no facade has an impl of, as std's, and a type still open
    /// are taken to hold: rustc proves those when the runner builds.
    pub(super) fn bound_holds(
        &mut self,
        ty: &Ty,
        identity: [u8; 32],
        arguments: &[Ty],
        owner: Option<&Dependency>,
        depth: usize,
    ) -> bool {
        let ty = self.inference.resolve(ty);
        if depth > BOUND_DEPTH || !settled(&ty) {
            return true;
        }
        let host = self.models.host.clone();
        let headers = host.owned_impl_headers(identity).collect::<Vec<_>>();
        if headers.is_empty() {
            return true;
        }
        headers.into_iter().any(|(header, declaring)| {
            let checkpoint = self.inference.checkpoint();
            let holds = self
                .apply_impl(header, &ty, arguments, declaring.or(owner))
                .is_some_and(|bounds| {
                    bounds
                        .traits
                        .iter()
                        .all(|(bounded, inner, inner_arguments)| {
                            self.bound_holds(bounded, *inner, inner_arguments, owner, depth + 1)
                        })
                });
            self.inference.rollback(checkpoint);
            holds
        })
    }

    /// The use of `member` at `types`, its declared parameters' types, among
    /// the body's uses once: a use of the item it defines at the same types
    /// is that use, whichever path spells either.
    fn bind_member(
        &mut self,
        member: &rawr_runtime::host::item::Definition,
        types: Option<Vec<(ImmutableString, Ty)>>,
        stand_in: Option<&str>,
        span: Span,
    ) {
        let Some(types) = types else {
            return;
        };
        if member.signature().takes_callable()
            || member
                .signature()
                .declared_length_parameters()
                .next()
                .is_some()
        {
            return;
        }
        let Some(selector) = member
            .imported_identity()
            .and_then(|selector| selector.try_clone().ok())
        else {
            return;
        };
        let Some(context) = self.imported.as_mut() else {
            return;
        };
        let mut surface = Vec::with_capacity(types.len());
        for (name, ty) in &types {
            let convert = if fixed_parameter(member, name) {
                fixed_surface_type
            } else {
                imported_surface_type
            };
            match convert(&self.inference, &self.models, ty, span, context) {
                Ok(ty) => surface.push(match stand_in {
                    Some(stand_in) => {
                        super::object_stand_in::standing_in(ty, name, &[stand_in.into()])
                    }
                    None => ty,
                }),
                Err(_) => return,
            }
        }
        let path: ImmutableString = member.path().into();
        let surface = surface.into_boxed_slice();
        let application = member.application().copied();
        if let Some(binding) = &mut self.binding {
            binding.push(Binding {
                path: path.clone(),
                selector: selector.clone(),
                types: surface.clone(),
                application,
            });
        }
        use_member(
            context.uses,
            &mut self.members,
            context.source,
            Binding {
                path,
                selector,
                types: surface,
                application,
            },
            span,
        );
    }
}

/// The use `binding` of `source` among `uses` once: a use of the item it
/// defines at the same types is that use, whichever path spells either.
/// `members` indexes `uses` by that identity, so a body that replays
/// thousands of members asks a set rather than scanning its uses for each.
fn use_member(
    uses: &mut Vec<ImportedUse>,
    members: &mut Members,
    source: rawr_runtime::program::source::Id,
    binding: Binding,
    span: Span,
) {
    let Binding {
        path,
        selector,
        types,
        application,
    } = binding;
    members.catch_up(uses);
    let member = Member::new(&selector, &types, &path);
    if members.seen.contains(&member) {
        return;
    }
    members.seen.insert(member);
    members.indexed += 1;
    uses.push(ImportedUse {
        source,
        path,
        definition: None,
        selector,
        types,
        open: false,
        beyond_class: false,
        unlent: false,
        constants: Box::default(),
        functions: Box::default(),
        mappers: Box::default(),
        callable: false,
        slots: Box::default(),
        fillers: Box::default(),
        application,
        stand_in_row: false,
        span,
    });
}

/// The identity `use_member` holds a use by: the item it defines and its
/// types, and the path that spells it unless the selector names a crate
/// item, which any path spells.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Member {
    selector: rawr_identity::Selector,
    types: Box<[rawr_import_vocabulary::classify::representability::convert::Type]>,
    path: Option<ImmutableString>,
}

impl Member {
    fn new(
        selector: &rawr_identity::Selector,
        types: &[rawr_import_vocabulary::classify::representability::convert::Type],
        path: &ImmutableString,
    ) -> Self {
        Self {
            selector: selector.clone(),
            types: types.into(),
            path: crate_item(selector).is_none().then(|| path.clone()),
        }
    }
}

/// The identities of a body's uses (`use_member`), for the first
/// `indexed` of them. Uses only ever join at the end while it holds;
/// anything else that changes them, as a truncation or a use's types
/// settling in place, forgets it (`forget`), and a shorter list than it
/// indexed is read again from the start.
#[derive(Debug, Default)]
pub(super) struct Members {
    seen: std::collections::BTreeSet<Member>,
    indexed: usize,
}

impl Members {
    /// Index the uses that joined `uses` since the last call.
    fn catch_up(&mut self, uses: &[ImportedUse]) {
        if uses.len() < self.indexed {
            self.forget();
        }
        for used in &uses[self.indexed..] {
            self.seen
                .insert(Member::new(&used.selector, &used.types, &used.path));
        }
        self.indexed = uses.len();
    }

    /// Drop the index: the uses changed other than at their end.
    pub(super) fn forget(&mut self) {
        self.seen.clear();
        self.indexed = 0;
    }
}

/// The crate traits a body's calls bound the exact native instances of,
/// each by its identity, its arguments and what the call proved
/// (`Parser::exact_bound`).
pub(super) type Bound = Vec<([u8; 32], Box<[Ty]>, Proof)>;

/// What a lowering's calls of a crate trait's member over `Self` bind of
/// the trait's native impls (#2698).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Collecting {
    /// Every impl that fits the call's trait arguments, with what each
    /// settles: what the native build's plan prepares for whatever a later
    /// save writes, and what every reading but an executable's binds.
    #[default]
    Inventory,
    /// What the call proves the executable it is lowered into dispatches
    /// (`Proof`): an executable a save swaps in calls nothing else.
    Proven,
}

impl Collecting {
    /// What a reveal for `purpose`, and the models it builds, binds: an
    /// executable's reveal reads its opaque bodies for their types alone
    /// and keeps none of their uses, so it binds what the executable's
    /// lowering binds, in the cells that lowering reads again.
    pub(super) const fn of(purpose: super::imported::Purpose) -> Self {
        match purpose {
            super::imported::Purpose::Plan => Self::Inventory,
            super::imported::Purpose::Executable => Self::Proven,
        }
    }
}

/// What one call of a crate trait's member over `Self` proves the
/// executable dispatches through the trait (#2698), as its producer
/// decides it (`Parser::proof`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Proof {
    /// `Self` is a settled crate type, coerced to the trait, as `column!`'s
    /// `_boxed` of iced's `Text`: a dispatch calls that type's native impl
    /// alone, which the call's own adapter compiles whole.
    Native,
    /// `Self` is a program's own type, which crosses at the trait's
    /// stand-in: its value dispatches through the stand-in's members.
    Program,
    /// Nothing narrower is proven, as for an object that didn't come from a
    /// program's value or an open `Self`, or the reading binds the
    /// inventory (`Collecting::Inventory`): every impl that fits.
    Unproven,
}

/// What a trait cell's binding reaches, as its key holds it
/// (`Proof`).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
pub(super) enum Reach {
    /// Every impl that fits (`Proof::Unproven`).
    Every,
    /// The stand-in's members (`Proof::Program`).
    Program,
}

/// How far `bind_trait_instance` binds a trait instance (#2698).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scope {
    /// Every impl that fits, the trait's stand-in's members, each settled
    /// owner's inherent members, and each impl's where-clause bounds one
    /// level down: the native build's inventory.
    Inventory,
    /// A where-clause bound `Inventory` follows: its impls' members and
    /// their owners' inherent members.
    InventoryBound,
}

impl Scope {
    /// Whether it binds the trait's stand-in's members.
    fn stand_in(self) -> bool {
        self == Self::Inventory
    }

    /// The scope each impl's where-clause bounds are bound in, when it
    /// follows them.
    fn bound(self) -> Option<Self> {
        match self {
            Self::Inventory => Some(Self::InventoryBound),
            Self::InventoryBound => None,
        }
    }
}

/// The types each crate trait instance's own members over `Self` give
/// that implement it there, by the trait and its arguments' names
/// (`Parser::filling`).
pub(super) type Fillings = BTreeMap<([u8; 32], Box<[ImmutableString]>), std::rc::Rc<[Ty]>>;

/// One use of a native member a trait instance binds (`bind_member`),
/// without the body and the place that first asked for it.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(super) struct Binding {
    path: ImmutableString,
    selector: rawr_identity::Selector,
    types: Box<[rawr_import_vocabulary::classify::representability::convert::Type]>,
    application: Option<[u8; 32]>,
}

/// What binding one crate trait instance did (`Parser::bind_trait_cell`):
/// the uses it made and the self types whose inherent members it bound.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct Cell {
    uses: Box<[Binding]>,
    inherent: super::demand::Bound,
}

impl Cell {
    /// Each of the cell's uses among `uses`, as uses of `source` at `span`.
    fn replay(
        &self,
        uses: &mut Vec<ImportedUse>,
        members: &mut Members,
        source: rawr_runtime::program::source::Id,
        span: Span,
    ) {
        for binding in &self.uses {
            use_member(uses, members, source, binding.clone(), span);
        }
    }
}

/// A trait instance's cell a demand read binds, where it first asks for
/// it: the read keeps the cell with it, which its pass replays once
/// whichever reads bind it (D1166.1).
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(super) struct Given {
    key: Key,
    cell: std::sync::Arc<Cell>,
    span: Span,
}

impl Given {
    /// The cell's key.
    pub(super) fn key(&self) -> &Key {
        &self.key
    }

    /// Each of the cell's uses among `uses`, as uses of `source`.
    pub(super) fn replay(
        &self,
        uses: &mut Vec<ImportedUse>,
        source: rawr_runtime::program::source::Id,
    ) {
        self.cell
            .replay(uses, &mut Members::default(), source, self.span);
    }
}

/// A cell's key (`Parser::trait_cell_key`).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
pub(super) struct Key {
    /// The trait's identity.
    identity: [u8; 32],
    /// Its arguments as the runner holds them.
    arguments: Box<[rawr_import_vocabulary::classify::representability::convert::Type]>,
    /// Whether the trait is the crate's, which a program trait of its name
    /// shadows.
    native: bool,
    /// What the binding reaches.
    reach: Reach,
}

/// The cells a thread's compiles made, the readings its waves run on
/// other threads among them (`wave::each`), against the marks they read.
#[derive(Default)]
pub(super) struct Cells {
    /// The crate types the program marked, which it holds as its mirrors.
    mirrors: std::collections::BTreeSet<Box<[ImmutableString]>>,
    by: BTreeMap<Key, Kept>,
    /// How many cells were made, rather than read.
    made: usize,
}

/// A cell a thread's compiles made, with what its binding read of the
/// registry.
struct Kept {
    cell: std::sync::Arc<Cell>,
    reads: rawr_runtime::host::reads::Reads,
    /// The registry its reads answer as they did when it was made: the one
    /// it was made against, or one a check found answers them the same.
    made: rawr_runtime::Shared<rawr_runtime::host::Registry>,
}

/// A thread's cells, as the threads that read beside it hold them.
pub(super) type Shelf = std::sync::Arc<std::sync::Mutex<Cells>>;

thread_local! {
    static CELLS: std::cell::RefCell<Shelf> = std::cell::RefCell::default();
}

/// What `read` gives of this thread's cells.
fn cells<T>(read: impl FnOnce(&mut Cells) -> T) -> T {
    let shelf = shelf();
    let mut cells = shelf
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    read(&mut cells)
}

/// This thread's cells, for a thread that reads beside it (`share`).
pub(super) fn shelf() -> Shelf {
    CELLS.with_borrow(Shelf::clone)
}

/// Take `shelf`, another thread's cells, as this thread's.
pub(super) fn share(shelf: Shelf) {
    CELLS.set(shelf);
}

/// How many crate trait instances this thread's compiles bound rather than
/// reading their cells (D1152.1).
pub fn instances_bound() -> usize {
    cells(|cells| cells.made)
}

/// Write `mark` after the path of each use of each cell this thread's
/// compiles keep, so a later compile's uses show which cells it reused:
/// how many cells it marked.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn mark_kept_cells(mark: &str) -> usize {
    cells(|cells| {
        for kept in cells.by.values_mut() {
            let uses = kept
                .cell
                .uses
                .iter()
                .map(|binding| Binding {
                    path: format!("{}{mark}", binding.path).into(),
                    ..binding.clone()
                })
                .collect();
            kept.cell = std::sync::Arc::new(Cell {
                uses,
                inherent: kept.cell.inherent.clone(),
            });
        }
        cells.by.len()
    })
}

/// Forget the cells this thread's compiles made, as a later runner's
/// thread starts with none while the lowerings it reads from disk hold.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn forget_kept_cells() {
    cells(|cells| cells.by.clear());
}

/// The path of each use the cells this thread's compiles keep bind,
/// sorted: what a reading bound of the trait instances its calls fixed.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn kept_cell_paths() -> Vec<String> {
    cells(|cells| {
        let mut paths = cells
            .by
            .values()
            .flat_map(|kept| kept.cell.uses.iter())
            .map(|binding| binding.path.to_string())
            .collect::<Vec<_>>();
        paths.sort();
        paths
    })
}

/// An impl header at an instance (`exact_instance`).
struct Exact {
    self_type: Ty,
    parameters: BTreeMap<ImmutableString, Ty>,
    /// Its where-clause bounds at settled types: the bounded type, the
    /// trait's identity and its arguments.
    bounds: Vec<(Ty, [u8; 32], Vec<Ty>)>,
}

/// The trait header's parameter names at `parsed`.
fn header_names(
    host: &rawr_runtime::host::Registry,
    parsed: &rawr_runtime::host::path::Path,
) -> Vec<ImmutableString> {
    host.trait_header(parsed)
        .map(|header| header.parameters().to_vec())
        .unwrap_or_default()
}

/// The trait's parameters by name, at `given`.
fn header_arguments(names: &[ImmutableString], given: &[Ty]) -> BTreeMap<ImmutableString, Ty> {
    names.iter().cloned().zip(given.iter().cloned()).collect()
}

/// The types of `member`'s declared type parameters, in its order: each
/// named as one of `parameters` is that one's, and each the member names
/// by its index (`argument_impl_index`) is, in index order, the next of
/// `declared` it doesn't name, else `self_type`. `None` when one is the
/// member's own, which no instance fixes, or they don't pair one to one.
fn member_parameters(
    member: &rawr_runtime::host::item::Definition,
    declared: &[ImmutableString],
    parameters: &BTreeMap<ImmutableString, Ty>,
    self_type: Option<&Ty>,
) -> Option<Vec<(ImmutableString, Ty)>> {
    let names = member
        .signature()
        .declared_type_parameters()
        .collect::<Vec<_>>();
    let mut unnamed = declared
        .iter()
        .filter(|name| !names.contains(name))
        .filter_map(|name| parameters.get(name).cloned())
        .chain(self_type.cloned());
    let mut indexed = names
        .iter()
        .filter_map(|name| {
            rawr_import_vocabulary::classify::representability::signature::argument_impl_index(name)
                .map(|index| (index, name.clone()))
        })
        .collect::<Vec<_>>();
    indexed.sort_by_key(|(index, _)| *index);
    let mut by_index = BTreeMap::new();
    for (_, name) in indexed {
        by_index.insert(name, unnamed.next()?);
    }
    names
        .into_iter()
        .map(|name| {
            let ty = parameters
                .get(&name)
                .or_else(|| by_index.get(&name))
                .cloned()?;
            Some((name, ty))
        })
        .collect()
}

/// Whether `member`'s parameter `name` is an iterable its signature
/// erased: no input or output names it, and no bound but the one that
/// gives its `Item`, as the `impl IntoIterator<Item = W>` of
/// `Row::with_children`, whose input is read as a `Vec<W>`, is. A call
/// leaves it to the adapter, which gives it the `Vec` it makes. An `impl
/// Into<T>` read as its `T` is not one: a call gives it its own type.
fn erased(member: &rawr_runtime::host::item::Definition, name: &str) -> bool {
    let signature = member.signature();
    let mut bounds = signature
        .relations()
        .iter()
        .filter(|relation| relation.parameter() == name)
        .peekable();
    bounds.peek().is_some()
        && bounds.all(|relation| {
            relation
                .associated()
                .is_some_and(|(_, associated)| associated.as_str() == "Item")
        })
        && !signature
            .parameters()
            .iter()
            .chain([signature.output()])
            .any(|ty| ty.mentions_parameter(name))
}

/// Whether a crate trait's impl for `ty` gives an instance the runner
/// can bind: a scalar, or a crate type of such types. An array, as
/// `impl From<[u16; 2]> for Padding` is for, crosses as a `Vec` the impl
/// isn't for.
fn listable(ty: &Ty) -> bool {
    match ty {
        Ty::Bool | Ty::Char | Ty::Int(_) | Ty::Float(_) => true,
        Ty::Host { arguments, .. } => arguments.iter().all(listable),
        _ => false,
    }
}

/// Whether `ty` holds nothing left to infer and no parameter.
fn settled(ty: &Ty) -> bool {
    !contains_inference(ty) && !reaches_param(ty)
}

#[cfg(test)]
mod tests {
    use super::{use_member, Binding, Members};
    use rawr_identity::Selector;
    use rawr_resolve::imported_use::ImportedUse;
    use rawr_runtime::Span;

    fn binding(path: &str, selector: Selector) -> Binding {
        Binding {
            path: path.into(),
            selector,
            types: Box::default(),
            application: None,
        }
    }

    /// A member a body binds again is the use it already has, and the uses
    /// stay in the order they were first bound, past a truncation too.
    #[test]
    fn a_member_bound_again_is_its_first_use_in_order() {
        let source = rawr_runtime::program::source::Id::from_index(0);
        let mut uses: Vec<ImportedUse> = Vec::new();
        let mut members = Members::default();
        let declaration = || Selector::Declaration;
        let field = || Selector::StructField(rawr_identity::Field::new(0, "x".into()));
        for (path, selector) in [
            ("a", declaration()),
            ("b", field()),
            ("a", declaration()),
            ("c", declaration()),
            ("b", field()),
        ] {
            use_member(
                &mut uses,
                &mut members,
                source,
                binding(path, selector),
                Span::NONE,
            );
        }
        let paths = |uses: &[ImportedUse]| {
            uses.iter()
                .map(|used| used.path.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&uses), ["a", "b", "c"]);
        uses.truncate(1);
        use_member(
            &mut uses,
            &mut members,
            source,
            binding("b", field()),
            Span::NONE,
        );
        assert_eq!(paths(&uses), ["a", "b"]);
    }
}
