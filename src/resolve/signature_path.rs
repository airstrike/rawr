//! The paths an item's signatures write: each with the place it is
//! written in, written again through a renamed module, or collected.

use std::collections::BTreeMap;

use rawr_runtime::ImmutableString;

/// Each path of `item`'s signatures that starts at a module a `use` binds
/// under another name, as `_serde::Serialize` after `extern crate serde as
/// _serde;` or `s::fmt::Formatter` after `use std as s;`, written from the
/// module's own path, as rustc reads it through the binding.
pub(crate) fn write_renamed_modules(
    item: &mut rawr_runtime::item::Parsed,
    modules: &BTreeMap<ImmutableString, ImmutableString>,
) {
    use rawr_runtime::item::type_ref::{Path, Segment};
    let renamed = modules
        .iter()
        .filter(|(name, qualified)| qualified.rsplit("::").next() != Some(name.as_str()))
        .collect::<BTreeMap<_, _>>();
    if renamed.is_empty() {
        return;
    }
    let path = |path: &mut Path, _: Place| {
        if path.global {
            return;
        }
        let Some(module) = path
            .segments
            .first()
            .filter(|first| first.arguments.is_empty())
            .and_then(|first| renamed.get(&first.name.text))
        else {
            return;
        };
        let (at, span) = (path.segments[0].name.span, path.segments[0].span);
        path.segments = module
            .split("::")
            .map(|text| Segment {
                name: rawr_runtime::item::Name {
                    text: text.into(),
                    span: at,
                },
                arguments: Box::default(),
                span,
            })
            .chain(path.segments.iter().skip(1).cloned())
            .collect();
    };
    each_signature_path(item, &path);
}

/// Where a signature writes a path: as a type, or as a trait it bounds or
/// implements.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// A type: a field's, a parameter's, an alias's target or an impl's
    /// owner, at any depth of their arguments. A trait object's path
    /// (`dyn::Trait`) is one.
    Type,
    /// A trait a generic bound, an argument-position or return-position
    /// `impl Trait`, or an impl's header names.
    Trait,
}

/// Call `path` on each path of `item`'s signatures, with the place it is
/// written in: its types, at any depth of their arguments, an impl's
/// associated types, its generic bounds, an `impl Trait`'s and an impl's
/// trait.
pub(crate) fn each_signature_path(
    item: &mut rawr_runtime::item::Parsed,
    path: &impl Fn(&mut rawr_runtime::item::type_ref::Path, Place),
) {
    use rawr_runtime::item::type_ref::{Argument, Path, Type, IMPL_TYPE};
    fn ty(written: &mut Type, path: &impl Fn(&mut Path, Place)) {
        match written {
            Type::Unit(_) => {}
            Type::Tuple { members, .. } => {
                for member in members.iter_mut() {
                    ty(member, path);
                }
            }
            Type::Path(written) => {
                path(written, Place::Type);
                // `impl Bound + Bound` parses to the path `impl<Bound,
                // Bound>`: its arguments are traits.
                let opaque = matches!(&written.segments[..], [segment]
                    if segment.name.text == IMPL_TYPE);
                for segment in written.segments.iter_mut() {
                    for argument in segment.arguments.iter_mut() {
                        match argument {
                            Argument::Type(Type::Path(bound)) if opaque => {
                                path(bound, Place::Trait);
                                for segment in bound.segments.iter_mut() {
                                    for argument in segment.arguments.iter_mut() {
                                        if let Argument::Type(argument) = argument {
                                            ty(argument, path);
                                        }
                                    }
                                }
                            }
                            Argument::Type(argument) => ty(argument, path),
                            Argument::Lifetime(_) => {}
                        }
                    }
                }
            }
            Type::Reference { target, .. } => ty(target, path),
        }
    }
    // A bound's trait, and the types its arguments name: `Paint` of
    // `T: Into<crate::paint::Paint>`.
    let bound = |bound: &mut Path| {
        path(bound, Place::Trait);
        for segment in bound.segments.iter_mut() {
            for argument in segment.arguments.iter_mut() {
                if let Argument::Type(argument) = argument {
                    ty(argument, path);
                }
            }
        }
    };
    let generics = |generics: &mut [rawr_runtime::item::GenericParam]| {
        for generic in generics.iter_mut() {
            let mut bounds = generic.bounds.to_vec();
            for written in &mut bounds {
                bound(written);
            }
            generic.bounds = bounds.into_boxed_slice();
            // A default and the types its bounds' equalities name, as
            // `Theme = crate::Theme`.
            if let Some(default) = &mut generic.default {
                ty(default, path);
            }
            // The type a `where` bound on another type bounds, as
            // `<Theme as container::Catalog>::Class<'a>`.
            if let Some(fixed) = &mut generic.fixed {
                ty(fixed, path);
            }
            let mut projections = generic.projections.to_vec();
            for (.., projected) in &mut projections {
                ty(projected, path);
            }
            generic.projections = projections.into_boxed_slice();
        }
    };
    let function = |function: &mut rawr_runtime::item::Function| {
        generics(&mut function.generics);
        for parameter in function.parameters.iter_mut() {
            ty(&mut parameter.ty, path);
        }
        if let Some(output) = &mut function.output {
            ty(output, path);
        }
    };
    match item {
        rawr_runtime::item::Parsed::Struct(item) => {
            generics(&mut item.generics);
            for field in item.fields.iter_mut() {
                ty(&mut field.ty, path);
            }
        }
        rawr_runtime::item::Parsed::Enum(item) => {
            generics(&mut item.generics);
            for variant in item.variants.iter_mut() {
                for payload in variant.payload.iter_mut() {
                    ty(payload, path);
                }
            }
        }
        rawr_runtime::item::Parsed::Impl(item) => {
            generics(&mut item.generics);
            ty(&mut item.owner, path);
            if let Some(trait_) = &mut item.trait_ {
                path(trait_, Place::Trait);
            }
            for member in item.functions.iter_mut() {
                function(member);
            }
            // An associated type is a signature's type, as iced's
            // `type Executor = iced_futures::backend::default::Executor;`.
            for (_, associated) in item.associated.iter_mut() {
                ty(associated, path);
            }
        }
        rawr_runtime::item::Parsed::Trait(item) => {
            for member in item.functions.iter_mut() {
                function(member);
            }
        }
        rawr_runtime::item::Parsed::Function(item) => function(item),
        rawr_runtime::item::Parsed::TypeAlias(item) => ty(&mut item.target, path),
        rawr_runtime::item::Parsed::Module(_) | rawr_runtime::item::Parsed::Use(_) => {}
    }
}

pub(crate) fn collect_item_type_paths<'a>(
    item: &'a rawr_runtime::item::Parsed,
    output: &mut Vec<&'a rawr_runtime::item::type_ref::Path>,
) {
    match item {
        rawr_runtime::item::Parsed::Struct(item) => {
            output.extend(
                item.generics
                    .iter()
                    .flat_map(|generic| generic.bounds.iter()),
            );
            collect_default_type_paths(&item.generics, output);
            for field in &item.fields {
                collect_type_paths(&field.ty, output);
            }
        }
        rawr_runtime::item::Parsed::Enum(item) => {
            output.extend(
                item.generics
                    .iter()
                    .flat_map(|generic| generic.bounds.iter()),
            );
            collect_default_type_paths(&item.generics, output);
            for variant in &item.variants {
                for ty in &variant.payload {
                    collect_type_paths(ty, output);
                }
            }
        }
        rawr_runtime::item::Parsed::Impl(item) => {
            collect_type_paths(&item.owner, output);
            // `impl component::Component<..> for C`, or a bound's
            // `renderer::Renderer`: a facade trait by its module.
            output.extend(item.trait_.iter());
            output.extend(
                item.generics
                    .iter()
                    .flat_map(|generic| generic.bounds.iter()),
            );
            for function in &item.functions {
                collect_function_type_paths(function, output);
            }
        }
        rawr_runtime::item::Parsed::Trait(item) => {
            collect_default_type_paths(&item.generics, output);
            for function in &item.functions {
                collect_function_type_paths(function, output);
            }
        }
        rawr_runtime::item::Parsed::Function(item) => collect_function_type_paths(item, output),
        rawr_runtime::item::Parsed::TypeAlias(item) => {
            collect_default_type_paths(&item.generics, output);
            collect_type_paths(&item.target, output);
        }
        rawr_runtime::item::Parsed::Module(_) | rawr_runtime::item::Parsed::Use(_) => {}
    }
}

/// The types the defaults of `generics` name, as `crate::Theme` of
/// `type Element<'a, Message, Theme = crate::Theme> = ..`: a header's
/// types, resolved where the item is declared, as rustc resolves them.
fn collect_default_type_paths<'a>(
    generics: &'a [rawr_runtime::item::GenericParam],
    output: &mut Vec<&'a rawr_runtime::item::type_ref::Path>,
) {
    for ty in generics
        .iter()
        .filter_map(|generic| generic.default.as_ref())
    {
        collect_type_paths(ty, output);
    }
}

fn collect_function_type_paths<'a>(
    function: &'a rawr_runtime::item::Function,
    output: &mut Vec<&'a rawr_runtime::item::type_ref::Path>,
) {
    for parameter in &function.parameters {
        collect_type_paths(&parameter.ty, output);
    }
    if let Some(ty) = &function.output {
        collect_type_paths(ty, output);
    }
    // The types its bounds name, as `container::StyleFn` of iced's `where
    // <Theme as container::Catalog>::Class<'a>: From<container::StyleFn<'a,
    // Theme>>`, and the type such a `where` bound bounds.
    for generic in &function.generics {
        for bound in &generic.bounds {
            for segment in &bound.segments {
                for argument in &segment.arguments {
                    if let rawr_runtime::item::type_ref::Argument::Type(ty) = argument {
                        collect_type_paths(ty, output);
                    }
                }
            }
        }
        for ty in generic
            .default
            .iter()
            .chain(&generic.fixed)
            .chain(generic.projections.iter().map(|(.., ty)| ty))
        {
            collect_type_paths(ty, output);
        }
    }
}

fn collect_type_paths<'a>(
    ty: &'a rawr_runtime::item::type_ref::Type,
    output: &mut Vec<&'a rawr_runtime::item::type_ref::Path>,
) {
    match ty {
        rawr_runtime::item::type_ref::Type::Unit(_) => {}
        rawr_runtime::item::type_ref::Type::Tuple { members, .. } => {
            for member in members {
                collect_type_paths(member, output);
            }
        }
        rawr_runtime::item::type_ref::Type::Path(path) => {
            output.push(path);
            for segment in &path.segments {
                for argument in &segment.arguments {
                    if let rawr_runtime::item::type_ref::Argument::Type(ty) = argument {
                        collect_type_paths(ty, output);
                    }
                }
            }
        }
        rawr_runtime::item::type_ref::Type::Reference { target, .. } => {
            collect_type_paths(target, output);
        }
    }
}
