//! The derived properties of the abstract syntax, each worked out as the
//! constraint that derives it says.
//!
//! A derived property has no value of its own: the metamodel gives a
//! `derive...` constraint for it, in OCL, over what a model does hold --
//! `partDefinition = itemDefinition->selectByKind(PartDefinition)`,
//! `featureTarget = if chainingFeature->isEmpty() then self else
//! chainingFeature->last() endif`. What is here is those constraints read
//! over this crate's model: the ownership tree, the relationships name
//! resolution reified, and the memberships a document stands between an
//! owner and what it owns.
//!
//! Everything is derived from what the model holds, so a model that was
//! not resolved, or whose implied specializations were not written into
//! it, derives less -- `mayTimeVary` asks whether the owning type
//! specializes `Occurrences::Occurrence`, and a model without the library
//! does not say. That is the same answer the inheritance closures give:
//! what the model knows.
//!
//! Where the OCL selects by a metaclass, the metaclass is read off the
//! property's own type rather than off the constraint: `ownedInterface =
//! ownedUsage->selectByKind(ReferenceUsage)` is a slip of the pen, and the
//! property is typed `InterfaceUsage`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use super::*;

/// What a derivation asked for more than once worked out the first time.
#[derive(Default)]
pub(crate) struct Memo {
    types: RefCell<HashMap<ElementId, Rc<Vec<ElementId>>>>,
    supertypes: RefCell<HashMap<ElementId, Rc<HashSet<ElementId>>>>,
    /// The library elements a constraint names, by qualified name.
    named: RefCell<Option<HashMap<&'static str, ElementId>>>,
}

/// The derived properties this crate cannot always derive, and leaves
/// out of an element where it cannot (KerML 10.3, Table 13 note 4: "it is
/// also allowable for some values to be included for some derived
/// properties and not others").
///
/// `defaultFeaturingType` is derived as `deriveConnectorDefaultFeaturingType`
/// has it wherever the types that feature a connector's related features
/// are compared by specialization. Where one of them is a feature that
/// does not feature every related feature that way, `isCompatibleWith`
/// goes on to ask whether it redefines what the other redefines and
/// `canAccess` it -- which is not worked out here, so the property is left
/// out of that connector rather than written as an answer that may be
/// another's.
pub const UNDERIVED: [&str; 1] = ["defaultFeaturingType"];

/// The library functions an invocation may invoke and still be model-level
/// evaluable: those "listed as being model-level evaluable in Table 5 (in
/// 8.2.5.8.1) or Table 7 (in 8.2.5.8.2)" -- KerML 7.4.9.1.
const MODEL_LEVEL_FUNCTIONS: [&str; 35] = [
    "BaseFunctions::istype",
    "BaseFunctions::hastype",
    "BaseFunctions::'@'",
    "BaseFunctions::'@@'",
    "BaseFunctions::as",
    "BaseFunctions::meta",
    "BaseFunctions::'=='",
    "BaseFunctions::'!='",
    "BaseFunctions::'==='",
    "BaseFunctions::'!=='",
    "BaseFunctions::'#'",
    "BaseFunctions::','",
    "DataFunctions::xor",
    "DataFunctions::not",
    "DataFunctions::'|'",
    "DataFunctions::'&'",
    "DataFunctions::'<'",
    "DataFunctions::'>'",
    "DataFunctions::'<='",
    "DataFunctions::'>='",
    "DataFunctions::'+'",
    "DataFunctions::'-'",
    "DataFunctions::'*'",
    "DataFunctions::'/'",
    "DataFunctions::'%'",
    "DataFunctions::'^'",
    "DataFunctions::'..'",
    "ControlFunctions::'??'",
    "ControlFunctions::if",
    "ControlFunctions::or",
    "ControlFunctions::and",
    "ControlFunctions::implies",
    "ControlFunctions::'.'",
    "ControlFunctions::collect",
    "ControlFunctions::select",
];

/// The library functions an operator stands for that are not among
/// [`MODEL_LEVEL_FUNCTIONS`].
const OTHER_OPERATORS: [&str; 3] = [
    "BaseFunctions::'['",
    "BaseFunctions::all",
    "DataFunctions::'~'",
];

/// The library elements the constraints here name.
const NAMED: [&str; 6] = [
    "Occurrences::Occurrence",
    "Links::SelfLink",
    "Occurrences::HappensLink",
    "Actions::Action",
    "Base::Anything::self",
    "Occurrences::Occurrence::self",
];

impl Writing<'_> {
    fn kind(&self, id: ElementId) -> ElementKind {
        self.model.kind(id)
    }

    pub(crate) fn one(&self, id: Option<ElementId>) -> Json {
        id.map_or(Json::Null, |id| self.reference(&id))
    }

    /// `ids` as a property shaped as `meta` says holds them: those of the
    /// metaclass it is typed by, all of them or the first.
    fn fit(&self, meta: &sysml_model::FeatureMeta, ids: &[ElementId]) -> Json {
        let wanted = Self::class_of(meta);
        let mut fitting = ids.iter().copied().filter(|&id| self.kind(id).is_a(wanted));
        match meta.many {
            true => self.references(&fitting.collect::<Vec<_>>()),
            false => self.one(fitting.next()),
        }
    }

    /// The general end of a specialization, under whichever name its
    /// metaclass stores it.
    fn general(&self, specialization: ElementId) -> Option<ElementId> {
        [
            "superclassifier",
            "type",
            "redefinedFeature",
            "referencedFeature",
            "crossedFeature",
            "subsettedFeature",
            "general",
        ]
        .iter()
        .find_map(|end| match self.model.maybe(specialization, end) {
            Some(Value::Ref(general)) => Some(*general),
            _ => None,
        })
    }

    /// The relationships of a metaclass an element owns as its own.
    fn own(&self, id: ElementId, wanted: ElementKind) -> Vec<ElementId> {
        self.owned(id)
            .iter()
            .copied()
            .filter(|&child| self.kind(child).is_a(wanted) && !bridged(self.model, child))
            .collect()
    }

    /// `chainingFeature = ownedFeatureChaining.chainingFeature`.
    pub(crate) fn chain(&self, feature: ElementId) -> Vec<ElementId> {
        let steps: Vec<ElementId> = self
            .own(feature, ElementKind::FeatureChaining)
            .into_iter()
            .filter_map(|step| self.model.maybe(step, "chainingFeature")?.as_id())
            .collect();
        if !steps.is_empty() {
            return steps;
        }
        match self.model.maybe(feature, "chainingFeature") {
            Some(Value::RefList(chain)) => chain.clone(),
            Some(Value::Ref(only)) => vec![*only],
            _ => Vec::new(),
        }
    }

    /// `featureTarget = if chainingFeature->isEmpty() then self else
    /// chainingFeature->last() endif`.
    fn feature_target(&self, feature: ElementId) -> ElementId {
        self.chain(feature).last().copied().unwrap_or(feature)
    }

    /// `typingFeatures()`: "all subsetted Features, except from
    /// CrossSubsetting, and the last chainingFeature (if any)".
    fn typing_features(&self, feature: ElementId) -> Vec<ElementId> {
        let mut out: Vec<ElementId> = self
            .own(feature, ElementKind::Subsetting)
            .into_iter()
            .filter(|&it| !self.kind(it).is_a(ElementKind::CrossSubsetting))
            .filter_map(|it| self.general(it))
            .collect();
        if let Some(last) = self.chain(feature).last() {
            if !out.contains(last) {
                out.push(*last);
            }
        }
        out
    }

    /// `deriveFeatureType`: the types of the typings of the feature and
    /// of every feature it is typed through, less each one that another
    /// of them specializes.
    ///
    /// ```text
    /// type = let types : OrderedSet(Types) = OrderedSet{self}->
    ///         closure(typingFeatures()).typing.type->asOrderedSet() in
    ///     types->reject(t1 | types->exist(t2 | t2 <> t1 and t2.specializes(t1)))
    /// ```
    ///
    /// Read off the feature's own typings alone, `part b2 :> b;` had no
    /// type and no definition, where `b` is a `B`.
    pub(crate) fn types(&self, feature: ElementId) -> Rc<Vec<ElementId>> {
        if let Some(known) = self.memo.types.borrow().get(&feature) {
            return known.clone();
        }
        let mut through = vec![feature];
        let mut seen: HashSet<ElementId> = HashSet::from([feature]);
        let mut at = 0;
        while at < through.len() {
            for next in self.typing_features(through[at]) {
                if self.kind(next).is_a(ElementKind::Feature) && seen.insert(next) {
                    through.push(next);
                }
            }
            at += 1;
        }
        let mut all: Vec<ElementId> = Vec::new();
        for &it in &through {
            for typing in self.own(it, ElementKind::FeatureTyping) {
                if let Some(Value::Ref(ty)) = self.model.maybe(typing, "type") {
                    if !all.contains(ty) {
                        all.push(*ty);
                    }
                }
            }
        }
        let kept: Vec<ElementId> = all
            .iter()
            .copied()
            .filter(|&general| {
                !all.iter()
                    .any(|&other| other != general && self.specializes(other, general))
            })
            .collect();
        let kept = Rc::new(kept);
        self.memo.types.borrow_mut().insert(feature, kept.clone());
        kept
    }

    /// `allSupertypes()`: the type and everything its specializations
    /// reach, a feature's chaining target among them.
    fn all_supertypes(&self, ty: ElementId) -> Rc<HashSet<ElementId>> {
        if let Some(known) = self.memo.supertypes.borrow().get(&ty) {
            return known.clone();
        }
        let mut all = HashSet::from([ty]);
        let mut pending = vec![ty];
        while let Some(at) = pending.pop() {
            let mut next = self.closures.supertypes(at);
            if self.kind(at).is_a(ElementKind::Feature) {
                next.extend(self.chain(at).last());
            }
            for general in next {
                if all.insert(general) {
                    pending.push(general);
                }
            }
        }
        let all = Rc::new(all);
        self.memo.supertypes.borrow_mut().insert(ty, all.clone());
        all
    }

    /// `specializes(supertype)`.
    fn specializes(&self, ty: ElementId, general: ElementId) -> bool {
        self.all_supertypes(ty).contains(&general)
    }

    /// A library element a constraint names, where the model holds it.
    fn named(&self, qualified: &'static str) -> Option<ElementId> {
        if self.memo.named.borrow().is_none() {
            let found = self
                .qualified
                .iter()
                .filter_map(|(&id, name)| {
                    let wanted = NAMED
                        .iter()
                        .chain(MODEL_LEVEL_FUNCTIONS.iter())
                        .chain(OTHER_OPERATORS.iter())
                        .find(|it| **it == name)?;
                    Some((*wanted, id))
                })
                .collect();
            *self.memo.named.borrow_mut() = Some(found);
        }
        self.memo.named.borrow().as_ref()?.get(qualified).copied()
    }

    /// `specializesFromLibrary(name)`.
    fn specializes_named(&self, ty: ElementId, qualified: &'static str) -> bool {
        self.named(qualified)
            .is_some_and(|general| self.specializes(ty, general))
    }

    /// `owningType`: the type that owns the feature through a feature
    /// membership -- and not the one a multiplicity or a cross feature is
    /// merely a member of.
    pub(crate) fn owning_type(&self, feature: ElementId) -> Option<ElementId> {
        let owner = self.model.owner(feature)?;
        (bridged(self.model, feature)
            && self.kind(owner).is_a(ElementKind::Type)
            && sysml_model::membership_kind(self.model, feature)
                .is_a(ElementKind::FeatureMembership))
        .then_some(owner)
    }

    /// The members a type holds through memberships of a metaclass: the
    /// ones it owns, and where `inherited` the ones it inherits.
    fn through(&self, ty: ElementId, membership: ElementKind, inherited: bool) -> Vec<ElementId> {
        let held = |member: &ElementId| {
            bridged(self.model, *member)
                && sysml_model::membership_kind(self.model, *member).is_a(membership)
        };
        let mut out: Vec<ElementId> = self.owned(ty).iter().copied().filter(held).collect();
        if inherited && self.kind(ty).is_a(ElementKind::Type) {
            out.extend(self.closures.inherited(ty).iter().copied().filter(held));
        }
        out
    }

    /// `ownedMembership->reject(oclIsKindOf(FeatureMembership)).memberElement`.
    fn members_not_features(&self, namespace: ElementId) -> Vec<ElementId> {
        self.owned(namespace)
            .iter()
            .filter_map(|&child| {
                if self.kind(child) == ElementKind::Membership {
                    return self.model.maybe(child, "memberElement")?.as_id();
                }
                (bridged(self.model, child)
                    && !sysml_model::membership_kind(self.model, child)
                        .is_a(ElementKind::FeatureMembership))
                .then_some(child)
            })
            .collect()
    }

    /// The value expression of a feature's `FeatureValue`.
    fn value_of(&self, feature: ElementId) -> Option<ElementId> {
        let valuation = self
            .own(feature, ElementKind::FeatureValue)
            .into_iter()
            .next()?;
        related_to(self.model, valuation).into_iter().next()
    }

    /// `inputParameter(i)`, counted from one.
    fn input_parameter(&self, ty: ElementId, at: usize) -> Option<ElementId> {
        self.closures
            .directed(ty, &["in", "inout"])
            .get(at.checked_sub(1)?)
            .copied()
    }

    /// `argument(i)`: the value bound to the i-th input parameter.
    ///
    /// The notation writes some arguments as the parameter itself -- the
    /// sequence of `for i in (1, 2, 3)` is an owned expression -- and
    /// such a parameter is its own value.
    fn argument(&self, ty: ElementId, at: usize) -> Option<ElementId> {
        let parameter = self.input_parameter(ty, at)?;
        self.value_of(parameter).or_else(|| {
            self.kind(parameter)
                .is_a(ElementKind::Expression)
                .then_some(parameter)
        })
    }

    /// What a usage that may stand for another stands for, by the
    /// derivation `referencedConstraint`, `assertedConstraint`,
    /// `eventOccurrence` and their kin share:
    ///
    /// ```text
    /// let referencedFeature : Feature = referencedFeatureTarget() in
    /// if referencedFeature = null then self
    /// else if referencedFeature.oclIsKindOf(K) then referencedFeature
    /// else null endif endif
    /// ```
    ///
    /// A reference that did not resolve refers to nothing the model can
    /// name, which is not the same as referring to nothing: it is no
    /// reason to say the usage stands for itself.
    pub(crate) fn referenced_or_self(
        &self,
        usage: ElementId,
        wanted: ElementKind,
    ) -> Option<ElementId> {
        let referencing = self
            .own(usage, ElementKind::ReferenceSubsetting)
            .into_iter()
            .next();
        let referred = match referencing {
            None => usage,
            Some(referencing) => self.feature_target(self.general(referencing)?),
        };
        self.kind(referred).is_a(wanted).then_some(referred)
    }

    /// The metaclass a property is typed by.
    pub(crate) fn class_of(meta: &sysml_model::FeatureMeta) -> ElementKind {
        match meta.ty {
            FeatureType::Class(kind) => kind,
            _ => ElementKind::Element,
        }
    }

    /// `verifiedRequirement` of a verification case:
    ///
    /// ```text
    /// if objectiveRequirement = null then OrderedSet{}
    /// else objectiveRequirement.featureMembership->
    ///     selectByKind(RequirementVerificationMembership).
    ///     verifiedRequirement->asOrderedSet() endif
    /// ```
    ///
    /// where a membership's `verifiedRequirement` is its
    /// `referencedConstraint`, "which must be a RequirementUsage": the
    /// requirement its owned one refers to, or that one itself.
    fn verified_requirements(&self, case: ElementId) -> Vec<ElementId> {
        let objective = self
            .through(case, ElementKind::ObjectiveMembership, true)
            .into_iter()
            .next();
        let verifications = objective.into_iter().flat_map(|objective| {
            self.through(
                objective,
                ElementKind::RequirementVerificationMembership,
                true,
            )
        });
        // a set, in the order they are verified
        let mut seen = std::collections::HashSet::new();
        verifications
            .filter_map(|owned| self.referenced_or_self(owned, ElementKind::RequirementUsage))
            .filter(|&requirement| seen.insert(requirement))
            .collect()
    }

    /// `connectorEnd`, which redefines `endFeature`.
    fn ends(&self, ty: ElementId) -> Vec<ElementId> {
        self.closures
            .features(ty)
            .into_iter()
            .filter(|&feature| self.model.flag(feature, "isEnd"))
            .collect()
    }

    /// `relatedFeature = connectorEnd.ownedReferenceSubsetting->
    /// select(s | s <> null).subsettedFeature` -- and where no end says
    /// what it refers to, what the model stored for the connector.
    fn related_features(&self, connector: ElementId) -> Vec<ElementId> {
        let referred: Vec<ElementId> = self
            .ends(connector)
            .into_iter()
            .filter_map(|end| {
                let referencing = self
                    .own(end, ElementKind::ReferenceSubsetting)
                    .into_iter()
                    .next()?;
                self.general(referencing)
            })
            .collect();
        if !referred.is_empty() {
            return referred;
        }
        match self.model.maybe(connector, "relatedFeature") {
            Some(Value::RefList(related)) => related.clone(),
            _ => Vec::new(),
        }
    }

    /// `deriveConnectorDefaultFeaturingType`:
    ///
    /// ```text
    /// let commonFeaturingTypes : OrderedSet(Type) =
    ///     relatedFeature->closure(featuringType)->select(t |
    ///         relatedFeature->forAll(f | f.isFeaturedWithin(t))) in
    /// let nearestCommonFeaturingTypes : OrderedSet(Type) =
    ///     commonFeaturingTypes->reject(t1 |
    ///         commonFeaturingTypes->exists(t2 |
    ///             t2 <> t1 and t2->closure(featuringType)->contains(t1))) in
    /// if nearestCommonFeaturingTypes->isEmpty() then null
    /// else nearestCommonFeaturingTypes->first() endif
    /// ```
    ///
    /// `None` where the model cannot say (see [`UNDERIVED`]), and
    /// `Some(None)` where the answer is that there is none.
    fn default_featuring_type(&self, connector: ElementId) -> Option<Option<ElementId>> {
        let related = self.related_features(connector);
        let closure = |from: &[ElementId]| -> Vec<ElementId> {
            let mut all: Vec<ElementId> = Vec::new();
            let mut pending: Vec<ElementId> = from.to_vec();
            let mut at = 0;
            while at < pending.len() {
                let feature = pending[at];
                at += 1;
                if !self.kind(feature).is_a(ElementKind::Feature) {
                    continue;
                }
                for featuring in self.featuring_types(feature) {
                    if !all.contains(&featuring) {
                        all.push(featuring);
                        pending.push(featuring);
                    }
                }
            }
            all
        };
        let candidates = closure(&related);
        // `Feature::isCompatibleWith` has a second way to be compatible,
        // by what is redefined, which is not asked: a feature that does
        // not feature every related feature by specialization may do so
        // all the same
        let mut unsure: Vec<ElementId> = Vec::new();
        let common: Vec<ElementId> = candidates
            .iter()
            .copied()
            .filter(|&ty| {
                let within = related.iter().all(|&it| self.featured_within(it, ty));
                if !within && self.kind(ty).is_a(ElementKind::Feature) {
                    unsure.push(ty);
                }
                within
            })
            .collect();
        let nearest = common.iter().copied().find(|&far| {
            !common
                .iter()
                .any(|&near| near != far && closure(&[near]).contains(&far))
        });
        // which changes the answer only where such a feature would be the
        // nearer one, or the first: not where the answer features it
        let settled = match nearest {
            Some(nearest) => {
                let beyond = closure(&[nearest]);
                unsure.iter().all(|it| beyond.contains(it))
            }
            None => unsure.is_empty(),
        };
        settled.then_some(nearest)
    }

    /// `isFeaturedWithin(type)`, for a type that is given:
    ///
    /// ```text
    /// featuringType->forAll(f | type.isCompatibleWith(f)) or
    /// isVariable and type.specializes(owningType) or
    /// chainingFeature->notEmpty() and chainingFeature->first().isVariable and
    ///     type.specializes(chainingFeature->first().owningType)
    /// ```
    ///
    /// with `isCompatibleWith` read as `specializes`, which is all of it
    /// for a type that is no feature.
    fn featured_within(&self, feature: ElementId, ty: ElementId) -> bool {
        let variable = |feature: ElementId| match self.kind(feature).is_a(ElementKind::Usage) {
            true => self.may_time_vary(feature),
            false => self.model.flag(feature, "isVariable"),
        };
        let within_owner = |feature: ElementId| {
            variable(feature)
                && self
                    .owning_type(feature)
                    .is_some_and(|owner| self.specializes(ty, owner))
        };
        self.featuring_types(feature)
            .into_iter()
            .all(|featuring| self.specializes(ty, featuring))
            || within_owner(feature)
            || self
                .chain(feature)
                .first()
                .is_some_and(|&first| within_owner(first))
    }

    /// The expressions that bound a multiplicity range:
    /// `ownedMember->selectByKind(Expression)`.
    fn bounds(&self, range: ElementId) -> Vec<ElementId> {
        self.owned(range)
            .iter()
            .copied()
            .filter(|&it| bridged(self.model, it) && self.kind(it).is_a(ElementKind::Expression))
            .collect()
    }

    /// `instantiatedType()`: "the memberElement of the first
    /// ownedMembership that is not a FeatureMembership, which must be a
    /// Type" -- and for an operator, "the resolution of its operator from
    /// one of the packages BaseFunctions, DataFunctions, or
    /// ControlFunctions".
    fn instantiated_type(&self, expression: ElementId) -> Option<ElementId> {
        if self.kind(expression).is_a(ElementKind::OperatorExpression) {
            let operator = self.model.maybe(expression, "operator")?.as_str()?;
            let spelled = escaped_name(operator);
            return ["BaseFunctions", "DataFunctions", "ControlFunctions"]
                .iter()
                .find_map(|package| {
                    let wanted = format!("{package}::{spelled}");
                    let known = MODEL_LEVEL_FUNCTIONS
                        .iter()
                        .chain(OTHER_OPERATORS.iter())
                        .find(|it| **it == wanted)?;
                    self.named(known)
                });
        }
        let first = *self.members_not_features(expression).first()?;
        self.kind(first).is_a(ElementKind::Type).then_some(first)
    }

    /// `function`, which redefines `behavior`: the function the
    /// expression instantiates, or the one among its types.
    ///
    /// The instantiated one first: `a * b` is one of the `evaluations`
    /// by `checkExpressionSpecialization`, and so is typed by
    /// `Performances::Evaluation` as every expression is -- which is a
    /// function, and not the one it invokes.
    fn function_of(&self, expression: ElementId) -> Option<ElementId> {
        let instantiated = self
            .instantiated_type(expression)
            .filter(|&it| self.kind(it).is_a(ElementKind::Function));
        instantiated.or_else(|| {
            self.types(expression)
                .iter()
                .copied()
                .find(|&ty| self.kind(ty).is_a(ElementKind::Function))
        })
    }

    /// `argument`: "the value Expressions of the FeatureValues of its
    /// ownedFeatures" -- of the result's, for a constructor -- "in an
    /// order corresponding to the order of the input parameters of the
    /// instantiatedType that the ownedFeatures redefine", or of its
    /// features. One that redefines none of them follows those that do.
    fn arguments(&self, expression: ElementId) -> Vec<ElementId> {
        let constructs = self
            .kind(expression)
            .is_a(ElementKind::ConstructorExpression);
        let holder = match constructs {
            true => self.result_of(expression),
            false => Some(expression),
        };
        let mut handed: Vec<(ElementId, ElementId)> = holder
            .into_iter()
            .flat_map(|holder| self.closures.owned_features(holder))
            .filter(|&feature| {
                sysml_model::membership_kind(self.model, feature)
                    != ElementKind::ReturnParameterMembership
            })
            .filter_map(|feature| Some((feature, self.value_of(feature)?)))
            .collect();
        if handed.len() > 1 {
            if let Some(ty) = self.instantiated_type(expression) {
                let order = match constructs {
                    true => self.closures.features(ty),
                    false => self.closures.directed(ty, &["in", "inout"]),
                };
                handed.sort_by_key(|&(feature, _)| {
                    let redefined: Vec<ElementId> = self.closures.redefined_by(feature).collect();
                    order
                        .iter()
                        .position(|it| redefined.contains(it))
                        .unwrap_or(order.len())
                });
            }
        }
        handed.into_iter().map(|(_, value)| value).collect()
    }

    /// `result`: the first parameter held through a
    /// `ReturnParameterMembership`, owned or inherited.
    fn result_of(&self, ty: ElementId) -> Option<ElementId> {
        self.through(ty, ElementKind::ReturnParameterMembership, true)
            .into_iter()
            .next()
    }

    /// `modelLevelEvaluable(visited)`, for each kind of expression as
    /// KerML 8.3.4.8 states it. `None` where the model does not say: a
    /// feature reference whose referent did not resolve, an invocation of
    /// nothing it names.
    fn model_level_evaluable(
        &self,
        expression: ElementId,
        visited: &mut Vec<ElementId>,
    ) -> Option<bool> {
        let kind = self.kind(expression);
        if kind.is_a(ElementKind::LiteralExpression)
            || kind.is_a(ElementKind::NullExpression)
            || kind.is_a(ElementKind::MetadataAccessExpression)
        {
            return Some(true);
        }
        if kind.is_a(ElementKind::FeatureReferenceExpression) {
            let referent = self.referent_of(expression)?;
            if self.specializes_named(referent, "Base::Anything::self") {
                return Some(true);
            }
            if visited.contains(&referent) {
                return Some(false);
            }
            if self.kind(referent).is_a(ElementKind::Expression) {
                visited.push(referent);
                let evaluable = self.model_level_evaluable(referent, visited);
                visited.pop();
                if evaluable != Some(false) {
                    return evaluable;
                }
            }
            let metadata = self.owning_type(referent).is_some_and(|owner| {
                self.kind(owner).is_a(ElementKind::Metaclass)
                    || self.kind(owner).is_a(ElementKind::MetadataFeature)
            });
            if metadata {
                return Some(true);
            }
            if !self.featuring_types(referent).is_empty() {
                return Some(false);
            }
            return match self.value_of(referent) {
                None => Some(true),
                Some(value) => {
                    visited.push(referent);
                    let evaluable = self.model_level_evaluable(value, visited);
                    visited.pop();
                    evaluable
                }
            };
        }
        if kind.is_a(ElementKind::InstantiationExpression) {
            let mut all = Some(true);
            for argument in self.arguments(expression) {
                match self.model_level_evaluable(argument, visited) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => all = None,
                }
            }
            if kind.is_a(ElementKind::ConstructorExpression) {
                return all;
            }
            let function = self.function_of(expression)?;
            return match self.function_is_model_level(function) {
                false => Some(false),
                true => all,
            };
        }
        // "An Expression that is not otherwise specialized is model-level
        // evaluable if it has no (non-implied) ownedSpecializations and all
        // its ownedFeatures are either in parameters, the result parameter
        // or a result Expression owned via a ResultExpressionMembership.
        // The parameters must not have any ownedFeatures or a FeatureValue,
        // and the result Expression must be model-level evaluable."
        let specialized = self
            .own(expression, ElementKind::Specialization)
            .into_iter()
            .any(|it| !self.model.flag(it, "isImplied"));
        if specialized {
            return Some(false);
        }
        let mut all = Some(true);
        for feature in self.closures.owned_features(expression) {
            let through = sysml_model::membership_kind(self.model, feature);
            if through == ElementKind::ResultExpressionMembership {
                match self.model_level_evaluable(feature, visited) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => all = None,
                }
                continue;
            }
            let result = through == ElementKind::ReturnParameterMembership;
            let parameter = self
                .model
                .maybe(feature, "direction")
                .and_then(Value::as_str)
                == Some("in")
                || result;
            let bare = self.closures.owned_features(feature).is_empty()
                && self.value_of(feature).is_none();
            if !parameter || !(bare || result) {
                return Some(false);
            }
        }
        all
    }

    /// `Function::isModelLevelEvaluable`: "certain Functions from the
    /// Kernel Functions Library are considered to have
    /// isModelLevelEvaluable = true. For all other Functions it is false."
    fn function_is_model_level(&self, function: ElementId) -> bool {
        self.library.contains(&function)
            && self
                .qualified
                .get(&function)
                .is_some_and(|name| MODEL_LEVEL_FUNCTIONS.contains(&name.as_str()))
    }

    /// `referent`: what the model stored for the reference, or the
    /// member its first membership that is no parameter's names.
    fn referent_of(&self, expression: ElementId) -> Option<ElementId> {
        match self.model.maybe(expression, "referent") {
            Some(Value::Ref(referent)) => Some(*referent),
            _ => self
                .members_not_features(expression)
                .into_iter()
                .find(|&it| self.kind(it).is_a(ElementKind::Feature)),
        }
    }

    /// `mayTimeVary`:
    ///
    /// ```text
    /// owningType <> null and
    /// owningType.specializesFromLibrary('Occurrences::Occurrence') and
    /// not (isPortion or
    ///      specializesFromLibrary('Links::SelfLink') or
    ///      specializesFromLibrary('Occurrences::HappensLink') or
    ///      isComposite and specializesFromLibrary('Actions::Action'))
    /// ```
    fn may_time_vary(&self, usage: ElementId) -> bool {
        let Some(owner) = self.owning_type(usage) else {
            return false;
        };
        self.specializes_named(owner, "Occurrences::Occurrence")
            && !(self.model.flag(usage, "isPortion")
                || self.specializes_named(usage, "Links::SelfLink")
                || self.specializes_named(usage, "Occurrences::HappensLink")
                || self.model.flag(usage, "isComposite")
                    && self.specializes_named(usage, "Actions::Action"))
    }

    /// What a transition leaves: `sourceFeature().featureTarget`, where
    /// `sourceFeature()` is the member of the first owned membership that
    /// is not a feature membership -- and where the model holds the source
    /// only as the first end of the transition's succession, that.
    fn transition_source(&self, transition: ElementId) -> Option<ElementId> {
        let written = self
            .members_not_features(transition)
            .into_iter()
            // the succession it owns is no feature of it either, and is
            // not what it leaves
            .find(|&it| {
                let kind = self.kind(it);
                kind.is_a(ElementKind::Feature) && !kind.is_a(ElementKind::Succession)
            });
        let source = written.or_else(|| {
            let succession = self.transition_succession(transition)?;
            self.related_features(succession).first().copied()
        })?;
        Some(self.feature_target(source))
    }

    /// `succession = ownedMember->selectByKind(Succession)->at(1)`.
    fn transition_succession(&self, transition: ElementId) -> Option<ElementId> {
        self.owned(transition)
            .iter()
            .copied()
            .find(|&it| bridged(self.model, it) && self.kind(it).is_a(ElementKind::Succession))
    }

    /// A stored property the model holds a value for that a document
    /// derives all the same: what the builder stored is a part of the
    /// answer, or the answer for another metaclass.
    pub(crate) fn derive_over_stored(
        &self,
        id: ElementId,
        meta: &sysml_model::FeatureMeta,
    ) -> Option<Json> {
        let kind = self.kind(id);
        match meta.name {
            // the identifier the element is written under, which is the
            // one it holds wherever it holds one
            "elementId" => Some(self.uuid(id).to_string().into()),
            // `mayTimeVary` redefines `isVariable`: of a usage they are
            // one value under two names
            "isVariable" | "mayTimeVary" if kind.is_a(ElementKind::Usage) => {
                Some(self.may_time_vary(id).into())
            }
            // "A Usage parsed with isEnd = true for which mayTimeVary =
            // true must also have isConstant set to true, even though
            // this is not explicitly notated in the textual notation"
            // (the note under the grammar's `ValuePart`)
            "isConstant" if kind.is_a(ElementKind::Usage) && self.model.flag(id, "isEnd") => {
                Some((self.model.flag(id, "isConstant") || self.may_time_vary(id)).into())
            }
            // deriveMultiplicityRangeLowerBound, ...UpperBound, ...Bound:
            // one owned expression is the upper bound and two are both
            "lowerBound" | "upperBound" | "bound" if kind.is_a(ElementKind::MultiplicityRange) => {
                let bounds = self.bounds(id);
                let (lower, upper) = match bounds.as_slice() {
                    [] => (None, None),
                    [only] => (None, Some(*only)),
                    [lower, upper, ..] => (Some(*lower), Some(*upper)),
                };
                Some(match meta.name {
                    "lowerBound" => self.one(lower),
                    "upperBound" => self.one(upper),
                    _ => self.references(&lower.into_iter().chain(upper).collect::<Vec<_>>()),
                })
            }
            "relatedFeature" if kind.is_a(ElementKind::Connector) => {
                Some(self.references(&self.related_features(id)))
            }
            // what name resolution stored for these is what the notation
            // wrote after the keyword, which is the requirement's type
            // where it is declared in place: `satisfy requirement s : R`
            // satisfies `s`, and not `R`
            "satisfiedRequirement" if kind.is_a(ElementKind::SatisfyRequirementUsage) => {
                Some(self.one(self.referenced_or_self(id, Self::class_of(meta))))
            }
            "verifiedRequirement"
                if kind.is_a(ElementKind::VerificationCaseUsage)
                    || kind.is_a(ElementKind::VerificationCaseDefinition) =>
            {
                Some(self.fit(meta, &self.verified_requirements(id)))
            }
            _ => None,
        }
    }

    /// What a derived property holds, by the constraint that derives it.
    pub(crate) fn derive(&self, id: ElementId, meta: &sysml_model::FeatureMeta) -> Option<Json> {
        let kind = self.kind(id);
        let name = meta.name;
        let is = |ancestor: ElementKind| kind.is_a(ancestor);
        let usages = |features: Vec<ElementId>| -> Vec<ElementId> {
            features
                .into_iter()
                .filter(|&it| self.kind(it).is_a(ElementKind::Usage))
                .collect()
        };

        // -- Usage and Definition ------------------------------------
        if is(ElementKind::Usage) {
            // `definition` is the usage's types, and each `...Definition`
            // those of them its own metaclass asks for
            // (the individual one is those of them that are individuals)
            if name == "definition"
                || name.ends_with("Definition")
                    && !matches!(name, "owningDefinition" | "individualDefinition")
            {
                return Some(self.fit(meta, &self.types(id)));
            }
            match name {
                "owningDefinition" | "owningUsage" => {
                    let owner = self.owning_type(id).map(|it| [it]);
                    return Some(self.fit(meta, owner.as_ref().map_or(&[][..], |it| &it[..])));
                }
                // nestedUsage = ownedFeature->selectByKind(Usage), and
                // each `nested...` those of them of one metaclass
                _ if name.starts_with("nested") => {
                    return Some(self.fit(meta, &usages(self.closures.owned_features(id))));
                }
                _ => {}
            }
        }
        if is(ElementKind::Definition) {
            let own = ElementKind::Definition
                .own_features()
                .iter()
                .any(|it| it.name == name);
            if own && name.starts_with("owned") {
                return Some(self.fit(meta, &usages(self.closures.owned_features(id))));
            }
        }
        if is(ElementKind::Usage) || is(ElementKind::Definition) {
            match name {
                "usage" => return Some(self.fit(meta, &usages(self.closures.features(id)))),
                "directedUsage" => {
                    let directed = self.closures.directed(id, &["in", "out", "inout"]);
                    return Some(self.fit(meta, &usages(directed)));
                }
                // variantMembership = ownedMembership->selectByKind(VariantMembership)
                "variantMembership" => {
                    return Some(self.memberships(&self.through(
                        id,
                        ElementKind::VariantMembership,
                        false,
                    )))
                }
                // variant = variantMembership.ownedVariantUsage, which an
                // enumeration redefines as its `enumeratedValue`
                "variant" | "enumeratedValue" => {
                    return Some(self.fit(
                        meta,
                        &self.through(id, ElementKind::VariantMembership, false),
                    ))
                }
                // the usages of one metaclass a definition features:
                // `action = usage->selectByKind(ActionUsage)` and its kin
                "action" | "state" | "calculation" | "allocation" | "rendering" | "view"
                    if is(ElementKind::Definition) =>
                {
                    return Some(self.fit(meta, &usages(self.closures.features(id))));
                }
                _ => {}
            }
        }

        // -- cases and requirements ----------------------------------
        match name {
            // featureMembership->selectByKind(SubjectMembership) and its
            // kin: owned or inherited
            "subjectParameter" => {
                return Some(self.fit(
                    meta,
                    &self.through(id, ElementKind::SubjectMembership, true),
                ))
            }
            // `reqId` redefines `declaredShortName`
            "reqId" => {
                return Some(
                    self.model
                        .maybe(id, "declaredShortName")
                        .and_then(Value::as_str)
                        .map_or(Json::Null, Json::from),
                )
            }
            "actorParameter" => {
                return Some(self.fit(meta, &self.through(id, ElementKind::ActorMembership, true)))
            }
            "stakeholderParameter" => {
                return Some(self.fit(
                    meta,
                    &self.through(id, ElementKind::StakeholderMembership, true),
                ))
            }
            "objectiveRequirement" => {
                return Some(self.fit(
                    meta,
                    &self.through(id, ElementKind::ObjectiveMembership, true),
                ))
            }
            "framedConcern" => {
                return Some(self.fit(
                    meta,
                    &self.through(id, ElementKind::FramedConcernMembership, true),
                ))
            }
            // ownedFeatureMembership->
            //   selectByKind(RequirementConstraintMembership)->
            //   select(kind = RequirementConstraintKind::assumption).ownedConstraint
            "assumedConstraint" | "requiredConstraint" => {
                let assumed = name == "assumedConstraint";
                let constraints: Vec<ElementId> = self
                    .through(id, ElementKind::RequirementConstraintMembership, false)
                    .into_iter()
                    .filter(|&it| (self.model.member_role(it) == Some(Role::Assume)) == assumed)
                    .collect();
                return Some(self.fit(meta, &constraints));
            }
            // text = documentation.body
            "text"
                if is(ElementKind::RequirementUsage) || is(ElementKind::RequirementDefinition) =>
            {
                return Some(Json::Array(
                    self.owned(id)
                        .iter()
                        .filter(|&&it| self.kind(it).is_a(ElementKind::Documentation))
                        .filter_map(|&it| self.model.maybe(it, "body")?.as_str())
                        .map(Json::from)
                        .collect(),
                ))
            }
            "resultExpression" => {
                return Some(self.fit(
                    meta,
                    &self.through(id, ElementKind::ResultExpressionMembership, true),
                ))
            }
            // ownedUseCase->selectByKind(IncludeUseCaseUsage).useCaseIncluded
            "includedUseCase" => {
                let included: Vec<ElementId> = self
                    .closures
                    .owned_features(id)
                    .into_iter()
                    .filter(|&it| self.kind(it).is_a(ElementKind::IncludeUseCaseUsage))
                    .filter_map(|it| self.referenced_or_self(it, ElementKind::UseCaseUsage))
                    .collect();
                return Some(self.fit(meta, &included));
            }
            // ownedMembership->selectByKind(ElementFilterMembership).condition
            "viewCondition" | "filterCondition" => {
                let conditions: Vec<ElementId> = self
                    .owned(id)
                    .iter()
                    .copied()
                    .filter(|&it| self.kind(it).is_a(ElementKind::ElementFilterMembership))
                    .flat_map(|it| related_to(self.model, it))
                    .collect();
                return Some(self.fit(meta, &conditions));
            }
            // ownedRequirement->selectByKind(ViewpointUsage)->select(isComposite)
            "satisfiedViewpoint" => {
                let satisfied: Vec<ElementId> = self
                    .closures
                    .owned_features(id)
                    .into_iter()
                    .filter(|&it| self.model.flag(it, "isComposite"))
                    .collect();
                return Some(self.fit(meta, &satisfied));
            }
            // featureMembership->selectByKind(ViewRenderingMembership)->
            //   first().referencedRendering
            "viewRendering" => {
                let rendering: Vec<ElementId> = self
                    .through(id, ElementKind::ViewRenderingMembership, true)
                    .into_iter()
                    .take(1)
                    .filter_map(|it| self.referenced_or_self(it, ElementKind::RenderingUsage))
                    .collect();
                return Some(self.fit(meta, &rendering));
            }
            // framedConcern.featureMembership->
            //   selectByKind(StakeholderMembership).ownedStakeholderParameter
            "viewpointStakeholder" => {
                let stakeholders: Vec<ElementId> = self
                    .through(id, ElementKind::FramedConcernMembership, true)
                    .into_iter()
                    .flat_map(|concern| {
                        self.through(concern, ElementKind::StakeholderMembership, true)
                    })
                    .collect();
                return Some(self.fit(meta, &stakeholders));
            }
            // what the view's `expose`s bring in, which is the resolver's
            // to say
            "exposedElement" => {
                let exposed = self.extras.imported.get(&id).map_or(&[][..], Vec::as_slice);
                return Some(self.fit(meta, exposed));
            }
            _ => {}
        }

        // -- states and transitions ----------------------------------
        match name {
            "entryAction" | "doAction" | "exitAction" => {
                let role = match name {
                    "entryAction" => Role::Entry,
                    "doAction" => Role::Do,
                    _ => Role::Exit,
                };
                let actions: Vec<ElementId> = self
                    .through(id, ElementKind::StateSubactionMembership, false)
                    .into_iter()
                    .filter(|&it| self.model.member_role(it) == Some(role))
                    .collect();
                return Some(self.fit(meta, &actions));
            }
            // what a transition is triggered by, guarded by and does is
            // what the model stored as each; a transition that stored
            // none has none
            "triggerAction" | "guardExpression" | "effectAction"
                if is(ElementKind::TransitionUsage) =>
            {
                return Some(Json::Array(Vec::new()))
            }
            // the binding among its members that binds the subject, and
            // what that binds it to
            "satisfyingFeature" => {
                let subject = self
                    .through(id, ElementKind::SubjectMembership, true)
                    .into_iter()
                    .next();
                let satisfying = subject.and_then(|subject| {
                    self.owned(id)
                        .iter()
                        .copied()
                        .filter(|&it| self.kind(it).is_a(ElementKind::BindingConnector))
                        .map(|binding| self.related_features(binding))
                        .find(|related| related.contains(&subject))?
                        .into_iter()
                        .find(|&it| it != subject)
                });
                return Some(self.one(satisfying));
            }
            "source" if is(ElementKind::TransitionUsage) => {
                let source = self.transition_source(id).map(|it| [it]);
                return Some(self.fit(meta, source.as_ref().map_or(&[][..], |it| &it[..])));
            }
            "succession" if is(ElementKind::TransitionUsage) => {
                return Some(self.one(self.transition_succession(id)))
            }
            // succession.targetFeature->first().featureTarget
            "target" if is(ElementKind::TransitionUsage) => {
                let target: Vec<ElementId> = self
                    .transition_succession(id)
                    .and_then(|it| self.related_features(it).get(1).copied())
                    .map(|it| self.feature_target(it))
                    .into_iter()
                    .collect();
                return Some(self.fit(meta, &target));
            }
            _ => {}
        }

        // -- action usages -------------------------------------------
        if is(ElementKind::ActionUsage) {
            let argument = |at: usize| Some(self.one(self.argument(id, at)));
            let parameter = |at: usize| {
                let parameter = self.input_parameter(id, at).map(|it| [it]);
                Some(self.fit(meta, parameter.as_ref().map_or(&[][..], |it| &it[..])))
            };
            let accept = is(ElementKind::AcceptActionUsage);
            let send = is(ElementKind::SendActionUsage);
            match name {
                // payloadParameter = parameter->first()
                "payloadParameter" if accept => {
                    let first = self.closures.directed(id, &["in", "out", "inout"]);
                    return Some(self.one(first.first().copied()));
                }
                "payloadArgument" => return argument(1),
                "receiverArgument" if accept => return argument(2),
                "senderArgument" if send => return argument(2),
                "receiverArgument" if send => return argument(3),
                "targetArgument" | "seqArgument" | "terminatedOccurrenceArgument" => {
                    return argument(1)
                }
                "valueExpression" => return argument(2),
                "ifArgument" | "whileArgument" => return parameter(1),
                "thenAction" | "bodyAction" => return parameter(2),
                "elseAction" | "untilArgument" => return parameter(3),
                // the first owned membership that is not a feature
                // membership names what is assigned to
                "referent" if is(ElementKind::AssignmentActionUsage) => {
                    let referent = self
                        .members_not_features(id)
                        .into_iter()
                        .find(|&it| self.kind(it).is_a(ElementKind::Feature));
                    return Some(self.one(referent));
                }
                // ownedFeature->first(), where that is a reference usage
                "loopVariable" => {
                    let first = self
                        .closures
                        .owned_features(id)
                        .into_iter()
                        .next()
                        .map(|it| [it]);
                    return Some(self.fit(meta, first.as_ref().map_or(&[][..], |it| &it[..])));
                }
                _ => {}
            }
        }
        // `eventOccurrence = if referencedFeatureTarget() = null then self
        // else ...`, and the same of what an action performs, a state
        // exhibits, a use case includes and a constraint asserts
        if matches!(
            name,
            "eventOccurrence"
                | "performedAction"
                | "exhibitedState"
                | "useCaseIncluded"
                | "assertedConstraint"
                | "satisfiedRequirement"
        ) && is(ElementKind::Usage)
        {
            return Some(self.one(self.referenced_or_self(id, Self::class_of(meta))));
        }

        // -- ports -----------------------------------------------------
        match name {
            // the port definition a conjugated one is a member of
            "originalPortDefinition" if is(ElementKind::ConjugatedPortDefinition) => {
                return Some(self.one(self.model.owner(id)))
            }
            "ownedPortConjugator" => {
                return Some(
                    self.one(
                        self.own(id, ElementKind::PortConjugation)
                            .into_iter()
                            .next(),
                    ),
                )
            }
            // ownedMember->selectByKind(ConjugatedPortDefinition)->first()
            "conjugatedPortDefinition" if is(ElementKind::PortDefinition) => {
                let conjugated: Vec<ElementId> = self
                    .owned(id)
                    .iter()
                    .copied()
                    .filter(|&it| bridged(self.model, it))
                    .collect();
                return Some(self.fit(meta, &conjugated));
            }
            "conjugatedPortDefinition" if is(ElementKind::PortConjugation) => {
                return Some(self.one(self.model.owner(id).filter(|_| !bridged(self.model, id))))
            }
            // portDefinition = conjugatedPortDefinition.originalPortDefinition
            "portDefinition" if is(ElementKind::ConjugatedPortTyping) => {
                let conjugated = ["conjugatedPortDefinition", "type"]
                    .iter()
                    .find_map(|end| self.model.maybe(id, end)?.as_id());
                return Some(self.one(conjugated.and_then(|it| self.model.owner(it))));
            }
            _ => {}
        }

        // -- connectors, associations and flows ----------------------
        if is(ElementKind::Connector) {
            match name {
                "connectorEnd" | "flowEnd" => return Some(self.fit(meta, &self.ends(id))),
                "defaultFeaturingType" => {
                    return self.default_featuring_type(id).map(|it| self.one(it))
                }
                // sourceFeature = relatedFeature->first(), and the rest
                // are the targets
                "sourceFeature" => {
                    return Some(self.one(self.related_features(id).first().copied()))
                }
                "targetFeature" => {
                    let related = self.related_features(id);
                    return Some(self.references(related.get(1..).unwrap_or(&[])));
                }
                // association redefines type
                "association" | "interaction" => return Some(self.fit(meta, &self.types(id))),
                // ownedFeature->selectByKind(PayloadFeature)->first()
                "payloadFeature" => return Some(self.fit(meta, &self.closures.owned_features(id))),
                // payloadType = payloadFeature.type
                "payloadType" => {
                    let types: Vec<ElementId> = self
                        .closures
                        .owned_features(id)
                        .into_iter()
                        .find(|&it| self.kind(it).is_a(ElementKind::PayloadFeature))
                        .map(|it| self.types(it).to_vec())
                        .unwrap_or_default();
                    return Some(self.fit(meta, &types));
                }
                // connectorEnd->at(n).ownedFeature->first()
                "sourceOutputFeature" | "targetInputFeature" => {
                    let at = usize::from(name == "targetInputFeature");
                    let carried = self
                        .ends(id)
                        .get(at)
                        .and_then(|&end| self.closures.owned_features(end).into_iter().next());
                    return Some(self.one(carried));
                }
                _ => {}
            }
        }
        if is(ElementKind::Association) {
            // relatedType = associationEnd.type
            let related = || -> Vec<ElementId> {
                self.ends(id)
                    .into_iter()
                    .flat_map(|end| self.types(end).to_vec())
                    .collect()
            };
            match name {
                "associationEnd" | "connectionEnd" | "interfaceEnd" | "flowEnd" => {
                    return Some(self.fit(meta, &self.ends(id)))
                }
                "relatedType" => return Some(self.references(&related())),
                "sourceType" => return Some(self.one(related().first().copied())),
                "targetType" => {
                    let related = related();
                    return Some(self.references(related.get(1..).unwrap_or(&[])));
                }
                _ => {}
            }
        }

        // -- features --------------------------------------------------
        if is(ElementKind::Feature) {
            match name {
                "featureTarget" => return Some(self.reference(&self.feature_target(id))),
                // the type an end is a feature of
                "endOwningType" => {
                    return Some(
                        self.one(
                            self.owning_type(id)
                                .filter(|_| self.model.flag(id, "isEnd")),
                        ),
                    )
                }
                "chainingFeature" => return Some(self.references(&self.chain(id))),
                "ownedCrossSubsetting" => {
                    return Some(
                        self.one(
                            self.own(id, ElementKind::CrossSubsetting)
                                .into_iter()
                                .next(),
                        ),
                    )
                }
                // ownedCrossSubsetting.crossedFeature.chainingFeature->at(2)
                "crossFeature" => {
                    let crossed = self
                        .own(id, ElementKind::CrossSubsetting)
                        .into_iter()
                        .next()
                        .and_then(|it| self.general(it))
                        .and_then(|it| self.chain(it).get(1).copied());
                    return Some(self.one(crossed));
                }
                "ownedFeatureInverting" => {
                    let inverting: Vec<ElementId> = self
                        .own(id, ElementKind::FeatureInverting)
                        .into_iter()
                        .filter(|&it| {
                            !matches!(self.model.maybe(it, "featureInverted"),
                                Some(Value::Ref(inverted)) if *inverted != id)
                        })
                        .collect();
                    return Some(self.references(&inverting));
                }
                "ownedTypeFeaturing" => {
                    let featuring: Vec<ElementId> = self
                        .own(id, ElementKind::TypeFeaturing)
                        .into_iter()
                        .filter(|&it| {
                            !matches!(self.model.maybe(it, "featureOfType"),
                                Some(Value::Ref(featured)) if *featured != id)
                        })
                        .collect();
                    return Some(self.references(&featuring));
                }
                // behavior = type->selectByKind(Behavior)
                "behavior" => return Some(self.fit(meta, &self.types(id))),
                // metaclass = type->selectByKind(Metaclass)->first()
                "metaclass" => return Some(self.fit(meta, &self.types(id))),
                // occurrenceDefinition->select(isIndividual)->first()
                "individualDefinition" => {
                    let individual: Vec<ElementId> = self
                        .types(id)
                        .iter()
                        .copied()
                        .filter(|&it| self.model.flag(it, "isIndividual"))
                        .collect();
                    return Some(self.fit(meta, &individual));
                }
                _ => {}
            }
        }

        // -- types -----------------------------------------------------
        if is(ElementKind::Type) {
            match name {
                // ownedFeatureMembership->union(
                //   inheritedMembership->selectByKind(FeatureMembership))
                "featureMembership" | "ownedFeatureMembership" => {
                    return Some(self.memberships(&self.through(
                        id,
                        ElementKind::FeatureMembership,
                        name == "featureMembership",
                    )))
                }
                "ownedConjugator" => {
                    return Some(
                        self.one(self.own(id, ElementKind::Conjugation).into_iter().next()),
                    )
                }
                "isConjugated" => {
                    return Some((!self.own(id, ElementKind::Conjugation).is_empty()).into())
                }
                "ownedDisjoining" => {
                    return Some(self.references(&self.own(id, ElementKind::Disjoining)))
                }
                "ownedUnioning" => {
                    return Some(self.references(&self.own(id, ElementKind::Unioning)))
                }
                "ownedIntersecting" => {
                    return Some(self.references(&self.own(id, ElementKind::Intersecting)))
                }
                "ownedDifferencing" => {
                    return Some(self.references(&self.own(id, ElementKind::Differencing)))
                }
                // unioningType = ownedUnioning.unioningType, and so on
                "unioningType" | "intersectingType" | "differencingType" => {
                    let through = match name {
                        "unioningType" => ElementKind::Unioning,
                        "intersectingType" => ElementKind::Intersecting,
                        _ => ElementKind::Differencing,
                    };
                    let types: Vec<ElementId> = self
                        .own(id, through)
                        .into_iter()
                        .filter_map(|it| self.model.maybe(it, name)?.as_id())
                        .collect();
                    return Some(self.references(&types));
                }
                // ownedMember->selectByKind(Multiplicity)->first()
                "multiplicity" => {
                    let multiplicity = self.owned(id).iter().copied().find(|&it| {
                        bridged(self.model, it) && self.kind(it).is_a(ElementKind::Multiplicity)
                    });
                    return Some(self.one(multiplicity));
                }
                // step = feature->selectByKind(Step), and the expressions
                // among them
                "step" | "expression" if is(ElementKind::Behavior) => {
                    return Some(self.fit(meta, &self.closures.features(id)))
                }
                "result" if is(ElementKind::Function) || is(ElementKind::Expression) => {
                    return Some(self.one(self.result_of(id)))
                }
                "isModelLevelEvaluable" if is(ElementKind::Function) => {
                    return Some(self.function_is_model_level(id).into())
                }
                _ => {}
            }
        }

        // -- expressions ---------------------------------------------
        if is(ElementKind::Expression) {
            match name {
                "function" | "predicate" => return Some(self.one(self.function_of(id))),
                "isModelLevelEvaluable" => {
                    return self
                        .model_level_evaluable(id, &mut Vec::new())
                        .map(Json::from)
                }
                "instantiatedType" => return Some(self.one(self.instantiated_type(id))),
                "argument" if is(ElementKind::InstantiationExpression) => {
                    return Some(self.references(&self.arguments(id)))
                }
                "referent" if is(ElementKind::FeatureReferenceExpression) => {
                    return Some(self.one(self.referent_of(id)))
                }
                // the member of the first membership that is no
                // parameter's
                "targetFeature" if is(ElementKind::FeatureChainExpression) => {
                    let target = self
                        .members_not_features(id)
                        .into_iter()
                        .find(|&it| self.kind(it).is_a(ElementKind::Feature));
                    return Some(self.one(target));
                }
                "referencedElement" => {
                    return Some(self.one(self.members_not_features(id).into_iter().next()))
                }
                _ => {}
            }
        }

        // -- annotations -----------------------------------------------
        match name {
            // an element's own annotations are the ones it is annotated
            // by; an annotating element's are the ones it annotates with
            "ownedAnnotation" => {
                return Some(match is(ElementKind::AnnotatingElement) {
                    true => Json::Array(Vec::new()),
                    false => self.references(&self.own(id, ElementKind::Annotation)),
                })
            }
            "owningAnnotatingRelationship" if is(ElementKind::AnnotatingElement) => {
                let owning = self
                    .model
                    .owner(id)
                    .filter(|&owner| self.kind(owner).is_a(ElementKind::Annotation));
                return Some(self.one(owning));
            }
            // documentedElement redefines annotatedElement and subsets owner
            "documentedElement" | "representedElement" => {
                return Some(self.one(self.spec_owner(id)))
            }
            // the expression a filter membership owns
            "condition" if is(ElementKind::ElementFilterMembership) => {
                return Some(self.one(related_to(self.model, id).into_iter().next()))
            }
            // memberElementId = memberElement.elementId
            "memberElementId" if is(ElementKind::Membership) => {
                let member = self.model.maybe(id, "memberElement").and_then(Value::as_id);
                return Some(member.map_or(Json::Null, |it| self.uuid(it).to_string().into()));
            }
            _ => {}
        }
        None
    }
}
