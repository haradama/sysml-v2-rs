//! The relationships the notation leaves for the reader to infer, put into
//! the model.
//!
//! `connect a to b;` writes two ends and no redefinition, but the standard
//! says each end redefines the one its association declares, and a
//! constraint about `endFeature` is asked of a model that holds them. The
//! same goes for what an end participates in, the cross subsetting between
//! two ends, and the `result` a calculation returns without saying so.
//!
//! Nothing here reads a name that was written: each is a consequence of
//! what the model already says, materialised so that the constraints, the
//! interchange format and the diagram read it off rather than infer it
//! again.

use std::collections::{HashMap, HashSet};

use sysml_model::{ElementId, ElementKind, Role, Value};

use crate::syntax::*;
use crate::{implied_bases, reaches, Workspace, BINARY, OWNING_ENDS};

/// What features a feature: a type there is, the feature of its owner
/// that redefines `snapshots` -- stood up where it is named -- or a
/// chain stood up the same way.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Featuring {
    By(ElementId),
    BySnapshotsOf(ElementId),
    ByChain(Vec<ElementId>),
}

/// What an end of an implied binding refers to: a feature, or a chain
/// through several that the end's reference owns.
enum Bound {
    To(ElementId),
    Through(Vec<ElementId>),
}

/// How an implied specialization is held: as a specialization of what
/// it names, or as a redefinition standing in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Specialized,
    Redefined,
}

impl Workspace {
    /// The redefinition an end declared beside a supertype's implies.
    ///
    /// "If a Feature has isEnd = true and an owningType that is not empty,
    /// then, for each direct supertype of its owningType, it must redefine the
    /// endFeature at the same position, if any." Almost nothing writes it:
    /// `connect a to b` names no end at all. Read without it every such
    /// connector has four ends -- the two written and the two inherited -- and
    /// "a connector specializing a binary one is binary" is true of none of
    /// the corpus's connectors.
    pub(crate) fn imply_end_redefinitions(&mut self, ids: &[ElementId]) {
        for &elem in ids {
            let mine = self.own_ends(elem);
            if mine.is_empty() {
                continue;
            }
            let above: Vec<Vec<ElementId>> = self
                .supertypes_of(elem)
                .into_iter()
                .map(|up| self.ends_of(up))
                .collect();
            for (at, &end) in mine.iter().enumerate() {
                for other in above.iter().filter_map(|ends| ends.get(at).copied()) {
                    // What it already redefines it does not redefine
                    // again -- and only a redefinition counts, since
                    // only a redefinition stands in the place of what
                    // it names. `end feature transferSource references
                    // source` subsets the end it refers to and leaves
                    // it inherited beside itself.
                    if other == end || self.redefines(end, other) {
                        continue;
                    }
                    let redefinition = self.reified(
                        end,
                        ElementKind::Redefinition,
                        &[
                            ("redefiningFeature", Value::Ref(end)),
                            ("redefinedFeature", Value::Ref(other)),
                        ],
                    );
                    self.model.set(redefinition, "isImplied", Value::Bool(true));
                    self.model.set(end, "isImpliedIncluded", Value::Bool(true));
                    self.supertypes.clear();
                }
            }
        }
    }
    /// The redefinitions a transition's trigger, guard and effect imply.
    ///
    /// `checkTransitionUsageTransitionFeatureSpecialization`: "the
    /// triggerAction, guardExpression, and effectAction of a TransitionUsage
    /// ... specialize, respectively, the accepter, guard, and effect features
    /// of TransitionAction", and the specification's own expansion of a
    /// transition writes each as a redefinition (SysML 8.4.14.3: `step efct
    /// redefines Actions::TransitionAction::effect`). The notation writes
    /// none of them: `do notify` and `do action beep` say what the
    /// transition does and not what that stands in the place of. Without
    /// it, what subsets the transition -- the chain `l.life.remind` handed
    /// to a calculation -- inherits the transition's own `effect` and the
    /// library's beside it, and is reported as having two.
    pub(crate) fn imply_transition_feature_redefinitions(&mut self, ids: &[ElementId]) {
        const FEATURES: [(&str, &str); 3] = [
            ("triggerAction", "Actions::TransitionAction::accepter"),
            ("guardExpression", "Actions::TransitionAction::guard"),
            ("effectAction", "Actions::TransitionAction::effect"),
        ];
        for &elem in ids {
            if self.model.kind(elem) != ElementKind::TransitionUsage {
                continue;
            }
            for (property, path) in FEATURES {
                let Some(Value::RefList(features)) = self.model.maybe(elem, property).cloned()
                else {
                    continue;
                };
                let Some(library) = self.library_type(elem, path) else {
                    continue;
                };
                for feature in features {
                    // what it already says it redefines, it redefines
                    if feature == library || self.redefines(feature, library) {
                        continue;
                    }
                    let redefinition = self.reified(
                        feature,
                        ElementKind::Redefinition,
                        &[
                            ("redefiningFeature", Value::Ref(feature)),
                            ("redefinedFeature", Value::Ref(library)),
                        ],
                    );
                    self.model.set(redefinition, "isImplied", Value::Bool(true));
                    self.model
                        .set(feature, "isImpliedIncluded", Value::Bool(true));
                    self.supertypes.clear();
                }
            }
        }
    }
    /// The library types an element specializes without saying so.
    ///
    /// What it specializes is not read off its metaclass alone: a
    /// connector or an association that relates more than two things is
    /// not a binary one, whatever keyword declared it.
    pub(crate) fn implied_bases_of(&mut self, elem: ElementId) -> Vec<&'static str> {
        let mut implied = implied_bases(self.model.kind(elem));
        // "composite TransitionUsage whose owningType is a StateDefinition
        // or StateUsage": what an action writes -- `first d if c then a;`
        // -- is a `DecisionTransitionAction`, and no state's
        let in_a_state = self.model.owner(elem).is_some_and(|it| {
            let owner = self.model.kind(it);
            owner.is_a(ElementKind::StateDefinition) || owner.is_a(ElementKind::StateUsage)
        });
        if in_a_state && self.model.kind(elem) == ElementKind::TransitionUsage {
            implied.insert(0, "States::StateTransitionAction");
        }
        // "numEnds != 2 ? base : binary" -- what a connector or an
        // association specializes without saying so is the binary
        // library type where it relates exactly two things and the
        // general one otherwise, counted over the ends it owns. A usage
        // that declares none of its own -- `interface i :
        // WheelHubInterface;` -- reaches whichever of the two its type
        // reached.
        let ends = self.own_ends(elem).len();
        if ends != 2 {
            implied.retain(|path| !BINARY.contains(path));
        }
        if ends == 0 {
            implied.retain(|path| !OWNING_ENDS.contains(path));
        }
        implied
    }
    /// Whether a feature redefines another, directly or through what it
    /// redefines in turn.
    fn redefines(&self, feature: ElementId, other: ElementId) -> bool {
        let mut queue = vec![feature];
        let mut seen = Vec::new();
        while let Some(at) = queue.pop() {
            if at == other {
                return true;
            }
            if seen.contains(&at) {
                continue;
            }
            seen.push(at);
            queue.extend(self.model.owned(at).iter().filter_map(|&owned| {
                match self.model.maybe(owned, "redefinedFeature") {
                    Some(Value::Ref(target)) => Some(*target),
                    _ => None,
                }
            }));
        }
        false
    }
    /// The end features a type declares itself, in the order it wrote
    /// them -- `ownedEndFeature`.
    pub(crate) fn own_ends(&self, elem: ElementId) -> Vec<ElementId> {
        self.model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&it| self.model.flag(it, "isEnd"))
            .collect()
    }
    /// The end features a type has, its own or the ones it inherits.
    ///
    /// A type that declares no ends of its own stands for the ends of
    /// what it specializes -- `Connections::Connection` is reached
    /// through `BinaryConnection`, which is where the two ends are --
    /// so a position has to be looked for past a silent supertype
    /// rather than given up on there.
    pub(crate) fn ends_of(&mut self, elem: ElementId) -> Vec<ElementId> {
        let mut queue = vec![elem];
        let mut seen = Vec::new();
        let mut at = 0;
        while at < queue.len() {
            let up = queue[at];
            at += 1;
            if seen.contains(&up) {
                continue;
            }
            seen.push(up);
            let mine = self.own_ends(up);
            if !mine.is_empty() {
                return mine;
            }
            queue.extend(self.supertypes_of(up));
        }
        Vec::new()
    }
    /// Every end of an association or a connector subsets
    /// `Links::Link::participant`.
    ///
    /// "If a Feature has isEnd = true and an owningType that is an Association
    /// or a Connector, then it must directly or indirectly specialize
    /// `Links::Link::participant`", and the semantics section writes an N-ary
    /// association out with one `end feature eN[1..1] subsets
    /// Links::Link::participant;` per end.
    ///
    /// The first two ends reach it through the `source` and `target` they
    /// redefine. A third redefines nothing, because nothing above it has a
    /// third, and without this it has no supertype and so no type:
    /// `ConnectionTest.sysml`'s three-ended `abstract connection def C` was
    /// the one model in the corpus `validateAssociationEndTypes` reported, and
    /// it is sound.
    pub(crate) fn imply_end_participation(&mut self, ids: &[ElementId]) {
        let Some(participant) = self.named_globally("Links::Link::participant") else {
            return;
        };
        for &elem in ids {
            let kind = self.model.kind(elem);
            if !kind.is_a(ElementKind::Association) && !kind.is_a(ElementKind::Connector) {
                continue;
            }
            for end in self.own_ends(elem) {
                if end == participant || self.reaches(end, participant) {
                    continue;
                }
                let subsetting = self.reified(
                    end,
                    ElementKind::Subsetting,
                    &[
                        ("subsettingFeature", Value::Ref(end)),
                        ("subsettedFeature", Value::Ref(participant)),
                    ],
                );
                self.model.set(subsetting, "isImplied", Value::Bool(true));
                self.model.set(end, "isImpliedIncluded", Value::Bool(true));
                self.supertypes.clear();
            }
        }
    }
    /// What a variant specializes: the variation it is a variant of.
    ///
    /// `checkUsageVariationDefinitionSpecialization` -- a variant of a
    /// variation definition is typed by it -- and
    /// `checkUsageVariationUsageSpecialization` -- a variant of a variation
    /// usage subsets it. `enum def ColorKind :> Color { enum red { :>> val =
    /// 0; } }` writes neither, and without them `red` is no `Color` and has no
    /// `val` to redefine.
    pub(crate) fn imply_variant_specializations(&mut self, ids: &[ElementId]) {
        let variants: Vec<(ElementId, ElementId)> = ids
            .iter()
            .filter(|&&it| self.model.member_role(it) == Some(sysml_model::Role::Variant))
            .filter_map(|&it| Some((it, self.model.owner(it)?)))
            .collect();
        for (elem, variation) in variants {
            let (kind, ends) = match self.model.kind(variation) {
                it if it.is_a(ElementKind::Definition) => {
                    (ElementKind::FeatureTyping, ("typedFeature", "type"))
                }
                it if it.is_a(ElementKind::Usage) => (
                    ElementKind::Subsetting,
                    ("subsettingFeature", "subsettedFeature"),
                ),
                _ => continue,
            };
            if reaches(&self.model, elem, variation) {
                continue;
            }
            let implied = self.reified(
                elem,
                kind,
                &[(ends.0, Value::Ref(elem)), (ends.1, Value::Ref(variation))],
            );
            self.model.set(implied, "isImplied", Value::Bool(true));
            self.model.set(elem, "isImpliedIncluded", Value::Bool(true));
            self.supertypes.clear();
        }
    }
    /// What a required or assumed constraint subsets.
    ///
    /// `checkConstraintUsageRequirementConstraintSpecialization` -- a
    /// constraint a requirement requires specializes
    /// `RequirementCheck::constraints`, one it assumes
    /// `RequirementCheck::assumptions`. `require viewpointSatisfactions { ... }`
    /// subsets the feature it names and nothing that makes it a
    /// subperformance of the requirement.
    pub(crate) fn imply_requirement_constraints(&mut self, ids: &[ElementId]) {
        for &elem in ids {
            let constrains = self.model.kind(elem).is_a(ElementKind::ConstraintUsage);
            let base = match self.model.member_role(elem).filter(|_| constrains) {
                Some(sysml_model::Role::Require) => "Requirements::RequirementCheck::constraints",
                Some(sysml_model::Role::Assume) => "Requirements::RequirementCheck::assumptions",
                _ => continue,
            };
            let Some(base) = self.named_globally(base) else {
                continue;
            };
            if elem == base || self.reaches(elem, base) {
                continue;
            }
            let subsetting = self.reified(
                elem,
                ElementKind::Subsetting,
                &[
                    ("subsettingFeature", Value::Ref(elem)),
                    ("subsettedFeature", Value::Ref(base)),
                ],
            );
            self.model.set(subsetting, "isImplied", Value::Bool(true));
            self.model.set(elem, "isImpliedIncluded", Value::Bool(true));
            self.supertypes.clear();
        }
    }
    /// The subsetting an owned cross feature implies.
    ///
    /// "If this Feature is the ownedCrossFeature of an end Feature, then, for
    /// any end Feature that is redefined by the owning end Feature of this
    /// Feature, this Feature must subset the crossFeature of the redefined end
    /// Feature, if this exists." The association declares the cross feature and
    /// the redefinition and leaves what holds between them to the tool.
    pub(crate) fn imply_cross_subsettings(&mut self, ids: &[ElementId]) {
        for &elem in ids {
            let Some(mine) = self.owned_cross_feature(elem) else {
                continue;
            };
            let redefined: Vec<ElementId> = self
                .model
                .owned(elem)
                .iter()
                .filter_map(|&it| match self.model.maybe(it, "redefinedFeature") {
                    Some(Value::Ref(target)) => Some(*target),
                    _ => None,
                })
                .collect();
            for up in redefined {
                let Some(theirs) = self.cross_feature(up) else {
                    continue;
                };
                if theirs == mine || reaches(&self.model, mine, theirs) {
                    continue;
                }
                let subsetting = self.reified(
                    mine,
                    ElementKind::Subsetting,
                    &[
                        ("subsettingFeature", Value::Ref(mine)),
                        ("subsettedFeature", Value::Ref(theirs)),
                    ],
                );
                self.model.set(subsetting, "isImplied", Value::Bool(true));
                self.model.set(mine, "isImpliedIncluded", Value::Bool(true));
                // what a feature specializes was worked out and
                // remembered while this pass was still deciding
                self.supertypes.clear();
            }
        }
    }
    /// The cross feature an end owns, where it wrote one.
    ///
    /// `ownedCrossFeature()` is "the first ownedMember of the Feature that is
    /// a Feature, but not a Multiplicity or a MetadataFeature, and whose
    /// owningMembership is not a FeatureMembership". The notation writes it
    /// two ways, and both are read here: `member feature inCart;` inside the
    /// end, and `end inCart[0..1] feature cart : ShoppingCart;` in front.
    pub(crate) fn owned_cross_feature(&self, elem: ElementId) -> Option<ElementId> {
        if !self.model.flag(elem, "isEnd") {
            return None;
        }
        self.model.owned(elem).iter().copied().find(|&it| {
            self.model.kind(it).is_a(ElementKind::Feature)
                && !self.model.kind(it).is_a(ElementKind::Multiplicity)
                && !self.model.kind(it).is_a(ElementKind::MetadataUsage)
                && self.source.get(&it).is_some_and(written_as_member)
        })
    }
    /// The cross feature of an end: the one it owns, or the second step
    /// of the chain its cross subsetting names.
    fn cross_feature(&self, elem: ElementId) -> Option<ElementId> {
        if let Some(owned) = self.owned_cross_feature(elem) {
            return Some(owned);
        }
        let crossed = self
            .model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| self.model.kind(it).is_a(ElementKind::CrossSubsetting))
            .and_then(|it| self.model.crossed_feature(it))?;
        // `crosses a.b` names the chain; a single name names no chain
        // at all, and the standard gives a cross feature nothing to be
        // the second step of
        self.model.chaining_feature(crossed).get(1).copied()
    }
    /// Reify the specializations the standard implies, as the relationship
    /// elements it stores.
    ///
    /// Every definition and usage specializes something in the semantic
    /// libraries without saying so, and which is the standard's to say,
    /// one `check...Specialization` constraint at a time: a `part def`
    /// subclassifies `Parts::Part`, a `part` subsets `Parts::parts`, and a
    /// part written inside an item subsets `Items::Item::subparts` as
    /// well. This pass writes each one the model does not already reach as
    /// an owned relationship with `isImplied` set, the way the standard
    /// interchanges them, and marks what has one `isImpliedIncluded`.
    ///
    /// Resolution reasons with fewer of them -- a usage reaches the base
    /// classifier of its kind and inherits the same members by a shorter
    /// road -- so what this writes is what a document says, and not what
    /// a name is looked up through.
    ///
    /// Then what the standard implies that is no specialization: the
    /// `TypeFeaturing` of every feature a type owns
    /// (`checkFeatureFeatureMembershipTypeFeaturing` and its kin), the
    /// `BindingConnector` between a feature and its value, a reference
    /// and what it refers to, a function's result and its result
    /// expression's, and the crossing of an end that writes a count in
    /// front of itself. These are elements as well as relationships --
    /// a binding has ends, and a variable feature is featured by a
    /// feature stood up for the purpose -- so a document of a model with
    /// them is several times the size of one without.
    ///
    /// Call after [`resolve_all`](Workspace::resolve_all); bases that do not
    /// resolve are skipped, and running it again adds nothing. Returns how
    /// many elements were written.
    pub fn materialize_implied(&mut self) -> usize {
        // The results first: what a result redefines is part of what it
        // already reaches, and asked before it is written a result typed
        // by a data type was made one of the `dataValues` beside the
        // result it redefines, which is one already.
        let ids: Vec<ElementId> = self.model.ids().collect();
        for &elem in &ids {
            self.imply_default_multiplicity(elem);
        }
        let mut written = self.imply_return_redefinitions();
        let mut settled = HashSet::new();
        for &elem in &ids {
            written += self.imply(elem, &mut settled);
        }
        // What an element specializes is more than it was, and an end
        // redefines the end at its position in *each* of them --
        // `checkFeatureEndRedefinition`. `first a then b;` is now one of
        // the `happensBeforeLinks`, which declares two ends of its own:
        // left beside them, the succession had four.
        // And a result the result of each: `new T()` is now one of the
        // `constructorEvaluations`, which has a result of its own.
        self.supertypes.clear();
        let before = self.model.len();
        self.imply_end_redefinitions(&ids);
        written += (self.model.len() - before) + self.imply_return_redefinitions();
        // What features each feature, and then what a value and a
        // reference bind: a binding is featured where the feature it
        // binds is, so the featurings are settled first.
        let before = self.model.len();
        for &elem in &ids {
            self.imply_individual_multiplicity(elem);
            self.imply_crossing(elem);
            self.imply_control_succession(elem);
            self.imply_assignment_target(elem);
            self.imply_source_target(elem);
        }
        // An end redefines more ends than it did before this pass, and
        // every end with a cross feature of its own now crosses to it:
        // that cross feature subsets the cross feature of each end
        // redefined -- `checkFeatureOwnedCrossFeatureRedefinition
        // Specialization`, "ownedSubsetting.subsettedFeature->includesAll(
        // owner.oclAsType(Feature).ownedRedefinition.redefinedFeature->
        // select(crossFeature <> null).crossFeature)".
        for &elem in &ids {
            self.imply_crossed_subsettings(elem);
        }
        let ids: Vec<ElementId> = self.model.ids().collect();
        let mut featured = HashMap::new();
        for &elem in &ids {
            self.featured(elem, &mut featured);
        }
        for &elem in &ids {
            self.imply_value_binding(elem, &mut featured);
            self.imply_reference_binding(elem, &mut featured);
            self.imply_result_binding(elem);
            self.imply_instance_binding(elem);
            self.imply_transition_bindings(elem, &mut featured);
        }
        written + (self.model.len() - before)
    }
    /// `checkOccurrenceDefinitionMultiplicitySpecialization` --
    /// "isIndividual implies multiplicity <> null and
    /// multiplicity.specializesFromLibrary('Base::zeroOrOne')".
    ///
    /// The notation writes the multiplicity with the keyword:
    /// `OccurrenceDefinitionPrefix = BasicDefinitionPrefix? ( isIndividual
    /// ?= 'individual' ownedRelationship += EmptyMultiplicityMember )?`,
    /// an empty `Multiplicity` that says nothing until it is made one of
    /// `zeroOrOne`. Where the model holds none it is stood up here, with
    /// the subsetting that is the point of it.
    /// SysML 7.6.3: "a tighter default of [1..1] is implicitly declared"
    /// for an attribute, item or port usage -- a part, but no connection
    /// -- that a definition or usage owns and that has no explicit owned
    /// subsetting or redefinition; and 7.13.2: an end feature with no
    /// multiplicity has a default of 1..1 "regardless of the usual
    /// conditions". Declared, as the reference implementation's library
    /// files have it, by an empty `Multiplicity` the usage owns after
    /// everything written, which the implied pass makes `Base::exactlyOne`.
    ///
    /// Neither a variant (an `enum` value) nor a metadata usage is given
    /// one, and a redefinition of what a package owns rather than a type
    /// (`attribute angle :>> angularMeasure;`) counts for nothing here,
    /// as the reference implementation's library files have it too.
    fn imply_default_multiplicity(&mut self, elem: ElementId) {
        use ElementKind::*;
        let kind = self.model.kind(elem);
        if !kind.is_a(Usage)
            || sysml_syntax::Dialect::from_path(self.file_name(self.file_of(elem)))
                != sysml_syntax::Dialect::SysML
        {
            return;
        }
        let owned = self.model.owned(elem).to_vec();
        if owned
            .iter()
            .any(|&it| self.model.kind(it).is_a(Multiplicity))
        {
            return;
        }
        let end = self.model.flag(elem, "isEnd");
        let counted = end || {
            let one = (kind.is_a(AttributeUsage) || kind.is_a(ItemUsage) || kind.is_a(PortUsage))
                && !kind.is_a(ConnectionUsage)
                && !kind.is_a(MetadataUsage)
                && self.model.member_role(elem) != Some(Role::Variant);
            let held = self.model.owner(elem).is_some_and(|it| {
                self.model.kind(it).is_a(Definition) || self.model.kind(it).is_a(Usage)
            });
            let explicit = owned.iter().any(|&it| {
                self.model.kind(it).is_a(Subsetting)
                    && !self.model.flag(it, "isImplied")
                    && ["redefinedFeature", "referencedFeature", "subsettedFeature"]
                        .iter()
                        .find_map(|name| self.model.maybe(it, name)?.as_id())
                        .and_then(|it| self.model.owner(it))
                        .is_none_or(|it| self.model.kind(it).is_a(Type))
            });
            one && held && !explicit
        };
        if !counted {
            return;
        }
        let Some(exactly_one) = self.library_type(elem, "Base::exactlyOne") else {
            return;
        };
        let one = self.model.create(Multiplicity);
        self.model.add_owned(elem, one);
        self.model.set(elem, "multiplicity", Value::Ref(one));
        self.implied_relationship(
            one,
            Subsetting,
            ("subsettingFeature", "subsettedFeature"),
            exactly_one,
        );
        // after what was written, before what is implied
        let written = owned
            .iter()
            .rposition(|&it| !self.model.flag(it, "isImplied"))
            .map_or(0, |at| at + 1);
        let mut order = owned[..written].to_vec();
        order.push(one);
        order.extend_from_slice(&owned[written..]);
        self.model.reorder_owned(elem, &order);
    }

    fn imply_individual_multiplicity(&mut self, elem: ElementId) {
        if !self
            .model
            .kind(elem)
            .is_a(ElementKind::OccurrenceDefinition)
            || !self.model.flag(elem, "isIndividual")
        {
            return;
        }
        let Some(zero_or_one) = self.library_type(elem, "Base::zeroOrOne") else {
            return;
        };
        let held = self
            .model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| self.model.kind(it).is_a(ElementKind::Multiplicity));
        let multiplicity = match held {
            Some(it) => it,
            None => {
                let it = self.model.create(ElementKind::Multiplicity);
                self.model.add_owned(elem, it);
                self.model.set(elem, "multiplicity", Value::Ref(it));
                it
            }
        };
        if !reaches(&self.model, multiplicity, zero_or_one) {
            self.implied_relationship(
                multiplicity,
                ElementKind::Subsetting,
                ("subsettingFeature", "subsettedFeature"),
                zero_or_one,
            );
        }
    }
    /// `checkFeatureCrossingSpecialization` -- "ownedCrossFeature() <>
    /// null implies crossFeature = ownedCrossFeature()", where the
    /// `crossFeature` of an end is the second step of the chain its
    /// cross subsetting names (`deriveFeatureCrossFeature`).
    ///
    /// `end [0..1] feature a : A;` owns the feature that counts the `a`s
    /// of each thing at the other end, and what makes it the end's cross
    /// feature is a crossing of that other end through it. Written of a
    /// binary relationship only: with three ends or more the chain runs
    /// through a feature typed by the product of the other ends, which
    /// is not stood up here.
    fn imply_crossing(&mut self, end: ElementId) {
        let Some(cross) = sysml_model::owned_cross_feature(&self.model, end) else {
            return;
        };
        let crosses = self
            .model
            .owned(end)
            .iter()
            .any(|&it| self.model.kind(it).is_a(ElementKind::CrossSubsetting));
        let Some(owner) = self.model.owner(end).filter(|_| !crosses) else {
            return;
        };
        let other = match self.own_ends(owner)[..] {
            [first, second] if first == end => second,
            [first, second] if second == end => first,
            _ => return,
        };
        // `checkFeatureOwnedCrossFeatureSpecialization` -- "owner.oclAs
        // Type(Feature).type->forAll(t | self.specializes(t))" -- of the
        // types the end has, written or not: `connect [1] a to b` types
        // its end through what it refers to, and until that is in the
        // model there is nothing to read them off.
        let mut typed = false;
        for ty in self.types_of(end) {
            if !reaches(&self.model, cross, ty) {
                self.implied_relationship(
                    cross,
                    ElementKind::FeatureTyping,
                    ("typedFeature", "type"),
                    ty,
                );
                typed = true;
            }
        }
        // and what being typed so implies in turn: typed by a class, it
        // is one of the `occurrences`
        if typed {
            self.imply(cross, &mut HashSet::new());
        }
        let crossing = self.model.create(ElementKind::CrossSubsetting);
        self.model.add_owned(end, crossing);
        self.model.set(crossing, "crossingFeature", Value::Ref(end));
        self.model.set(crossing, "isImplied", Value::Bool(true));
        self.model.set(end, "isImpliedIncluded", Value::Bool(true));
        let chain = self.chain_under(crossing, vec![other, cross]);
        self.model
            .set(crossing, "crossedFeature", Value::Ref(chain));
    }
    /// See [`materialize_implied`](Self::materialize_implied): the
    /// subsetting [`imply_cross_subsettings`](Self::imply_cross_subsettings)
    /// writes while names are resolved, of what is only known once the
    /// implied redefinitions and crossings are in the model.
    fn imply_crossed_subsettings(&mut self, end: ElementId) {
        let Some(mine) = sysml_model::owned_cross_feature(&self.model, end) else {
            return;
        };
        let redefined: Vec<ElementId> = self
            .model
            .owned(end)
            .iter()
            .filter_map(|&it| {
                self.model
                    .maybe(it, "redefinedFeature")
                    .and_then(Value::as_id)
            })
            .collect();
        for up in redefined {
            // `deriveFeatureCrossFeature`: the second step of the chain
            // the end's cross subsetting names
            let theirs = self
                .model
                .owned(up)
                .iter()
                .copied()
                .find(|&it| self.model.kind(it).is_a(ElementKind::CrossSubsetting))
                .and_then(|it| self.model.crossed_feature(it))
                .and_then(|crossed| self.model.chaining_feature(crossed).get(1).copied());
            let Some(theirs) = theirs else {
                continue;
            };
            if theirs != mine && !reaches(&self.model, mine, theirs) {
                self.implied_relationship(
                    mine,
                    ElementKind::Subsetting,
                    ("subsettingFeature", "subsettedFeature"),
                    theirs,
                );
            }
        }
    }
    /// `deriveFeatureType`: the types of a feature are those of its
    /// typings and of the features it subsets -- the last step of its
    /// chain among them, and what it crosses not -- "with all redundant
    /// supertypes removed". Read off the model, so what the standard
    /// implies counts once it is written.
    fn types_of(&self, feature: ElementId) -> Vec<ElementId> {
        let model = &self.model;
        let mut queue = vec![feature];
        let mut seen = Vec::new();
        let mut types: Vec<ElementId> = Vec::new();
        while let Some(at) = queue.pop() {
            if seen.contains(&at) {
                continue;
            }
            seen.push(at);
            for ty in model.types_of(at) {
                if !types.contains(&ty) {
                    types.push(ty);
                }
            }
            for &owned in model.owned(at) {
                let kind = model.kind(owned);
                if !kind.is_a(ElementKind::Subsetting) || kind.is_a(ElementKind::CrossSubsetting) {
                    continue;
                }
                let general = ["redefinedFeature", "referencedFeature", "subsettedFeature"]
                    .iter()
                    .find_map(|named| model.maybe(owned, named).and_then(Value::as_id));
                queue.extend(general);
            }
            queue.extend(model.chaining_feature(at).last());
        }
        let redundant = |ty: ElementId| {
            types
                .iter()
                .any(|&other| other != ty && reaches(model, other, ty))
        };
        types.iter().copied().filter(|&ty| !redundant(ty)).collect()
    }
    /// `checkDecisionNodeOutgoingSuccessionSpecialization` and
    /// `checkMergeNodeIncomingSuccessionSpecialization`: a succession
    /// out of a `decide` is one of that decision's `outgoingHBLink`, and
    /// one into a `merge` one of that merge's `incomingHBLink` --
    /// `subsetsChain(self, resolveGlobal('ControlPerformances::
    /// MergePerformance::incomingHBLink'))`.
    ///
    /// The first names `MergePerformance::outgoingHBLink`, which the
    /// library does not declare: `outgoingHBLink` is `Decision
    /// Performance`'s, and `Actions::DecisionAction` says in words that
    /// its outgoing successions "subset the outgoingHBLink feature
    /// inherited from DecisionPerformance". The reference implementation
    /// reads it so, against SYSML21-306.
    fn imply_control_succession(&mut self, succession: ElementId) {
        if !self.model.kind(succession).is_a(ElementKind::Succession) {
            return;
        }
        // what each end refers to: the feature, or the last step of the
        // chain that reaches it
        let related: Vec<ElementId> = self
            .own_ends(succession)
            .into_iter()
            .filter_map(|end| {
                let referenced = self
                    .model
                    .owned(end)
                    .iter()
                    .copied()
                    .find(|&it| self.model.kind(it) == ElementKind::ReferenceSubsetting)
                    .and_then(|it| self.model.referenced_feature(it))?;
                Some(
                    self.model
                        .chaining_feature(referenced)
                        .last()
                        .copied()
                        .unwrap_or(referenced),
                )
            })
            .collect();
        let [source, target] = related[..] else {
            return;
        };
        for (node, of, link) in [
            (
                source,
                ElementKind::DecisionNode,
                "ControlPerformances::DecisionPerformance::outgoingHBLink",
            ),
            (
                target,
                ElementKind::MergeNode,
                "ControlPerformances::MergePerformance::incomingHBLink",
            ),
        ] {
            if !self.model.kind(node).is_a(of) {
                continue;
            }
            let Some(link) = self.library_type(succession, link) else {
                continue;
            };
            let said = self
                .generals(succession)
                .into_iter()
                .any(|general| self.model.chaining_feature(general) == [node, link]);
            if said {
                continue;
            }
            self.imply_subsetting_of_chain(succession, vec![node, link]);
        }
    }
    /// `checkAssignmentActionUsageStartingAtRedefinition`, `...Accessed
    /// FeatureRedefinition` and `...ReferentRedefinition`: the first
    /// parameter of an assignment owns a feature that redefines
    /// `startingAt`, and that one a feature that redefines
    /// `accessedFeature` and the feature assigned to.
    ///
    /// `assign x := 1` is `AssignmentAction` writing `1` to the
    /// `accessedFeature` of its `target`, and which feature that is is
    /// said by redefining it. The notation writes the two features
    /// empty -- `TargetParameter : ReferenceUsage = ownedRelationship +=
    /// TargetFeatureMember`, `TargetFeature : ReferenceUsage =
    /// ownedRelationship += TargetAccessedFeatureMember` -- and where the
    /// model holds none they are stood up here, since without them
    /// there is nothing to do the redefining. The constraints name
    /// `AssignmentAction::target::startingAt`; `target` redefines
    /// `FeatureAccessPerformance::onOccurrence`, which is where the
    /// library declares it.
    fn imply_assignment_target(&mut self, action: ElementId) {
        if !self
            .model
            .kind(action)
            .is_a(ElementKind::AssignmentActionUsage)
        {
            return;
        }
        let model = &self.model;
        let a_feature = |it: ElementId| {
            model.kind(it).is_a(ElementKind::Feature)
                && !model.kind(it).is_a(ElementKind::Multiplicity)
                && !model.kind(it).is_a(ElementKind::Connector)
        };
        let target = model
            .owned(action)
            .iter()
            .copied()
            .find(|&it| a_feature(it) && model.maybe(it, "direction").is_some());
        let referent = model.owned(action).iter().find_map(|&it| {
            match (model.kind(it), model.maybe(it, "memberElement")) {
                (ElementKind::Membership, Some(Value::Ref(to))) => Some(*to),
                _ => None,
            }
        });
        let Some(target) = target else {
            return;
        };
        let held = |of: ElementId| model.owned(of).iter().copied().find(|&it| a_feature(it));
        let starting = held(target);
        let accessed = starting.and_then(held);
        let stand = |ws: &mut Self, under: ElementId, held: Option<ElementId>| match held {
            Some(it) => it,
            None => {
                let it = ws.model.create(ElementKind::ReferenceUsage);
                ws.model.add_owned(under, it);
                it
            }
        };
        let starting = stand(self, target, starting);
        let accessed = stand(self, starting, accessed);
        const ON: &str = "FeatureReferencingPerformances::FeatureAccessPerformance::onOccurrence";
        let redefined = [
            (
                starting,
                self.library_type(action, &format!("{ON}::startingAt")),
            ),
            (
                accessed,
                self.library_type(action, &format!("{ON}::startingAt::accessedFeature")),
            ),
            (accessed, referent),
        ];
        for (feature, redefined) in redefined {
            let Some(redefined) = redefined else {
                continue;
            };
            if !self.redefines(feature, redefined) {
                self.implied_relationship(
                    feature,
                    ElementKind::Redefinition,
                    ("redefiningFeature", "redefinedFeature"),
                    redefined,
                );
            }
        }
    }
    /// `checkFeatureChainExpressionTargetRedefinition`, `...SourceTarget
    /// Redefinition` and `...ResultSpecialization`: the first parameter of
    /// `s.a` owns a feature that redefines `ControlFunctions::'.'::source::
    /// target` and the `a` chained to, and what the expression comes to
    /// subsets the chain from the one to the other. Subsetting `a` alone,
    /// it was the `a` of anything and not of `s`.
    fn imply_source_target(&mut self, elem: ElementId) {
        if self.model.kind(elem) != ElementKind::FeatureChainExpression {
            return;
        }
        let model = &self.model;
        let handed = model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| model.maybe(it, "direction") == Some(&Value::EnumLit("in")));
        let target = model.owned(elem).iter().copied().find_map(|it| {
            match (model.kind(it), model.maybe(it, "memberElement")) {
                (ElementKind::Membership, Some(Value::Ref(to))) => Some(*to),
                (ElementKind::Feature, _) if model.owning_member(it) => Some(it),
                _ => None,
            }
        });
        // Only an end redefines an end -- `validateRedefinitionEnd
        // Conformance` -- which the feature of a parameter is not.
        let target = target.filter(|&it| !self.model.flag(it, "isEnd"));
        let (Some(source), Some(target), Some(result)) =
            (handed, target, self.result_parameter(elem))
        else {
            return;
        };
        let Some(library) = self.library_type(elem, "ControlFunctions::.::source::target") else {
            return;
        };
        let model = &self.model;
        let held = model.owned(source).iter().copied().find(|&it| {
            model.kind(it).is_a(ElementKind::Feature)
                && sysml_model::membership_kind(model, it).is_a(ElementKind::FeatureMembership)
        });
        let reached = held.unwrap_or_else(|| {
            let it = self.model.create(ElementKind::Feature);
            self.model.add_owned(source, it);
            it
        });
        for redefined in [library, target] {
            if !self.redefines(reached, redefined) {
                self.implied_relationship(
                    reached,
                    ElementKind::Redefinition,
                    ("redefiningFeature", "redefinedFeature"),
                    redefined,
                );
            }
        }
        // what resolution wrote to look names up through
        let alone = self.model.owned(result).iter().copied().find(|&it| {
            self.model.kind(it) == ElementKind::Subsetting
                && self.model.flag(it, "isImplied")
                && self.model.maybe(it, "subsettedFeature") == Some(&Value::Ref(target))
        });
        let Some(subsetting) = alone else {
            return;
        };
        let chain = self.chain_under(subsetting, vec![source, reached]);
        self.model
            .set(subsetting, "subsettedFeature", Value::Ref(chain));
    }
    /// Write one implied relationship from `elem` to `to`, and say of
    /// `elem` that it holds one.
    fn implied_relationship(
        &mut self,
        elem: ElementId,
        kind: ElementKind,
        (from, target): (&str, &str),
        to: ElementId,
    ) -> ElementId {
        let relationship = self.model.create(kind);
        self.model.add_owned(elem, relationship);
        self.model.set(relationship, from, Value::Ref(elem));
        self.model.set(relationship, target, Value::Ref(to));
        self.model.set(relationship, "isImplied", Value::Bool(true));
        self.model.set(elem, "isImpliedIncluded", Value::Bool(true));
        relationship
    }
    /// The types that feature `elem`, with the `TypeFeaturing` the
    /// standard implies written where the model holds none.
    ///
    /// `checkFeatureFeatureMembershipTypeFeaturing` -- "owningFeature
    /// Membership <> null implies featuringTypes->exists(t |
    /// isFeaturingType(t))", where `Feature::isFeaturingType` is the
    /// owning type of a feature that is not variable and, of one that
    /// is, a feature of that type that redefines `Occurrences::
    /// Occurrence::snapshots`: what varies over time is a feature of
    /// each snapshot of its owner and not of the owner. The reference
    /// implementation stands that feature up under the featuring that
    /// names it and calls it after the owner, `Vehicle_snapshots`, which
    /// is done here too.
    ///
    /// What a feature owns that is no feature of it is featured where
    /// the feature is: its multiplicity (`checkMultiplicityTypeFeaturing`),
    /// the bounds of that (`checkMultiplicityRangeExpressionTypeFeaturing`),
    /// its value (`checkExpressionTypeFeaturing`), and a variant of it
    /// (`checkUsageVariationUsageTypeFeaturing`).
    fn featured(
        &mut self,
        elem: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) -> Vec<ElementId> {
        if let Some(known) = done.get(&elem) {
            return known.clone();
        }
        // a feature featured by what it owns comes back round to itself
        done.insert(elem, Vec::new());
        if !self.model.kind(elem).is_a(ElementKind::Feature) {
            return Vec::new();
        }
        let featurings: Vec<ElementId> = self
            .model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&it| self.model.kind(it).is_a(ElementKind::TypeFeaturing))
            .collect();
        let mut types: Vec<ElementId> = featurings
            .iter()
            .flat_map(|&it| self.model.featuring_type(it).to_vec())
            .collect();
        // written once: a second pass finds the first one's
        if !featurings
            .iter()
            .any(|&it| self.model.flag(it, "isImplied"))
        {
            let implied = self.implied_featuring(elem, done).unwrap_or_default();
            for featuring in implied {
                if matches!(featuring, Featuring::By(by) if types.contains(&by)) {
                    continue;
                }
                types.push(self.featured_by(elem, featuring));
            }
        }
        // "The featuringTypes of a Feature with chainingFeatures also
        // include those of the first of them": a chain is found where
        // its first step is.
        if let Some(&first) = self.model.chaining_feature(elem).first() {
            for by in self.featured(first, done) {
                if !types.contains(&by) {
                    types.push(by);
                }
            }
        }
        done.insert(elem, types.clone());
        types
    }
    /// What the standard implies features `elem`; see [`featured`](Self::featured).
    fn implied_featuring(
        &mut self,
        elem: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) -> Option<Vec<Featuring>> {
        let model = &self.model;
        let owner = model.owner(elem)?;
        let kind = model.kind(elem);
        if model.kind(owner).is_a(ElementKind::Type)
            && sysml_model::membership_kind(model, elem).is_a(ElementKind::FeatureMembership)
        {
            // of a usage the flag is derived, and no keyword says it:
            // "isVariable redefined by mayTimeVary"
            let variable = model.flag(elem, "isVariable")
                || kind.is_a(ElementKind::Usage) && self.time_varies(elem);
            if !variable {
                return Some(vec![Featuring::By(owner)]);
            }
            // `Occurrence`'s own variable features are features of its
            // own `snapshots`
            let snapshots = self.library_type(elem, "Occurrences::Occurrence::snapshots")?;
            return Some(match self.model.owner(snapshots) == Some(owner) {
                true => vec![Featuring::By(snapshots)],
                false => vec![Featuring::BySnapshotsOf(owner)],
            });
        }
        // `checkFeatureOwnedCrossFeatureTypeFeaturing` -- "let otherEnds
        // = owner.owningType.endFeature->excluding(self) in if
        // (otherEnds->size() = 1) then featuringType = otherEnds->
        // first().type": the `[0..1]` before an end counts, for each
        // thing at the other end, how many of this one go with it, so
        // it is a feature of what the other end is typed by. With more
        // ends than two it is featured by their product, which is not
        // stood up here.
        if sysml_model::owned_cross_feature(model, owner) == Some(elem) {
            let relationship = model.owner(owner)?;
            return match self.own_ends(relationship)[..] {
                [first, second] if first == owner || second == owner => {
                    let other = if first == owner { second } else { first };
                    let types = self.types_of(other).into_iter();
                    Some(types.map(Featuring::By).collect())
                }
                _ => None,
            };
        }
        // a value is held by the `FeatureValue` its feature owns
        let valued = model.kind(owner) == ElementKind::FeatureValue;
        let holder = match valued {
            true => model.owner(owner),
            false => Some(owner),
        };
        let holder = holder.filter(|&it| model.kind(it).is_a(ElementKind::Feature))?;
        let a_bound = model.kind(holder).is_a(ElementKind::MultiplicityRange)
            && kind.is_a(ElementKind::Expression);
        let a_variant = model.member_role(elem) == Some(Role::Variant);
        if kind.is_a(ElementKind::Multiplicity)
            || (valued && kind.is_a(ElementKind::Expression))
            || a_bound
            || a_variant
        {
            // The reference implementation features the count of a
            // cross feature where the *end* is (`Links::SelfLink::
            // sameThing::self2` in its library). `validateFeature
            // MultiplicityDomain` -- "the featuringTypes of the
            // multiplicity must be the same as those of the Feature
            // itself" -- says otherwise, and is what is kept.
            let types = self.featured(holder, done).into_iter();
            return Some(types.map(Featuring::By).collect());
        }
        None
    }
    /// The feature of `owner` that redefines `Occurrences::Occurrence::
    /// snapshots`, stood up under the featuring that names it.
    fn snapshots_of(&mut self, featuring: ElementId, owner: ElementId) -> ElementId {
        // "the qualified name of the owning type, less its first
        // segment, with `_` for `::`" -- and nothing where it has none
        let mut segments = Vec::new();
        let mut at = Some(owner);
        while let Some(it) = at.filter(|&it| it != self.root) {
            segments.push(self.model.name(it).map(str::to_string));
            at = self.model.owner(it);
        }
        segments.reverse();
        let named: Option<Vec<String>> = segments.into_iter().collect();
        let stem = named.map_or(String::new(), |names| {
            names
                .iter()
                .skip(1.min(names.len().saturating_sub(1)))
                .map(|it| sysml_syntax::quote(it))
                .collect::<Vec<String>>()
                .join("_")
        });
        let feature = self.model.create(ElementKind::Feature);
        self.model.add_owned(featuring, feature);
        self.model.set(
            feature,
            "declaredName",
            Value::String(format!("{stem}_snapshots")),
        );
        if let Some(snapshots) = self.library_type(owner, "Occurrences::Occurrence::snapshots") {
            let redefinition = self.model.create(ElementKind::Redefinition);
            self.model.add_owned(feature, redefinition);
            self.model
                .set(redefinition, "redefiningFeature", Value::Ref(feature));
            self.model
                .set(redefinition, "redefinedFeature", Value::Ref(snapshots));
        }
        let by = self.model.create(ElementKind::TypeFeaturing);
        self.model.add_owned(feature, by);
        self.model.set(by, "featureOfType", Value::Ref(feature));
        self.model.set(by, "featuringType", Value::Ref(owner));
        feature
    }
    /// A feature that is a chain through `steps`, owned by `holder` --
    /// and one of the `things`, as every feature that says nothing else
    /// is, but for the chain a crossing or a subsetting names (see
    /// [`imply`](Self::imply)).
    fn chain_under(&mut self, holder: ElementId, steps: Vec<ElementId>) -> ElementId {
        let chain = self.model.create(ElementKind::Feature);
        self.model.add_owned(holder, chain);
        if !self.names_a_chain(holder) {
            if let Some(things) = self.library_type(holder, "Base::things") {
                self.implied_relationship(
                    chain,
                    ElementKind::Subsetting,
                    ("subsettingFeature", "subsettedFeature"),
                    things,
                );
            }
        }
        self.model
            .set(chain, "chainingFeature", Value::RefList(steps.clone()));
        for step in steps {
            let chaining = self.model.create(ElementKind::FeatureChaining);
            self.model.add_owned(chain, chaining);
            self.model
                .set(chaining, "featureChained", Value::Ref(chain));
            self.model
                .set(chaining, "chainingFeature", Value::Ref(step));
        }
        chain
    }
    /// Whether what a relationship holds is a chain and no more.
    fn names_a_chain(&self, holder: ElementId) -> bool {
        matches!(
            self.model.kind(holder),
            ElementKind::CrossSubsetting | ElementKind::Subsetting
        )
    }
    /// `checkFeatureValueBindingConnector` -- "not isDefault implies
    /// featureWithValue.ownedMember->selectByKind(BindingConnector)->
    /// exists(b | b.relatedFeature->includes(featureWithValue) and
    /// b.relatedFeature->exists(f | f.chainingFeature = Sequence{value,
    /// value.result}) and if not isInitial then b.featuringType =
    /// featureWithValue.featuringType else b.featuringType->exists(t |
    /// ... chainingFeature = Sequence{Base::things::that,
    /// Occurrences::Occurrence::startShot}) endif)".
    ///
    /// `attribute m = 3;` says `m` is what `3` comes to, and what says so
    /// in the model is a binding between the two: the result of the
    /// value, reached through the value, and the feature. An initial
    /// value binds them at the start of whatever has the feature.
    fn imply_value_binding(
        &mut self,
        elem: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) {
        if !self.model.kind(elem).is_a(ElementKind::Feature) || self.binds_already(elem) {
            return;
        }
        let valuation = self.model.owned(elem).iter().copied().find(|&it| {
            self.model.kind(it) == ElementKind::FeatureValue && !self.model.flag(it, "isDefault")
        });
        let valued = valuation.and_then(|it| Some((it, self.model.maybe(it, "value")?.as_id()?)));
        let Some((valuation, value)) = valued else {
            return;
        };
        let result = match self.result_parameter(value) {
            Some(own) => Some(own),
            None => self.inherited_result(value, value),
        };
        let Some(result) = result else {
            return;
        };
        let featuring: Vec<Featuring> = match self.model.flag(valuation, "isInitial") {
            true => {
                let that = self.library_type(elem, "Base::things::that");
                let start = self.library_type(elem, "Occurrences::Occurrence::startShot");
                let chain = that.zip(start);
                chain
                    .map(|(that, start)| Featuring::ByChain(vec![that, start]))
                    .into_iter()
                    .collect()
            }
            false => self
                .featured(elem, done)
                .into_iter()
                .map(Featuring::By)
                .collect(),
        };
        self.bind(
            elem,
            Bound::Through(vec![value, result]),
            Bound::To(elem),
            featuring,
            true,
        );
    }
    /// `checkFeatureReferenceExpressionBindingConnector` -- "ownedMember->
    /// selectByKind(BindingConnector)->exists(b | b.relatedFeatures->
    /// includes(targetFeature) and b.relatedFeatures->includes(result))":
    /// what a reference comes to is what it refers to.
    ///
    /// The binding is featured by the innermost type both of them are
    /// features within, which is how the reference implementation places
    /// it (`ConnectorUtil.getContextTypeFor`); where that is the
    /// reference itself the binding is a feature of it.
    fn imply_reference_binding(
        &mut self,
        elem: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) {
        if !self
            .model
            .kind(elem)
            .is_a(ElementKind::FeatureReferenceExpression)
            || self.binds_already(elem)
        {
            return;
        }
        let referent = self.model.owned(elem).iter().find_map(|&it| {
            match (self.model.kind(it), self.model.maybe(it, "memberElement")) {
                (ElementKind::Membership, Some(Value::Ref(to))) => Some(*to),
                _ => None,
            }
        });
        let referent = referent.filter(|&it| self.model.kind(it).is_a(ElementKind::Feature));
        let (Some(referent), Some(result)) = (referent, self.result_parameter(elem)) else {
            return;
        };
        let context = self.context_of(referent, result, done);
        let (featuring, member) = match context {
            Some(context) if context == elem => (vec![Featuring::By(elem)], false),
            Some(context) => (vec![Featuring::By(context)], true),
            None => (Vec::new(), true),
        };
        self.bind(
            elem,
            Bound::To(referent),
            Bound::To(result),
            featuring,
            member,
        );
    }
    /// `checkExpressionResultBindingConnector` and `checkFunctionResult
    /// BindingConnector` -- "ownedMembership.selectByKind(ResultExpression
    /// Membership)->forAll(mem | ownedFeature.selectByKind(Binding
    /// Connector)->exists(binding | binding.relatedFeature->includes(
    /// result) and binding.relatedFeature->includes(mem.ownedResult
    /// Expression.result)))": what a function or an expression returns
    /// is what the expression written last in its body comes to.
    fn imply_result_binding(&mut self, elem: ElementId) {
        let kind = self.model.kind(elem);
        if !(kind.is_a(ElementKind::Function) || kind.is_a(ElementKind::Expression))
            || self.binds_already(elem)
        {
            return;
        }
        let written = self
            .model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| self.model.member_role(it) == Some(Role::Result));
        let Some(written) = written else {
            return;
        };
        let result_of = |ws: &mut Self, of: ElementId| match ws.result_parameter(of) {
            Some(own) => Some(own),
            None => ws.inherited_result(of, of),
        };
        let (Some(comes_to), Some(result)) = (result_of(self, written), result_of(self, elem))
        else {
            return;
        };
        self.bind(
            elem,
            Bound::To(comes_to),
            Bound::To(result),
            vec![Featuring::By(elem)],
            true,
        );
    }
    /// `checkInvocationExpressionBehaviorBindingConnector`: "If the
    /// instantiatedType of an InvocationExpression is neither a Function
    /// nor a Feature whose type is a Function, then the
    /// InvocationExpression must own a BindingConnector between itself and
    /// its result parameter" -- `B(1)`, of a behavior, comes to the
    /// performance it is.
    fn imply_instance_binding(&mut self, elem: ElementId) {
        let invoked = self.invoked(elem);
        let (Some(invoked), Some(result)) = (invoked, self.result_parameter(elem)) else {
            return;
        };
        let a_function = |ws: &Self, it: ElementId| ws.model.kind(it).is_a(ElementKind::Function);
        if a_function(self, invoked)
            || self
                .types_of(invoked)
                .into_iter()
                .any(|ty| a_function(self, ty))
            || self.model.kind(invoked).is_a(ElementKind::Expression)
            || self.binds_already(elem)
        {
            return;
        }
        self.bind(
            elem,
            Bound::To(elem),
            Bound::To(result),
            vec![Featuring::By(elem)],
            true,
        );
    }
    /// `checkTransitionUsageSuccessionBindingConnector` and
    /// `checkTransitionUsageSourceBindingConnector`: a transition owns a
    /// binding "between its succession and the inherited Feature
    /// TransitionPerformances::TransitionPerformance::transitionLink", and
    /// one "between its source and its first input parameter".
    fn imply_transition_bindings(
        &mut self,
        elem: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) {
        if self.model.kind(elem) != ElementKind::TransitionUsage || self.binds_already(elem) {
            return;
        }
        let succession = self
            .model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| self.model.kind(it).is_a(ElementKind::Succession));
        let link = self.library_type(
            elem,
            "TransitionPerformances::TransitionPerformance::transitionLink",
        );
        let source = succession.and_then(|it| self.model.related_feature(it).first().copied());
        let handed = self
            .model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| self.model.maybe(it, "direction") == Some(&Value::EnumLit("in")));
        for (one, other) in [(succession, link), (source, handed)] {
            let (Some(one), Some(other)) = (one, other) else {
                continue;
            };
            let featuring = self
                .featured(elem, done)
                .into_iter()
                .map(Featuring::By)
                .collect();
            self.bind(elem, Bound::To(one), Bound::To(other), featuring, true);
        }
    }
    /// Whether `elem` owns a binding the standard implies already.
    fn binds_already(&self, elem: ElementId) -> bool {
        self.model.owned(elem).iter().any(|&it| {
            self.model.kind(it) == ElementKind::BindingConnector && self.model.flag(it, "isImplied")
        })
    }
    /// The innermost type two features are both features within: one of
    /// them where it features the other, and otherwise the first of what
    /// features the one -- nearest first -- that the other is featured
    /// by too, or by something that specializes it.
    fn context_of(
        &mut self,
        one: ElementId,
        other: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) -> Option<ElementId> {
        for (around, inside) in [(one, other), (other, one)] {
            if self.featured(inside, done).contains(&around) {
                return Some(around);
            }
        }
        let around_one = self.all_featuring(one, done);
        let around_other = self.all_featuring(other, done);
        let compatible = |model: &sysml_model::Model, sub: ElementId, sup: ElementId| {
            sub == sup || reaches(model, sub, sup)
        };
        for ty in around_one {
            if let Some(&narrower) = around_other
                .iter()
                .find(|&&it| compatible(&self.model, it, ty))
            {
                return Some(narrower);
            }
            if around_other
                .iter()
                .any(|&it| compatible(&self.model, ty, it))
            {
                return Some(ty);
            }
        }
        None
    }
    /// Everything that features `elem`, what features those, and so on
    /// out, the nearest first.
    fn all_featuring(
        &mut self,
        elem: ElementId,
        done: &mut HashMap<ElementId, Vec<ElementId>>,
    ) -> Vec<ElementId> {
        let mut found = self.featured(elem, done);
        let mut at = 0;
        while at < found.len() {
            for next in self.featured(found[at], done) {
                if !found.contains(&next) {
                    found.push(next);
                }
            }
            at += 1;
        }
        found
    }
    /// Stand up the binding the standard implies between two features
    /// under `owner`: a `BindingConnector` with an end for each, one of
    /// `Links::selfLinks`, its ends the `thisThing` and the `sameThing`
    /// of that.
    ///
    /// `member` is whether `owner` holds it as a member rather than as a
    /// feature of its own, which is how the reference implementation
    /// holds every binding that is featured somewhere else.
    fn bind(
        &mut self,
        owner: ElementId,
        source: Bound,
        target: Bound,
        featuring: Vec<Featuring>,
        member: bool,
    ) {
        let (Some(links), Some(this), Some(same)) = (
            self.library_type(owner, "Links::selfLinks"),
            self.library_type(owner, "Links::selfLinks::thisThing"),
            self.library_type(owner, "Links::selfLinks::sameThing"),
        ) else {
            return;
        };
        let binding = self.model.create(ElementKind::BindingConnector);
        self.model.add_owned(owner, binding);
        // An end's first member that is a feature and no feature of it
        // is its cross feature (`ownedCrossFeature()`), which a binding
        // is not: under an end it is held as a feature.
        if member && !self.model.flag(owner, "isEnd") {
            self.model.set_owning_member(binding);
        }
        self.model.set(binding, "isImplied", Value::Bool(true));
        let mut related = Vec::new();
        for (bound, redefined) in [(source, this), (target, same)] {
            let end = self.model.create(ElementKind::Feature);
            self.model.add_owned(binding, end);
            self.model.set(end, "isEnd", Value::Bool(true));
            let reference = self.model.create(ElementKind::ReferenceSubsetting);
            self.model.add_owned(end, reference);
            self.model
                .set(reference, "referencingFeature", Value::Ref(end));
            let to = match bound {
                Bound::To(to) => to,
                Bound::Through(steps) => self.chain_under(reference, steps),
            };
            self.model
                .set(reference, "referencedFeature", Value::Ref(to));
            related.push(to);
            self.implied_relationship(
                end,
                ElementKind::Redefinition,
                ("redefiningFeature", "redefinedFeature"),
                redefined,
            );
            self.featured_by(end, Featuring::By(binding));
        }
        self.model
            .set(binding, "relatedFeature", Value::RefList(related));
        self.implied_relationship(
            binding,
            ElementKind::Subsetting,
            ("subsettingFeature", "subsettedFeature"),
            links,
        );
        for featuring in featuring {
            self.featured_by(binding, featuring);
        }
    }
    /// Write the implied `TypeFeaturing` of `feature`, standing up what
    /// features it where that is not in the model yet, and answer with
    /// the featuring type.
    fn featured_by(&mut self, feature: ElementId, featuring: Featuring) -> ElementId {
        let relationship = self.model.create(ElementKind::TypeFeaturing);
        self.model.add_owned(feature, relationship);
        self.model
            .set(relationship, "featureOfType", Value::Ref(feature));
        self.model.set(relationship, "isImplied", Value::Bool(true));
        self.model
            .set(feature, "isImpliedIncluded", Value::Bool(true));
        let by = match featuring {
            Featuring::By(by) => by,
            Featuring::BySnapshotsOf(owner) => self.snapshots_of(relationship, owner),
            Featuring::ByChain(steps) => self.chain_under(relationship, steps),
        };
        self.model
            .set(relationship, "featuringType", Value::Ref(by));
        by
    }
    /// Write what `elem` specializes without saying so, once what it says
    /// it specializes has had the same done for it.
    ///
    /// That order is what makes the answer the same whichever way a file
    /// declares things: `part b : B;` reaches `Parts::Part` through `B`
    /// only once `B` holds its own implied base, and asked before then it
    /// was given a second road to it.
    fn imply(&mut self, elem: ElementId, settled: &mut HashSet<ElementId>) -> usize {
        let kind = self.model.kind(elem);
        if !kind.is_a(ElementKind::Type) || !settled.insert(elem) {
            return 0;
        }
        // The chain an implied crossing or subsetting names says what is
        // crossed or subsetted and is nothing in its own right: the
        // reference implementation gives it no specialization, where the
        // chain a binding's end refers to is one of the `things`.
        let named = self
            .model
            .owner(elem)
            .is_some_and(|owner| self.names_a_chain(owner) && self.model.flag(owner, "isImplied"));
        if named {
            return 0;
        }
        // "The specific Type of a Specialization cannot be a
        // conjugated Type" -- `validateSpecificationSpecificNot
        // Conjugated`. `class B conjugates A;` takes what it has
        // from the conjugation and specializes nothing, so writing
        // it a base of its own reports the model that wrote it:
        // `Conjugation.kerml` is one of the corpus's.
        if self
            .model
            .owned(elem)
            .iter()
            .any(|&child| self.model.kind(child).is_a(ElementKind::Conjugation))
        {
            return 0;
        }
        let mut written = 0;
        for general in self.generals(elem) {
            written += self.imply(general, settled);
        }
        written += self.imply_valuation(elem);
        for (base, held) in self.implied_of(elem) {
            // what the base itself specializes is part of whether
            // another one is reached through it
            written += self.imply(base, settled);
            // implied only where nothing explicit -- or already
            // implied -- reaches the base; what this loop writes
            // counts for the bases after it. Nor does anything
            // specialize what specializes it: `Connections::
            // Connection` is a connection definition like any
            // other, and the base its metaclass names is
            // `BinaryConnection`, which specializes it.
            let reached = match held {
                Held::Specialized => self.reaches_as_written(elem, base),
                Held::Redefined => self.redefines(elem, base),
            };
            if base == elem || reached || reaches(&self.model, base, elem) {
                continue;
            }
            // a classifier subclassifies its base; a feature subsets a
            // base feature, redefines the one it stands in the place
            // of, and is typed by a classifier
            let a_classifier = self.model.kind(elem).is_a(ElementKind::Classifier);
            let (kind, from, to) = match (a_classifier, held) {
                (true, _) => (
                    ElementKind::Subclassification,
                    "subclassifier",
                    "superclassifier",
                ),
                // KerML's `type T;` is neither: what it specializes it
                // specializes outright, as `type T :> A;` writes it
                (false, _) if !self.model.kind(elem).is_a(ElementKind::Feature) => {
                    (ElementKind::Specialization, "specific", "general")
                }
                (false, _) if self.model.kind(base).is_a(ElementKind::Classifier) => {
                    (ElementKind::FeatureTyping, "typedFeature", "type")
                }
                (false, Held::Redefined) => (
                    ElementKind::Redefinition,
                    "redefiningFeature",
                    "redefinedFeature",
                ),
                (false, Held::Specialized) => (
                    ElementKind::Subsetting,
                    "subsettingFeature",
                    "subsettedFeature",
                ),
            };
            let relationship = self.model.create(kind);
            self.model.add_owned(elem, relationship);
            self.model.set(relationship, from, Value::Ref(elem));
            self.model.set(relationship, to, Value::Ref(base));
            self.model.set(relationship, "isImplied", Value::Bool(true));
            self.model.set(elem, "isImpliedIncluded", Value::Bool(true));
            written += 1;
        }
        written
    }
    /// Whether `elem` specializes `base` by what the model holds, the
    /// chains the standard implies it subsets among it: what a feature's
    /// value comes to, and what a feature chain expression does.
    fn reaches_as_written(&self, elem: ElementId, base: ElementId) -> bool {
        let mut queue = vec![elem];
        let mut seen = HashSet::new();
        while let Some(at) = queue.pop() {
            if at == base {
                return true;
            }
            if !seen.insert(at) {
                continue;
            }
            for general in self.generals(at) {
                queue.push(general);
                let implied = self
                    .model
                    .owner(general)
                    .is_some_and(|it| self.names_a_chain(it) && self.model.flag(it, "isImplied"));
                if implied {
                    queue.extend(self.model.chaining_feature(general).last());
                }
            }
        }
        false
    }
    /// What `elem` holds a specialization of, written or implied.
    fn generals(&self, elem: ElementId) -> Vec<ElementId> {
        self.model
            .owned(elem)
            .iter()
            .filter(|&&it| self.model.kind(it).is_a(ElementKind::Specialization))
            .filter_map(|&it| {
                [
                    "redefinedFeature",
                    "subsettedFeature",
                    "type",
                    "superclassifier",
                    "general",
                ]
                .iter()
                .find_map(|named| self.model.maybe(it, named).and_then(Value::as_id))
            })
            .collect()
    }
    /// Everything the standard implies `elem` specializes, the narrowest
    /// first, so that what a narrower one reaches is not written again.
    fn implied_of(&mut self, elem: ElementId) -> Vec<(ElementId, Held)> {
        let mut named: Vec<(&'static str, Held)> = Vec::new();
        let mut found: Vec<(ElementId, Held)> = Vec::new();
        if self.model.kind(elem).is_a(ElementKind::Classifier) {
            // `checkOccurrenceDefinitionIndividualSpecialization` --
            // "isIndividual implies specializesFromLibrary(
            // 'Occurrences::Life')"
            if self.model.flag(elem, "isIndividual") {
                named.push(("Occurrences::Life", Held::Specialized));
            }
            named.extend(
                self.implied_bases_of(elem)
                    .into_iter()
                    .map(|path| (path, Held::Specialized)),
            );
        } else {
            found.extend(self.placed(elem).into_iter().flatten());
            named.extend(self.situated(elem));
            named.extend(
                self.implied_features_of(elem)
                    .into_iter()
                    .map(|path| (path, Held::Specialized)),
            );
        }
        for (path, held) in named {
            if let Some(target) = self.library_type(elem, path) {
                found.push((target, held));
            }
        }
        // `#cause 'battery old' { ... }` implies the keyword's baseType
        for base in self.semantic_bases_of(elem) {
            found.push((base, Held::Specialized));
        }
        let mut once: Vec<(ElementId, Held)> = Vec::new();
        for (base, held) in found {
            if !once.iter().any(|&(seen, _)| seen == base) {
                once.push((base, held));
            }
        }
        once
    }
    /// The library feature a feature of this metaclass subsets:
    /// `checkPartUsageSpecialization` -- "specializesFromLibrary(
    /// 'Parts::parts')" -- and one constraint like it for every kind of
    /// usage, step and expression there is.
    ///
    /// A feature, and not the classifier resolution reasons with: `part
    /// x;` is one of the `parts`, which are typed by `Part`, and typed by
    /// `Part` directly it said only what it is and not where it is found.
    fn implied_features_of(&mut self, elem: ElementId) -> Vec<&'static str> {
        use ElementKind::*;
        let model = &self.model;
        let kind = model.kind(elem);
        let ends = self.own_ends(elem).len();
        let trigger = sysml_model::transition_role(model, elem) == Some("trigger");
        let negated = model.flag(elem, "isNegated");
        let mut features: Vec<&'static str> = match kind {
            PartUsage => vec!["Parts::parts"],
            ItemUsage => vec!["Items::items"],
            AttributeUsage | EnumerationUsage => vec!["Base::dataValues"],
            PortUsage => vec!["Ports::ports"],
            // "ownedEndFeature->size() = 2 implies ..." of each binary one
            ConnectionUsage if ends == 2 => vec!["Connections::binaryConnections"],
            ConnectionUsage => vec!["Connections::connections"],
            InterfaceUsage if ends == 2 => vec!["Interfaces::binaryInterfaces"],
            InterfaceUsage => vec!["Interfaces::interfaces"],
            AllocationUsage => vec!["Allocations::allocations"],
            ActionUsage | PerformActionUsage => vec!["Actions::actions"],
            SendActionUsage => vec!["Actions::sendActions"],
            // "not isTriggerAction() implies ..."; a trigger is the
            // transition's `accepter` instead, which `situated` says
            AcceptActionUsage if trigger => vec![],
            AcceptActionUsage => vec!["Actions::acceptActions"],
            AssignmentActionUsage => vec!["Actions::assignmentActions"],
            TerminateActionUsage => vec!["Actions::terminateActions"],
            WhileLoopActionUsage => vec!["Actions::whileLoopActions"],
            ForLoopActionUsage => vec!["Actions::forLoopActions"],
            // "if elseAction = null then ... ifThenActions else ...
            // ifThenElseActions": the condition, the `then` and the
            // `else` are the three things an `if` is handed
            IfActionUsage if self.handed(elem) > 2 => vec!["Actions::ifThenElseActions"],
            IfActionUsage => vec!["Actions::ifThenActions"],
            // `checkControlNodeSpecialization` names
            // `Action::Action::controls`, which is `Actions::Action::
            // controls` with a letter dropped
            DecisionNode => vec!["Actions::Action::decisions"],
            ForkNode => vec!["Actions::Action::forks"],
            JoinNode => vec!["Actions::Action::joins"],
            MergeNode => vec!["Actions::Action::merges"],
            TransitionUsage => vec!["Actions::transitionActions"],
            CalculationUsage => vec!["Calculations::calculations"],
            StateUsage | ExhibitStateUsage => vec!["States::stateActions"],
            ConstraintUsage => vec!["Constraints::constraintChecks"],
            AssertConstraintUsage if negated => vec!["Constraints::negatedConstraintChecks"],
            AssertConstraintUsage => vec!["Constraints::assertedConstraintChecks"],
            RequirementUsage => vec!["Requirements::requirementChecks"],
            SatisfyRequirementUsage if negated => {
                vec!["Requirements::notSatisfiedRequirementChecks"]
            }
            SatisfyRequirementUsage => vec!["Requirements::satisfiedRequirementChecks"],
            ConcernUsage => vec!["Requirements::concernChecks"],
            CaseUsage => vec!["Cases::cases"],
            AnalysisCaseUsage => vec!["AnalysisCases::analysisCases"],
            VerificationCaseUsage => vec!["VerificationCases::verificationCases"],
            UseCaseUsage | IncludeUseCaseUsage => vec!["UseCases::useCases"],
            ViewUsage => vec!["Views::views"],
            // `checkViewpointUsageSpecialization` names `Views::
            // viewpoints`, and the library's own words are
            // "viewpointChecks is the base feature of all
            // ViewpointUsages"
            ViewpointUsage => vec!["Views::viewpointChecks"],
            RenderingUsage => vec!["Views::renderings"],
            OccurrenceUsage | EventOccurrenceUsage => vec!["Occurrences::occurrences"],
            // "ownedEndFeatures->notEmpty() implies ... 'Flows::flows'"
            FlowUsage if ends > 0 => vec!["Flows::flows", "Flows::messages"],
            FlowUsage => vec!["Flows::messages"],
            SuccessionFlowUsage => vec!["Flows::successionFlows"],
            Flow if ends > 0 => vec!["Transfers::flowTransfers", "Transfers::transfers"],
            Flow => vec!["Transfers::transfers"],
            SuccessionFlow => vec!["Transfers::flowTransfersBefore"],
            SuccessionAsUsage | Succession => vec!["Occurrences::happensBeforeLinks"],
            BindingConnector | BindingConnectorAsUsage => vec!["Links::selfLinks"],
            // "connectorEnd->size() = 2 implies ... 'Links::binaryLinks'"
            Connector if ends == 2 => vec!["Links::binaryLinks"],
            Connector => vec!["Links::links"],
            Invariant if negated => vec!["Performances::falseEvaluations"],
            MetadataFeature => vec!["Metaobjects::metaobjects"],
            MultiplicityRange | Multiplicity => vec!["Base::naturals"],
            ConstructorExpression => vec!["Performances::constructorEvaluations"],
            MetadataAccessExpression => vec!["Performances::metadataAccessEvaluations"],
            // the rest are features already: a step, an expression, a
            // literal, a metadata usage -- and where the metaclass is a
            // narrower one nothing names, it is still the expression
            // or the step it is a kind of: `a + b` is an
            // `OperatorExpression`, and one of the `evaluations`
            _ => match implied_bases(kind).as_slice() {
                ["Base::things"] if kind.is_a(Expression) => vec!["Performances::evaluations"],
                ["Base::things"] if kind.is_a(Step) => vec!["Performances::performances"],
                named => named.to_vec(),
            },
        };
        // `checkFeatureDataValueSpecialization` -- "ownedTyping.type->
        // exists(selectByKind(DataType)) implies specializesFromLibrary(
        // 'Base::dataValues')" -- and the same of a structure and of a
        // class, whatever kind of feature was typed by one
        //
        // `Base::things` goes last whatever named it: each of these
        // subsets it, and written first it was written beside them.
        features.retain(|&path| path != "Base::things");
        //
        // An owned cross feature is typed as the end that owns it is --
        // `checkFeatureOwnedCrossFeatureSpecialization` -- which `placed`
        // says, and which counts here before it is written.
        let crossing = model
            .owner(elem)
            .filter(|&end| sysml_model::owned_cross_feature(model, end) == Some(elem));
        let typed_by = |of: ElementKind| {
            model
                .types_of(elem)
                .chain(crossing.into_iter().flat_map(|end| model.types_of(end)))
                .any(|ty| model.kind(ty).is_a(of))
        };
        // `checkConnectorBinaryObjectSpecialization` and `checkConnector
        // ObjectSpecialization`: a connector typed by an association
        // structure is one of the link objects
        if kind.is_a(Connector) && typed_by(AssociationStructure) {
            features.insert(
                0,
                match ends {
                    2 => "Objects::binaryLinkObjects",
                    _ => "Objects::linkObjects",
                },
            );
        }
        for (of, feature) in [
            (DataType, "Base::dataValues"),
            (Structure, "Objects::objects"),
            (Class, "Occurrences::occurrences"),
        ] {
            if typed_by(of) && !features.contains(&feature) {
                features.push(feature);
            }
        }
        features.push("Base::things");
        features
    }
    /// How many things an action was handed: its directed features.
    fn handed(&self, action: ElementId) -> usize {
        self.model
            .owned(action)
            .iter()
            .filter(|&&it| self.model.maybe(it, "direction").is_some())
            .count()
    }
    /// What a feature specializes for where it stands: the type it is a
    /// feature of, and the membership it is one through.
    ///
    /// `checkActionUsageSubactionSpecialization` -- "isSubactionUsage()
    /// implies specializesFromLibrary('Actions::Action::subactions')" --
    /// and its many siblings, each of which reads the same few things: is
    /// the feature composite, what kind of type owns it, and which keyword
    /// introduced it.
    fn situated(&mut self, elem: ElementId) -> Vec<(&'static str, Held)> {
        use ElementKind::*;
        let model = &self.model;
        let kind = model.kind(elem);
        let role = model.member_role(elem);
        let mut out: Vec<(&'static str, Held)> = Vec::new();
        let mut subsets = |path: &'static str| out.push((path, Held::Specialized));
        // `owningType`: what owns it through a feature membership
        let owner = model.owner(elem).filter(|_| {
            sysml_model::membership_kind(model, elem).is_a(ElementKind::FeatureMembership)
        });
        let Some(owner) = owner else {
            return out;
        };
        let owning = model.kind(owner);
        let composite = model.flag(elem, "isComposite");
        let within = |definition: ElementKind, usage: ElementKind| {
            owning.is_a(definition) || owning.is_a(usage)
        };
        // an owner that is, or is typed by, a class or a structure
        let owner_is = |of: ElementKind| {
            owning.is_a(of)
                || owning.is_a(Feature) && model.types_of(owner).any(|ty| model.kind(ty).is_a(of))
        };
        let typed_by = |of: ElementKind| model.types_of(elem).any(|ty| model.kind(ty).is_a(of));
        let in_a_part = within(PartDefinition, PartUsage);
        // What a transition is handed and carries: `checkTransitionUsage
        // TransitionFeatureSpecialization`, and `checkAcceptActionUsage
        // TriggerActionSpecialization` of the first
        match sysml_model::transition_role(model, elem) {
            Some("trigger") => subsets("Actions::TransitionAction::accepter"),
            Some("guard") => subsets("Actions::TransitionAction::guard"),
            Some("effect") => subsets("Actions::TransitionAction::effect"),
            _ => {}
        }
        // `checkActionUsageStateActionRedefinition`: `entry`, `do` and
        // `exit` each stand in the place of the one a state has
        match role {
            Some(Role::Entry) => out.push(("States::StateAction::entryAction", Held::Redefined)),
            Some(Role::Do) => out.push(("States::StateAction::doAction", Held::Redefined)),
            Some(Role::Exit) => out.push(("States::StateAction::exitAction", Held::Redefined)),
            // `checkRenderingUsageRedefinition`
            Some(Role::Render) => out.push(("Views::View::viewRendering", Held::Redefined)),
            _ => {}
        }
        let mut subsets = |path: &'static str| out.push((path, Held::Specialized));
        match role {
            // `checkPartUsageActorSpecialization`
            Some(Role::Actor) if within(RequirementDefinition, RequirementUsage) => {
                subsets("Requirements::RequirementCheck::actors")
            }
            Some(Role::Actor) => subsets("Cases::Case::actors"),
            // `checkPartUsageStakeholderSpecialization`
            Some(Role::Stakeholder) => subsets("Requirements::RequirementCheck::stakeholders"),
            // `checkConstraintUsageRequirementConstraintSpecialization`
            Some(Role::Assume) => subsets("Requirements::RequirementCheck::assumptions"),
            Some(Role::Require) => subsets("Requirements::RequirementCheck::constraints"),
            // `checkConcernUsageFramedConcernSpecialization`
            Some(Role::Frame) => subsets("Requirements::RequirementCheck::concerns"),
            // `checkRequirementUsageRequirementVerificationSpecialization`
            Some(Role::Verify) => {
                subsets("VerificationCases::VerificationCase::obj::requirementVerifications")
            }
            _ => {}
        }
        // `isSubactionUsage()`: composite, in an action, and no `entry`
        // or `exit` of a state
        let subaction = composite
            && within(ActionDefinition, ActionUsage)
            && !matches!(role, Some(Role::Entry | Role::Exit));
        // `isSubstateUsage(isParallel)`
        let substate = composite
            && within(StateDefinition, StateUsage)
            && !matches!(role, Some(Role::Entry | Role::Do | Role::Exit));
        if kind.is_a(StateUsage) && substate {
            match model.flag(owner, "isParallel") {
                true => subsets("States::StateAction::substates"),
                false => subsets("States::StateAction::exclusiveStates"),
            }
        }
        if kind.is_a(TransitionUsage) && composite {
            // "source <> null and [not] source.oclIsKindOf(StateUsage)"
            let source = model
                .owned(elem)
                .iter()
                .find(|&&it| model.kind(it).is_a(Succession))
                .and_then(|&it| model.related_feature(it).first().copied());
            let leaves_a_state = source.map(|it| model.kind(it).is_a(StateUsage));
            match leaves_a_state {
                Some(true) if within(StateDefinition, StateUsage) => {
                    subsets("States::StateAction::stateTransitions")
                }
                Some(false) if within(ActionDefinition, ActionUsage) => {
                    subsets("Actions::Action::decisionTransitions")
                }
                _ => {}
            }
        }
        if subaction {
            match kind {
                AcceptActionUsage => subsets("Actions::Action::acceptSubactions"),
                // `checkSendActionUsageSubactionSpecialization` names
                // `acceptSubactions` again; the library's is
                // `sendSubactions`, "the subactions of this Action that
                // are SendActions"
                SendActionUsage => subsets("Actions::Action::sendSubactions"),
                AssignmentActionUsage => subsets("Actions::Action::assignments"),
                IfActionUsage => subsets("Actions::Action::ifSubactions"),
                ForLoopActionUsage => subsets("Actions::Action::forLoops"),
                WhileLoopActionUsage => subsets("Actions::Action::whileLoops"),
                TerminateActionUsage => subsets("Actions::Action::terminateSubactions"),
                _ => {}
            }
        }
        // by what kind of usage it is, the narrowest kind first
        if kind.is_a(ExhibitStateUsage) && in_a_part {
            subsets("Parts::Part::exhibitedStates");
        }
        if kind.is_a(StateUsage) && composite && in_a_part {
            subsets("Parts::Part::ownedStates");
        }
        if kind.is_a(PerformActionUsage) && in_a_part {
            subsets("Parts::Part::performedActions");
        }
        if kind.is_a(IncludeUseCaseUsage) && within(UseCaseDefinition, UseCaseUsage) {
            subsets("UseCases::UseCase::includedUseCases");
        }
        if kind.is_a(UseCaseUsage) && composite && within(UseCaseDefinition, UseCaseUsage) {
            subsets("UseCases::UseCase::subUseCases");
        }
        if kind.is_a(AnalysisCaseUsage)
            && composite
            && within(AnalysisCaseDefinition, AnalysisCaseUsage)
        {
            subsets("AnalysisCases::AnalysisCase::subAnalysisCases");
        }
        if kind.is_a(VerificationCaseUsage)
            && composite
            && within(VerificationCaseDefinition, VerificationCaseUsage)
        {
            subsets("VerificationCases::VerificationCase::subVerificationCases");
        }
        if kind.is_a(CaseUsage) && composite && within(CaseDefinition, CaseUsage) {
            subsets("Cases::Case::subcases");
        }
        if kind.is_a(CalculationUsage) && within(CalculationDefinition, CalculationUsage) {
            subsets("Calculations::Calculation::subcalculations");
        }
        if kind.is_a(ActionUsage) && subaction {
            subsets("Actions::Action::subactions");
        }
        if kind.is_a(ActionUsage) && composite && in_a_part {
            subsets("Parts::Part::ownedActions");
        }
        if kind.is_a(ViewpointUsage) && composite && within(ViewDefinition, ViewUsage) {
            subsets("Views::View::viewpointSatisfactions");
        }
        if kind.is_a(RequirementUsage)
            && composite
            && within(RequirementDefinition, RequirementUsage)
        {
            subsets("Requirements::RequirementCheck::subrequirements");
        }
        if kind.is_a(ConstraintUsage) && within(ItemDefinition, ItemUsage) {
            subsets("Items::Item::checkedConstraints");
        }
        if kind.is_a(ViewUsage) && within(ViewDefinition, ViewUsage) {
            subsets("Views::View::subviews");
        }
        if kind.is_a(RenderingUsage) && within(RenderingDefinition, RenderingUsage) {
            subsets("Views::Rendering::subrenderings");
        }
        if kind.is_a(PortUsage) && composite && within(PortDefinition, PortUsage) {
            subsets("Ports::Port::subports");
        }
        if kind.is_a(PortUsage) && in_a_part {
            subsets("Parts::Part::ownedPorts");
        }
        if kind.is_a(PartUsage) && composite && within(ItemDefinition, ItemUsage) {
            subsets("Items::Item::subparts");
        }
        if kind.is_a(ItemUsage) && composite && within(ItemDefinition, ItemUsage) {
            subsets("Items::Item::subitems");
        }
        if kind.is_a(EventOccurrenceUsage) && within(OccurrenceDefinition, OccurrenceUsage) {
            subsets("Occurrences::Occurrence::timeEnclosedOccurrences");
        }
        if kind.is_a(OccurrenceUsage) {
            match model.maybe(elem, "portionKind").and_then(Value::as_str) {
                Some("snapshot") => subsets("Occurrences::Occurrence::snapshots"),
                Some("timeslice") => subsets("Occurrences::Occurrence::timeSlices"),
                _ => {}
            }
            if composite && (owner_is(Class) || owning.is_a(OccurrenceUsage)) {
                subsets("Occurrences::Occurrence::suboccurrences");
            }
        }
        // KerML's own: a step in a behaviour, and a feature of a class
        // or a structure that is typed by one
        if kind.is_a(Step) && (owning.is_a(Behavior) || owning.is_a(Step)) {
            if composite {
                subsets("Performances::Performance::subperformances");
            }
            subsets("Performances::Performance::enclosedPerformances");
        }
        if kind.is_a(Step) && composite && owner_is(Structure) {
            subsets("Objects::Object::ownedPerformances");
        }
        if composite && typed_by(Structure) && owner_is(Structure) {
            subsets("Objects::Object::subobjects");
        }
        if composite && typed_by(Class) && owner_is(Class) {
            subsets("Occurrences::Occurrence::suboccurrences");
        }
        if model.flag(elem, "isPortion") && typed_by(Class) && owner_is(Class) {
            subsets("Occurrences::Occurrence::portions");
        }
        // `checkPayloadFeatureRedefinition`
        if kind == PayloadFeature {
            out.push(("Transfers::Transfer::payload", Held::Redefined));
        }
        // `checkForLoopActionUsageVarRedefinition`: the variable is the
        // first thing a `for` owns
        if owning == ForLoopActionUsage && model.owned(owner).first() == Some(&elem) {
            out.push(("Actions::ForLoopAction::var", Held::Redefined));
        }
        // `checkFeatureFlowFeatureRedefinition`: what flows out of the
        // first end of a flow and into the second
        let flows = owning == FlowEnd
            && model.owned(owner).iter().copied().find(|&it| {
                model.kind(it).is_a(Feature) && !model.kind(it).is_a(ElementKind::Multiplicity)
            }) == Some(elem);
        if let Some(flow) = model.owner(owner).filter(|_| flows) {
            let at = model
                .owned(flow)
                .iter()
                .filter(|&&it| model.flag(it, "isEnd"))
                .position(|&it| it == owner);
            let moved = [
                "Transfers::Transfer::source::sourceOutput",
                "Transfers::Transfer::target::targetInput",
            ];
            let moved = at.and_then(|at| moved.get(at));
            out.extend(moved.map(|&named| (named, Held::Redefined)));
        }
        out
    }
    /// What a feature specializes that is in the model rather than in the
    /// library: the variation it is a variant of, and the parameter,
    /// subject or objective it stands in the place of.
    fn placed(&mut self, elem: ElementId) -> Option<Vec<(ElementId, Held)>> {
        let mut out = Vec::new();
        let owner = self.model.owner(elem)?;
        let role = self.model.member_role(elem);
        // `checkUsageVariationDefinitionSpecialization` and `...Usage
        // Specialization`: "owningVariationDefinition <> null implies
        // specializes(owningVariationDefinition)". `enum def Colour { red;
        // }` makes `red` a `Colour`.
        if role == Some(Role::Variant) && self.model.kind(owner).is_a(ElementKind::Type) {
            out.push((owner, Held::Specialized));
        }
        // `checkFeatureOwnedCrossFeatureSpecialization`: "isOwnedCross
        // Feature() implies owner.oclAsType(Feature).type->forAll(t |
        // self.specializes(t))"
        if sysml_model::owned_cross_feature(&self.model, owner) == Some(elem) {
            for ty in self.model.types_of(owner).collect::<Vec<_>>() {
                out.push((ty, Held::Specialized));
            }
        }
        // `checkInvocationExpressionSpecialization` -- "specializes(
        // instantiatedType)" -- and of an operator the instantiated type
        // is the function its symbol names, `OperatorExpression::
        // instantiatedType()`: `a + b` is typed by `DataFunctions::'+'`.
        if let Some(operator) = self.model.maybe(elem, "operator").and_then(Value::as_str) {
            let function =
                crate::invoked_function(operator).and_then(|named| self.library_type(elem, named));
            if let Some(function) = function {
                out.push((function, Held::Specialized));
            }
        } else if let Some(invoked) = self.invoked(elem) {
            out.push((invoked, Held::Specialized));
        }
        // `checkFeatureParameterRedefinition`: "for each direct supertype
        // of its owningType that is also a Behavior or Step, it must
        // redefine the parameter at the same position, if any". Name
        // lookup has always read it so; the model did not hold it.
        let kind = self.model.kind(owner);
        let behavioural = (kind.is_a(ElementKind::Behavior) || kind.is_a(ElementKind::Step))
            && !kind.is_a(ElementKind::InvocationExpression);
        let directed = self.model.maybe(elem, "direction").is_some();
        //
        // Less what the owner's own subject stands in the place of. A
        // subject redefines the subject above it wherever either was
        // written, and one feature is not redefined twice over by two
        // parameters of one type: `analysis a :> b { subject; out v; }`
        // had `v` redefine the library's `subj`, an input.
        if directed && behavioural && role != Some(Role::Return) {
            let subjects: Vec<ElementId> = self
                .model
                .owned(owner)
                .iter()
                .copied()
                .filter(|&it| it != elem && self.model.member_role(it) == Some(Role::Subject))
                .collect();
            let mut taken = Vec::new();
            for subject in subjects {
                taken.extend(self.supertypes_of(subject));
            }
            for target in self.redefined_by_position(elem, owner) {
                if !taken.contains(&target) {
                    out.push((target, Held::Redefined));
                }
            }
        }
        // `checkRequirementUsageObjectiveRedefinition`, and the subject
        // beside it: a type has one of each, so the one it writes stands
        // for the one each type it specializes declares
        if let Some(role @ (Role::Subject | Role::Objective)) = role {
            for above in self.members_of_role_above(owner, role) {
                if above != elem {
                    out.push((above, Held::Redefined));
                }
            }
        }
        Some(out)
    }
    /// What an invocation instantiates -- `InstantiationExpression::
    /// instantiatedType`, the member of the first membership that is no
    /// feature's: what `f(x)` names, the function or the feature, or the
    /// chain it goes through. A constructor instantiates too, and does
    /// not specialize what it constructs.
    fn invoked(&self, elem: ElementId) -> Option<ElementId> {
        if self.model.kind(elem) != ElementKind::InvocationExpression {
            return None;
        }
        self.model.owned(elem).iter().find_map(|&it| {
            let invoked = match self.model.kind(it) {
                ElementKind::Membership => self.model.maybe(it, "memberElement")?.as_id()?,
                ElementKind::Feature if self.model.owning_member(it) => it,
                _ => return None,
            };
            self.model
                .kind(invoked)
                .is_a(ElementKind::Type)
                .then_some(invoked)
        })
    }
    /// `checkFeatureValuationSpecialization`: "direction = null and
    /// ownedSpecializations->forAll(isImplied) implies ownedMembership->
    /// selectByKind(FeatureValue)->forAll(fv | specializes(
    /// fv.value.result))" -- a feature that says nothing of what it is,
    /// and is given a value, is one of what the value comes to. The
    /// reference implementation writes it as a subsetting of the chain
    /// from the value to its result, which a literal only inherits.
    fn imply_valuation(&mut self, elem: ElementId) -> usize {
        if !self.model.kind(elem).is_a(ElementKind::Feature)
            || self.model.maybe(elem, "direction").is_some()
        {
            return 0;
        }
        let says_nothing = self.model.owned(elem).iter().all(|&it| {
            !self.model.kind(it).is_a(ElementKind::Specialization)
                || self.model.flag(it, "isImplied")
        });
        if !says_nothing {
            return 0;
        }
        let values: Vec<ElementId> = self
            .model
            .owned(elem)
            .iter()
            .filter(|&&it| self.model.kind(it) == ElementKind::FeatureValue)
            .filter_map(|&it| self.model.maybe(it, "value").and_then(Value::as_id))
            .collect();
        let mut written = 0;
        for value in values {
            let Some(result) = self
                .result_parameter(value)
                .or_else(|| self.inherited_result(value, value))
            else {
                continue;
            };
            let said = self
                .generals(elem)
                .into_iter()
                .any(|general| self.model.chaining_feature(general) == [value, result]);
            if said {
                continue;
            }
            let before = self.model.len();
            self.imply_subsetting_of_chain(elem, vec![value, result]);
            written += self.model.len() - before;
        }
        written
    }
    /// An implied subsetting by `elem` of the chain through `steps`.
    fn imply_subsetting_of_chain(&mut self, elem: ElementId, steps: Vec<ElementId>) {
        let subsetting = self.model.create(ElementKind::Subsetting);
        self.model.add_owned(elem, subsetting);
        self.model
            .set(subsetting, "subsettingFeature", Value::Ref(elem));
        self.model.set(subsetting, "isImplied", Value::Bool(true));
        self.model.set(elem, "isImpliedIncluded", Value::Bool(true));
        let chain = self.chain_under(subsetting, steps);
        self.model
            .set(subsetting, "subsettedFeature", Value::Ref(chain));
    }
    /// What one element specializes without saying so.
    ///
    /// `private calc getElapsedUtcTime { ... }` names no type, and what
    /// invokes it is held to invoking something typed by a behaviour --
    /// so the constraint reads a type the notation never wrote and the
    /// model has to hold.
    pub(crate) fn type_by_implied_bases(&mut self, elem: ElementId) -> usize {
        let mut written = 0;
        {
            let kind = self.model.kind(elem);
            // relationships do not specialize; only types inherit
            if kind.is_a(ElementKind::Relationship) || !kind.is_a(ElementKind::Type) {
                return 0;
            }
            // "The specific Type of a Specialization cannot be a
            // conjugated Type" -- `validateSpecificationSpecificNot
            // Conjugated`. `class B conjugates A;` takes what it has
            // from the conjugation and specializes nothing, so writing
            // it a base of its own reports the model that wrote it:
            // `Conjugation.kerml` is one of the corpus's.
            if self
                .model
                .owned(elem)
                .iter()
                .any(|&child| self.model.kind(child).is_a(ElementKind::Conjugation))
            {
                return 0;
            }
            let mut bases = Vec::new();
            // A feature is one of the library's features of its kind --
            // `checkCalculationUsageSpecialization`, "specializesFrom
            // Library('Calculations::calculations')" -- and is typed
            // through that; a classifier specializes the classifier.
            // Typed by `Calculations::Calculation` outright, a `calc`
            // came to an interchange file with that typing beside the
            // subsetting the standard does imply.
            let named = match kind.is_a(ElementKind::Classifier) {
                true => self.implied_bases_of(elem),
                false => {
                    let mut features = self.implied_features_of(elem);
                    features.retain(|&path| path != "Base::things");
                    features
                }
            };
            let mut implied: Vec<ElementId> = named
                .into_iter()
                .filter_map(|path| self.library_type(elem, path))
                .collect();
            // `#cause 'battery old' { ... }` implies the keyword's baseType
            implied.extend(self.semantic_bases_of(elem));
            for base in implied {
                if base != elem && !bases.contains(&base) {
                    bases.push(base);
                }
            }
            for base in bases {
                // implied only where nothing explicit -- or already
                // implied -- reaches the base; what this loop writes
                // counts for the bases after it. Nor does anything
                // specialize what specializes it: `Connections::
                // Connection` is a connection definition like any
                // other, and the base its metaclass names is
                // `BinaryConnection`, which specializes it.
                if reaches(&self.model, elem, base) || reaches(&self.model, base, elem) {
                    continue;
                }
                // a classifier subclassifies its base; a feature is
                // implicitly typed by a base classifier and subsets a
                // base feature
                let (kind, from, to) = if self.model.kind(elem).is_a(ElementKind::Classifier) {
                    (
                        ElementKind::Subclassification,
                        "subclassifier",
                        "superclassifier",
                    )
                } else if self.model.kind(base).is_a(ElementKind::Classifier) {
                    (ElementKind::FeatureTyping, "typedFeature", "type")
                } else {
                    (
                        ElementKind::Subsetting,
                        "subsettingFeature",
                        "subsettedFeature",
                    )
                };
                let relationship = self.model.create(kind);
                self.model.add_owned(elem, relationship);
                self.model.set(relationship, from, Value::Ref(elem));
                self.model.set(relationship, to, Value::Ref(base));
                self.model.set(relationship, "isImplied", Value::Bool(true));
                self.model.set(elem, "isImpliedIncluded", Value::Bool(true));
                written += 1;
            }
        }
        written
    }
    /// The redefinition a declared result parameter implies.
    ///
    /// The library writes no `redefines`, and the standard says it does not
    /// have to: a result parameter of a function that specializes another
    /// redefines that one's. Without it the specializing function has two
    /// result parameters, and "a function has exactly one" is true of none of
    /// the corpus's functions that declare one.
    fn imply_return_redefinitions(&mut self) -> usize {
        let mut written = 0;
        for elem in self.model.ids().collect::<Vec<_>>() {
            let Some(result) = self.result_parameter(elem) else {
                continue;
            };
            // What it already says it redefines is what it redefines.
            if self
                .model
                .owned(result)
                .iter()
                .any(|&it| self.model.kind(it).is_a(ElementKind::Redefinition))
            {
                continue;
            }
            let Some(inherited) = self.inherited_result(elem, result) else {
                continue;
            };
            let redefinition = self.model.create(ElementKind::Redefinition);
            self.model.add_owned(result, redefinition);
            self.model
                .set(redefinition, "redefiningFeature", Value::Ref(result));
            self.model
                .set(redefinition, "redefinedFeature", Value::Ref(inherited));
            self.model.set(redefinition, "isImplied", Value::Bool(true));
            // `validateElementIsImpliedIncluded` -- what owns an implied
            // relationship says that it does
            self.model
                .set(result, "isImpliedIncluded", Value::Bool(true));
            written += 1;
        }
        written
    }
    /// The result parameter the nearest general type declares.
    ///
    /// A function may specialize one that declares no result of its own
    /// and inherits it in turn -- `LiteralBooleanEvaluation` through
    /// `BooleanEvaluation` -- so the walk carries on up rather than
    /// stopping where the first general type is silent.
    pub(crate) fn inherited_result(
        &mut self,
        elem: ElementId,
        mine: ElementId,
    ) -> Option<ElementId> {
        let mut queue = self.supertypes_of(elem);
        let mut seen = vec![elem];
        let mut at = 0;
        while at < queue.len() {
            let up = queue[at];
            at += 1;
            if seen.contains(&up) {
                continue;
            }
            seen.push(up);
            match self.result_parameter(up) {
                Some(result) if result != mine => return Some(result),
                _ => queue.extend(self.supertypes_of(up)),
            }
        }
        None
    }
    /// The one member a type declares with `return`, where it declares one.
    fn result_parameter(&self, elem: ElementId) -> Option<ElementId> {
        self.model
            .owned(elem)
            .iter()
            .copied()
            .find(|&it| self.model.member_role(it) == Some(Role::Return))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two features, one of which is declared in the other, are both
    /// within the outer one, whichever is asked of first.
    #[test]
    fn what_features_the_other_is_where_the_two_meet() {
        let mut ws = Workspace::new();
        let outer = ws.model.create(ElementKind::Feature);
        let inner = ws.model.create(ElementKind::Feature);
        let by_itself = || HashMap::from([(outer, Vec::new()), (inner, vec![outer])]);
        assert_eq!(ws.context_of(outer, inner, &mut by_itself()), Some(outer));
        assert_eq!(ws.context_of(inner, outer, &mut by_itself()), Some(outer));
    }

    /// An assignment that holds no parameter to assign to is left as it is.
    #[test]
    fn an_assignment_with_nothing_to_assign_to_is_left_alone() {
        let mut ws = Workspace::new();
        let action = ws.model.create(ElementKind::AssignmentActionUsage);
        let elements = ws.model.len();
        ws.imply_assignment_target(action);
        assert_eq!(ws.model.len(), elements);
    }
}
