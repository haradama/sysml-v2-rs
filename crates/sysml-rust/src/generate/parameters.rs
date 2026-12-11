//! What a behaviour is handed and hands back, and what a name in it reads.
//!
//! A definition has the parameters its generals declare as well as its
//! own, and a usage that binds one may call it anything: `in :>> x = w`
//! and `in side = w` both bind the `x` of what is performed. And a name in
//! a formula, a guard or a condition is a value of some Rust type, which
//! decides how Rust is to spell what is done with it.

use std::collections::HashSet;

use sysml_model::{ElementId, ElementKind};

use super::behavior::passed_in;
use super::*;

/// One parameter of a behaviour.
#[derive(Clone)]
pub(crate) struct Parameter {
    /// The nearest declaration of it.
    pub id: ElementId,
    /// What that one stands in the place of, further up.
    pub also: Vec<ElementId>,
}

impl Parameter {
    /// Every declaration of it, nearest first.
    pub(crate) fn declared(&self) -> impl Iterator<Item = ElementId> + '_ {
        std::iter::once(self.id).chain(self.also.iter().copied())
    }
    /// The name the nearest declaration of it gives it.
    pub(crate) fn name<'m>(&self, model: &'m Model) -> Option<&'m str> {
        model.effective_name(self.id)
    }
    /// Whether any declaration of it is called `name`.
    fn called(&self, model: &Model, name: &str) -> bool {
        self.declared()
            .any(|it| model.effective_name(it) == Some(name))
    }
}

impl<'a> Generator<'a> {
    /// The parameters of a behaviour, its own and then those its generals
    /// hand down, its result left out.
    pub(crate) fn parameters(&self, of: ElementId) -> Vec<Parameter> {
        self.parameters_above(of, &mut HashSet::from([of]))
    }
    fn parameters_above(&self, of: ElementId, seen: &mut HashSet<ElementId>) -> Vec<Parameter> {
        let model = self.model;
        let own: Vec<ElementId> = model
            .owned(of)
            .iter()
            .copied()
            .filter(|&it| model.direction(it).is_some())
            .filter(|&it| model.member_role(it) != Some(Role::Return))
            .collect();
        let mut found: Vec<Parameter> = own
            .iter()
            .map(|&id| Parameter {
                id,
                also: Vec::new(),
            })
            .collect();
        for general in self.model_generals(of) {
            if seen.insert(general) {
                let above = self.parameters_above(general, seen);
                let nearer = self.standing_for(&own, &above);
                for (parameter, nearer) in above.into_iter().zip(nearer) {
                    match found.iter_mut().find(|it| Some(it.id) == nearer) {
                        Some(mine) => mine.also.extend(parameter.declared()),
                        None => found.push(parameter),
                    }
                }
            }
        }
        found
    }
    /// The `in` parameters of a behaviour that have a name, in order.
    pub(crate) fn in_parameters(&self, def: ElementId) -> Vec<Parameter> {
        let mut parameters = self.parameters(def);
        parameters.retain(|it| passed_in(self.model, it.id) && it.name(self.model).is_some());
        parameters
    }
    /// The `out` parameters of a behaviour, in order.
    pub(crate) fn out_parameters(&self, def: ElementId) -> Vec<Parameter> {
        let mut parameters = self.parameters(def);
        parameters.retain(|it| super::behavior::passed_out(self.model, it.id));
        parameters
    }
    /// Which of `nearer` stands in the place of each of `further`: the one
    /// that says it redefines it, or is called what it is, or -- as KerML
    /// has the parameters of a behaviour redefine those of the one above
    /// -- is written in the same place as it.
    fn standing_for(&self, nearer: &[ElementId], further: &[Parameter]) -> Vec<Option<ElementId>> {
        let model = self.model;
        let says = |it: ElementId| sysml_model::redefined(model, it).is_some();
        let calls = |it: ElementId, parameter: &Parameter| {
            let name = model.effective_name(it);
            name.is_some_and(|name| parameter.called(model, name))
        };
        let directed: Vec<ElementId> = nearer
            .iter()
            .copied()
            .filter(|&it| model.direction(it).is_some())
            .collect();
        let stands = |(at, parameter): (usize, &Parameter)| {
            let redefines_it = |it: ElementId| {
                let up = lineage_of(model, it);
                says(it) && parameter.declared().any(|it| up.contains(&it))
            };
            let placed = directed.get(at).copied().filter(|&it| {
                !says(it)
                    && model.direction(it) == model.direction(parameter.id)
                    && !further.iter().any(|other| calls(it, other))
            });
            let mut candidates = nearer.iter().copied();
            let redefining = candidates.clone().find(|&it| redefines_it(it));
            let named = candidates.find(|&it| !says(it) && calls(it, parameter));
            redefining.or(named).or(placed)
        };
        further.iter().enumerate().map(stands).collect()
    }
    /// What a usage hands what it performs: each of the `in` parameters of
    /// that, and the feature of the usage that says what it is.
    pub(crate) fn handed(
        &self,
        usage: ElementId,
        performed: ElementId,
    ) -> Vec<(Parameter, Option<ElementId>)> {
        let model = self.model;
        let written: Vec<ElementId> = lineage_of(model, usage)
            .into_iter()
            .flat_map(|level| model.owned(level).iter().copied())
            .filter(|&it| model.kind(it).is_a(ElementKind::Feature))
            .filter(|&it| model.member_role(it) != Some(Role::Return))
            .collect();
        let parameters = self.parameters(performed);
        let bound = self.standing_for(&written, &parameters);
        let mut handed: Vec<_> = parameters.into_iter().zip(bound).collect();
        handed.retain(|(it, _)| passed_in(model, it.id) && it.name(model).is_some());
        handed
    }
    /// What a behaviour is made of: everything it owns and, of what its
    /// generals own, whatever nothing nearer stands in the place of.
    pub(crate) fn made_of(&self, def: ElementId) -> Vec<ElementId> {
        let model = self.model;
        let replaced = self.replaced(def, &|level| self.model_generals(level));
        let mut taken: HashSet<&str> = HashSet::new();
        let mut members = Vec::new();
        for level in self.machine_levels(def) {
            let mut named = Vec::new();
            for &child in model.owned(level) {
                let name = model.effective_name(child);
                let nearer = name.is_some_and(|name| taken.contains(name));
                if !nearer && !replaced.contains(&child) {
                    named.extend(name);
                    members.push(child);
                }
            }
            taken.extend(named);
        }
        members
    }
    /// The Rust type of a parameter: the one the nearest declaration of it
    /// that has one states.
    pub(crate) fn type_of_parameter(&self, parameter: &Parameter) -> Option<String> {
        let mut declared = parameter.declared();
        declared.find_map(|it| self.parameter_type(it))
    }
    /// The expression the value of a feature is written as.
    pub(crate) fn value_text(&self, usage: ElementId) -> Option<String> {
        let model = self.model;
        let says = valued(model, usage)?;
        let mut owned = model.owned(says).iter();
        let value = owned.find(|&&it| model.kind(it) == ElementKind::FeatureValue)?;
        expression_text(model, model.maybe(*value, "value")?.as_id()?)
    }
    /// What `chain` is called where `owner` is written, without the name
    /// of `owner` or of a general of it in front: `Trip::n`, in `Trip`, is
    /// its `n`. What is somebody else's is nothing that can be read there.
    pub(crate) fn unqualified<'t>(&self, owner: ElementId, chain: &'t str) -> Option<&'t str> {
        let Some((whose, name)) = chain.rsplit_once("::") else {
            return Some(chain);
        };
        let whose = whose.rsplit("::").next();
        let mut levels = self.machine_levels(owner).into_iter();
        levels
            .any(|level| self.model.name(level) == whose)
            .then_some(name)
    }
    /// A chain that leads off one of `parameters`, which are `owner`'s.
    pub(crate) fn through_parameters(
        &self,
        owner: ElementId,
        parameters: &[Parameter],
        chain: &str,
    ) -> Option<expr::Reference> {
        let mut names = self.unqualified(owner, chain)?.split('.');
        let leading = names.next()?;
        let mut parameters = parameters.iter();
        let parameter = parameters.find(|it| it.called(self.model, leading))?;
        let field = parameter.declared().find_map(|it| self.held_by(it))?;
        let rust = ident(parameter.name(self.model)?);
        self.along(field, rust, names, false)
    }
    /// What a feature that is no field of anything -- a parameter, what an
    /// event carries -- holds.
    pub(crate) fn held_by(&self, usage: ElementId) -> Option<Field> {
        self.field(usage, usage, usage)
    }
    /// The value a chain of names comes to: `rust` spells what `field`
    /// holds, and each of `names` is a field of what the one before it
    /// holds. Nothing where one of them is an `Option` or a `Vec`, which
    /// has no fields. `lent` says that whoever reads it does not own it.
    pub(crate) fn along<'n>(
        &self,
        mut field: Field,
        mut rust: String,
        names: impl Iterator<Item = &'n str>,
        lent: bool,
    ) -> Option<expr::Reference> {
        for name in names {
            if field.container != Container::One {
                return None;
            }
            let holds = held_type(self.model, field.usage)?;
            let mut fields = self.spelled_fields(holds).into_iter();
            field = fields.find(|it| it.name == name)?;
            rust = format!("{rust}.{}", field.spelled);
        }
        let ty = match &field.ty {
            FieldType::Scalar(name) => (*name).to_string(),
            FieldType::External(path) => path.clone(),
            FieldType::Generated(target) => type_ident(self.model.name(*target)?),
        };
        let mut reached = expr::Reference::typed(rust, &contained(ty, field.container));
        if !self.copied(&field) {
            let clonable = expr::Clonable(self.clonable(&field));
            reached.held = match lent {
                true => expr::Held::Lent(clonable),
                false => expr::Held::Owned(clonable),
            };
        }
        Some(reached)
    }
    /// Whether reading a field whole leaves it as it was.
    pub(crate) fn copied(&self, field: &Field) -> bool {
        field.container != Container::Many
            && match &field.ty {
                FieldType::Scalar(name) => copyable(name),
                FieldType::External(path) => copyable(path),
                FieldType::Generated(target) => self.shapes.get(target) == Some(&Shape::Enum),
            }
    }
    /// Whether what a field holds can be cloned.
    pub(crate) fn clonable(&self, field: &Field) -> bool {
        match &field.ty {
            FieldType::Scalar(_) => true,
            FieldType::External(path) => {
                copyable(path) || path == "String" || self.field_type_claims(field, "Clone")
            }
            FieldType::Generated(target) => self.derivable.contains(target),
        }
    }
}
