//! A value path whose head is a type (D1138.1): `P::State::default()`,
//! `Self::State::m`, `<T as Tr>::A::m`, `<<T as Tr>::A as Tr2>::m` and a
//! type alias to a projection. The type parser reads the head and the last
//! segment is the member, as rustc reads the path.

use super::tokens::text_end;
use super::ty::{Parameter, Ty};
use super::{Error, ParsedExpr, Parser};
use rawr_runtime::resolved;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::{ImmutableString, Position, Span};

/// The head of a type-headed path: the type, and the trait and associated
/// type of its last projection where the projection's base is a generic
/// parameter, whose bounds a generic body chooses the member by.
pub(super) struct Head {
    pub ty: Ty,
    pub projected: Option<(ImmutableString, ImmutableString)>,
}

impl Parser<'_> {
    /// The type `name` names as the base of a projection in a value path:
    /// a parameter, `Self`, an instance's parameter or a type an impl gives
    /// associated types, with whether it is generic in the written body.
    fn projection_head_base(&self, name: &str) -> Option<(Ty, bool)> {
        if self.bindings.contains_key(name) {
            return None;
        }
        if let Some(ty) = self.trait_parameters.get(name) {
            return Some((ty.clone(), true));
        }
        // `Ticker::State` of a type that isn't a parameter is ambiguous to
        // rustc (E0223), which asks for `<Ticker as Program>::State`.
        if !self.generics.contains_key(name) && name != "Self" {
            return None;
        }
        let base = self.projection_base(name)?;
        let generic = matches!(self.inference.resolve(&base), Ty::Param(..));
        Some((base, generic))
    }

    /// std's path to the std type the program's alias `name` names, as
    /// `std::borrow::Cow` of `type Hint<'a> = Cow<'a, str>;`, where std
    /// declares one struct or enum of its name. `None` for an alias of
    /// anything else, as a primitive's.
    pub(super) fn std_alias_path(&self, name: &str) -> Option<&'static str> {
        let alias = self.models.alias(name)?;
        let Some(resolved::Type::Path(resolved::Path {
            name: target,
            target: resolved::Target::Builtin,
            ..
        })) = alias.target.as_deref()
        else {
            return None;
        };
        // A prelude type, as `Option`, by the prelude's name, which nothing
        // here shadows.
        if self.models.get(target).is_none()
            && self.models.import(target).is_none()
            && let Some(prelude) = rawr_runtime::std_table::prelude(rawr_resolve::std_path::EDITION)
                .find(|path| path.path.rsplit("::").next() == Some(target.as_str()))
        {
            return prelude.path.rsplit("::").next();
        }
        let named =
            rawr_runtime::std_table::named(target, rawr_runtime::std_table::Namespace::Type);
        let first = named.first()?;
        (matches!(first.kind, "struct" | "enum")
            && named.iter().all(|path| path.definition == first.definition))
        .then_some(first.path)
    }

    /// `Name::A::m`, `Name::A::B::m` or `S::m` of an alias `S` to a
    /// projection, from `Name` read: the head, when the path is one.
    pub(super) fn type_headed_path(
        &mut self,
        name: &ImmutableString,
        name_span: Span,
    ) -> Result<Option<Head>, Error> {
        if !matches!(self.peek(), Token::DoubleColon) {
            return Ok(None);
        }
        // `S::m` of `type S = <Ticker as Program>::State;`.
        if !self.generics.contains_key(name.as_str())
            && !self.bindings.contains_key(name.as_str())
            && let Some(alias) = self.models.alias(name).cloned()
            && matches!(
                alias.target.as_deref(),
                Some(resolved::Type::Path(resolved::Path {
                    target: resolved::Target::Projection(..),
                    ..
                }))
            )
        {
            let ty = self.parse_alias_type(name.clone(), name_span, &alias)?;
            return Ok(Some(Head {
                ty,
                projected: None,
            }));
        }
        let mut ahead = self.input.clone();
        let projects = matches!(ahead.next(), Some((Token::DoubleColon, _)))
            && matches!(ahead.next(), Some((Token::Identifier(_), _)))
            && matches!(ahead.next(), Some((Token::DoubleColon, _)))
            && matches!(ahead.next(), Some((Token::Identifier(_), _)));
        if !projects {
            return Ok(None);
        }
        let Some((base, generic)) = self.projection_head_base(name) else {
            return Ok(None);
        };
        let Some((Token::Identifier(first), at)) = self.input.clone().nth(1) else {
            return Ok(None);
        };
        let first: ImmutableString = first.as_str().into();
        let span = Span::new(at, text_end(at, &first));
        if self.projection_trait(&base, None, &first, span).is_err() {
            return Ok(None);
        }
        self.projected_head(base, None, generic).map(Some)
    }

    /// The projections `::A::B` after `base` while another `::` segment
    /// follows each, with `written` the trait of the first, from the `::`
    /// before `A`: what the path's last segment is a member of.
    pub(super) fn projected_head(
        &mut self,
        base: Ty,
        written: Option<ImmutableString>,
        generic: bool,
    ) -> Result<Head, Error> {
        let mut ty = base;
        let mut written = written;
        let mut projected = None;
        loop {
            let mut ahead = self.input.clone();
            let more = matches!(ahead.next(), Some((Token::DoubleColon, _)))
                && matches!(ahead.next(), Some((Token::Identifier(_), _)))
                && matches!(ahead.next(), Some((Token::DoubleColon, _)));
            if !more {
                break;
            }
            self.next();
            let (member, member_span) = self.expect_qualified_name()?;
            let trait_name = self.projection_trait(&ty, written.take(), &member, member_span)?;
            projected = Some((trait_name.clone(), member.clone()));
            ty = self
                .inference
                .resolve(&Ty::Projection(Box::new(ty), trait_name, member));
        }
        Ok(Head {
            ty,
            projected: projected.filter(|_| generic),
        })
    }

    /// The member after `::` of the type `head`: a parameter's by its
    /// bounds; a projection of a generic base's by the bounds its trait
    /// declares, as the generic read chooses it (D1138.3); else the type's
    /// own function, then a trait's the type implements, then a prelude
    /// trait's, as rustc resolves `Type::member`.
    pub(super) fn parse_type_member(
        &mut self,
        head: Head,
        head_span: Span,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        let resolved = self.inference.resolve(&head.ty);
        if let Ty::Param(name, Parameter::Declared) = &resolved
            && self.generics.contains_key(name.as_str())
        {
            return self.parse_generic_parameter_path(name.clone(), head_span);
        }
        self.expect(Token::DoubleColon, "'::' before a type's member")?;
        let Some((Token::Identifier(member), member_at)) = self.input.clone().next() else {
            return Err(self.unsupported("a type's member that is not a name"));
        };
        let member: ImmutableString = member.as_str().into();
        let member_span = Span::new(member_at, text_end(member_at, &member));
        let declares = |this: &Self, trait_name: &str| {
            this.models
                .traits
                .get(trait_name)
                .is_some_and(|(_, declared)| {
                    declared
                        .functions
                        .iter()
                        .any(|function| function.name.text == member)
                })
        };
        let std_trait = |name: &str| {
            rawr_resolve::std_trait::anywhere(name)
                .filter(|definition| rawr_resolve::std_trait::member(definition, &member))
                .map(rawr_resolve::std_trait::known)
        };
        if let Some((trait_name, associated)) = &head.projected
            && let Some((bounds, traits)) = self.associated_bounds(trait_name, associated).cloned()
        {
            let mut program = traits.iter().filter(|bound| declares(self, &bound.text));
            if let (Some(bound), None) = (program.next(), program.next()) {
                let bound = bound.text.clone();
                return self.parse_trait_path_call(Some(resolved), bound, head_span, None, start);
            }
            if let Some(std) = bounds.iter().find_map(|kind| std_trait(kind.name())) {
                return self.parse_typed_std_trait_call(std, Some(resolved), None, start);
            }
        }
        if let Ty::Script(id, _) = &resolved
            && let Some(definition) = self.models.method(*id, &member).cloned()
        {
            let (member, member_span) = self.expect_member_name()?;
            return self.parse_owner_function(resolved, definition, head_span, member, member_span);
        }
        let implemented = self
            .models
            .traits
            .keys()
            .filter(|trait_name| declares(self, trait_name))
            .filter(|trait_name| self.type_implements(&resolved, trait_name))
            .cloned()
            .collect::<Vec<_>>();
        if let [trait_name] = &implemented[..] {
            let trait_name = trait_name.clone();
            return self.parse_trait_path_call(Some(resolved), trait_name, head_span, None, start);
        }
        let mut prelude = rawr_runtime::std_table::prelude(rawr_resolve::std_path::EDITION)
            .filter(|path| path.kind == "trait")
            .filter_map(|path| std_trait(path.path.rsplit("::").next().unwrap_or_default()));
        if let (Some(std), None) = (prelude.next(), prelude.next()) {
            return self.parse_typed_std_trait_call(std, Some(resolved), None, start);
        }
        Err(Error::UnknownMember {
            owner: resolved.name(&self.models),
            member,
            reference: member_span,
        })
    }
}
