//! What a document leaves out because it can be worked out.
//!
//! KerML 10.3 lets a document carry no derived property, or some and not
//! others, and a model here keeps a handful of those as if they were not
//! derived, because that is where everything reading it looks: what a
//! transition waits for, what a `satisfy` is of and by, what a connector
//! relates. Read as it stands, a document without them came to a model of
//! transitions that wait for nothing. Here each one left out is worked out
//! from what the document says of ownership, which it may not leave out.

use std::collections::HashMap;

use sysml_model::{ElementId, ElementKind as K, Model, Role, Value};

/// Fill in what `ids` leave out. `features` is the `kind` each membership
/// of a transition's feature states, by that feature.
pub(crate) fn complete(
    model: &mut Model,
    ids: &[ElementId],
    features: &HashMap<ElementId, String>,
) {
    for (property, of) in IN_ORDER {
        for &id in ids {
            let kind = model.kind(id);
            if kind.feature(property).is_none() || model.maybe(id, property).is_some() {
                continue;
            }
            if let Some(value) = of(model, id, features) {
                model.set(id, property, value);
            }
        }
    }
}

type WorkedOut = fn(&Model, ElementId, &HashMap<ElementId, String>) -> Option<Value>;

/// Each property, and how it is worked out: one that another is worked
/// out from stands before it.
const IN_ORDER: [(&str, WorkedOut); 8] = [
    ("triggerAction", |model, id, features| {
        transition_feature(model, id, features, "trigger")
    }),
    ("guardExpression", |model, id, features| {
        transition_feature(model, id, features, "guard")
    }),
    ("effectAction", |model, id, features| {
        transition_feature(model, id, features, "effect")
    }),
    // a chain's steps are the `chainingFeature`s of its `FeatureChaining`s
    ("chainingFeature", |model, id, _| {
        list(references(model, id, K::FeatureChaining, "chainingFeature"))
    }),
    ("referent", |model, id, _| {
        let named = references(model, id, K::Membership, "memberElement");
        let held = model.owned(id).iter().copied();
        let held = held.filter(|&it| model.kind(it).is_a(K::Feature) && model.owning_member(it));
        one(named.into_iter().chain(held).next())
    }),
    ("relatedFeature", |model, id, _| {
        let ends = model.owned(id).iter().copied();
        let ends = ends.filter(|&it| sysml_model::relates_through(model, it));
        list(ends.filter_map(|it| referenced(model, it)).collect())
    }),
    ("satisfiedRequirement", |model, id, _| {
        one(referenced(model, id).or(Some(id)))
    }),
    ("satisfyingFeature", |model, id, _| {
        let subject = *model
            .owned(id)
            .iter()
            .find(|&&it| model.member_role(it) == Some(Role::Subject))?;
        let value = owned_by_kind(model, subject, K::FeatureValue)?;
        let named = model
            .owned(value)
            .iter()
            .find_map(|&it| sysml_model::referent_of(model, it))?;
        let last = model.chaining_feature(named).last().copied();
        one(last.or(Some(named)))
    }),
];

fn one(it: Option<ElementId>) -> Option<Value> {
    it.map(Value::Ref)
}

fn list(all: Vec<ElementId>) -> Option<Value> {
    (!all.is_empty()).then_some(Value::RefList(all))
}

fn owned_by_kind(model: &Model, owner: ElementId, kind: K) -> Option<ElementId> {
    let mut owned = model.owned(owner).iter().copied();
    owned.find(|&it| model.kind(it) == kind)
}

/// What the relationships of one kind that `owner` owns name.
fn references(model: &Model, owner: ElementId, kind: K, property: &str) -> Vec<ElementId> {
    model
        .owned(owner)
        .iter()
        .filter(|&&it| model.kind(it) == kind)
        .filter_map(|&it| model.maybe(it, property).and_then(Value::as_id))
        .collect()
}

/// The feature a usage or an end refers to, by its reference subsetting.
fn referenced(model: &Model, usage: ElementId) -> Option<ElementId> {
    let named = references(model, usage, K::ReferenceSubsetting, "referencedFeature");
    named.first().copied()
}

fn transition_feature(
    model: &Model,
    transition: ElementId,
    features: &HashMap<ElementId, String>,
    kind: &str,
) -> Option<Value> {
    let owned = model.owned(transition).iter().copied();
    list(
        owned
            .filter(|it| features.get(it).is_some_and(|it| it == kind))
            .collect(),
    )
}
