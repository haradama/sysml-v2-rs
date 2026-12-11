//! The specification's well-formedness constraints, evaluated.
//!
//! [`sysml_model::RULES`] states them in OCL and this crate's own reader
//! parses it; this runs them over a resolved model and says which do not
//! hold.
//!
//! **Three answers, not two.** The abstract syntax the constraints
//! navigate is larger than the model this toolchain builds: a rule may
//! reach for `operator` or `result`, which the builder does not
//! materialise. Answering `false` there would report a violation the
//! model never had, and answering `true` would say a model is sound
//! when nothing looked. So an unanswerable navigation is *unknown*,
//! anything it touches becomes unknown in turn, and a rule that comes
//! out unknown is reported as *not evaluated* rather than as either.
//! What can be checked is checked; what cannot is named.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use sysml_model::{ElementId, ElementKind, Role, Value};

use crate::ocl::{self, Expr, Op};
use crate::Workspace;

/// How each derived property is worked out, by the metaclass it belongs
/// to and the name it answers to.
///
/// The metamodel states these in OCL beside the constraints, so a
/// derived property is answered by evaluating what the specification
/// says it is rather than by a second account of it written here.
/// Parsed once: there are many of them and they are asked for constantly.
fn derivations() -> &'static [(ElementKind, String, Expr)] {
    static PARSED: OnceLock<Vec<(ElementKind, String, Expr)>> = OnceLock::new();
    PARSED.get_or_init(|| {
        let mut out = Vec::new();
        for rule in sysml_model::DERIVATIONS {
            // `property = expression` names what it derives; where the
            // metamodel wrote the expression alone, the rule's own name
            // does -- `deriveInvocationExpressionArgument` after the
            // metaclass is `argument`.
            let ocl = closed(rule.name, rule.ocl);
            let (name, body) = match assignment(&ocl) {
                Some((name, body)) => (name.to_string(), body),
                None => (named_after(rule), ocl.as_ref()),
            };
            if let Ok(expr) = ocl::parse(body) {
                out.push((rule.metaclass, name, expr));
            }
        }
        out
    })
}

/// `property = expression` split in two, where the body is of that
/// shape. A question about the text rather than about what it parses
/// to: the metamodel writes the property first, and `a <= b` has an `=`
/// in it without anything before it being a property.
fn assignment(ocl: &str) -> Option<(&str, &str)> {
    let (head, body) = ocl.split_once('=')?;
    let name = head.trim();
    let named = !name.is_empty() && name.chars().all(|it| it.is_alphanumeric() || it == '_');
    named.then_some((name, body))
}

/// What each operation of the abstract syntax answers, by the metaclass
/// it belongs to and the name it is called by.
///
/// A constraint calls `inputParameters()` as readily as it navigates a
/// property, and the metamodel defines the operation in the same OCL.
/// Parsed once, beside the derivations and for the same reason.
fn operations() -> &'static [Defined] {
    static PARSED: OnceLock<Vec<Defined>> = OnceLock::new();
    PARSED.get_or_init(|| {
        sysml_model::OPERATIONS
            .iter()
            .filter_map(|operation| {
                Some(Defined {
                    of: operation.metaclass,
                    called: operation.name,
                    parameters: operation.parameters,
                    body: ocl::parse(&closed(operation.name, operation.ocl)).ok()?,
                })
            })
            .collect()
    })
}

/// Every constraint that is asked of a model, read: the specification's
/// and the rows of [`TYPINGS`], each with its expression, or with why it
/// is not run.
///
/// Which constraints there are and what each says does not depend on the
/// model they are asked of, so they are read once, beside the derivations
/// and the operations they call, and not on every check.
fn constraints() -> &'static [Constraint] {
    static PARSED: OnceLock<Vec<Constraint>> = OnceLock::new();
    PARSED.get_or_init(|| {
        sysml_model::RULES
            .iter()
            .chain(TYPINGS)
            .map(|rule| {
                let defect = MISWRITTEN.iter().find(|(name, _)| *name == rule.name);
                // Every constraint the specification states can be read
                // once `closed` has repaired the one it writes with a word
                // that is no operator, and
                // `every_constraint_the_specification_states_parses_but_its_own_one_defect`
                // holds it so. What is left unread is what is left unrun,
                // which is what `MISWRITTEN` names.
                let expr = defect.is_none().then(|| {
                    ocl::parse(&closed(rule.name, rule.ocl)).expect("every constraint can be read")
                });
                (rule, expr, defect.map(|&(_, why)| why))
            })
            .collect()
    })
}

/// A constraint, what it says where it is run, and why where it is not.
type Constraint = (
    &'static sysml_model::Rule,
    Option<Expr>,
    Option<&'static str>,
);

/// One operation of the abstract syntax, read.
struct Defined {
    of: ElementKind,
    called: &'static str,
    parameters: &'static [&'static str],
    body: Expr,
}

/// The names a usage gives to what it is typed by.
///
/// `Usage::definition` and the narrower names that stand beside it, one
/// per kind of usage. `ItemUsage::itemDefinition` is left out: the
/// metamodel states that one in OCL, and what it says is not quite this
/// -- the structures among the occurrence definitions.
const TYPED_BY: [&str; 5] = [
    "actionDefinition",
    "definition",
    "occurrenceDefinition",
    "partDefinition",
    "portDefinition",
];

/// The names a membership metaclass gives to the one thing it owns.
///
/// `SubjectMembership::ownedSubjectParameter`,
/// `StateSubactionMembership::action` and their kin: each is the member,
/// under whichever name the metaclass declares. Their `referenced`
/// counterparts name something the membership does not own, and are left
/// alone.
///
/// `ParameterMembership::ownedMemberParameter` is among them because an
/// expression is built as the tree of parameters the specification
/// counts. Were it kept as text, reading it as the member would make
/// `result` a definite nothing rather than an unanswered question, and a
/// sound corpus would be reported as violations. Some of the constraints
/// this name reaches are refused for reasons of their own.
const OWNED_MEMBER: [&str; 14] = [
    "action",
    "condition",
    "ownedMemberParameter",
    "ownedActorParameter",
    "ownedConcern",
    "ownedConstraint",
    "ownedObjectiveRequirement",
    "ownedRendering",
    "ownedRequirement",
    "ownedResultExpression",
    "ownedStakeholderParameter",
    "ownedSubjectParameter",
    "ownedVariantUsage",
    "transitionFeature",
];

/// Flags this toolchain writes wherever they hold, beyond the ones the
/// builder reads off a keyword.
///
/// Name resolution writes every specialization the semantic libraries
/// imply, marking the relationship and the element that has one. So a
/// relationship carrying neither is one nothing implied, which is what
/// the metamodel declares the default to be.
///
/// `isDefault` and `isInitial` are the builder's and are written the
/// same way: `FeatureValue = ( '=' | isInitial ?= ':=' | isDefault ?=
/// 'default' ( '=' | isInitial ?= ':=' )? )`, each set where the token
/// is and left alone where it is not. Read as not built, no value was
/// ever known not to be a default, and
/// `validateFeatureValueOverriding` was answered of nothing.
const WRITTEN_FLAGS: [&str; 4] = ["isImplied", "isImpliedIncluded", "isDefault", "isInitial"];

/// Where the specification's own OCL names something it does not declare,
/// and what it plainly means.
///
/// `Type::inheritableMemberships` takes `excludedTypes` and its body reads
/// `excludedType`. There is no other reading: no metaclass has a property
/// of that name and the operation has no other parameter. Twenty
/// constraints reach inherited memberships through it, so the choice is
/// between reading what it means and answering none of them.
///
/// `validateAssertConstraintUsageReference` calls
/// `referencedFeaureTarget()`, which the metamodel does not declare. Its
/// two siblings in the same file, and the second call in this one, write
/// `referencedFeatureTarget()`. `ControlNode::multiplicityHasBounds` calls
/// `oclisKindOf`, spelt `oclIsKindOf` everywhere else and twice in the
/// body that misspells it once. `deriveFeatureType` calls `exist(` where
/// OCL spells it `exists`.
///
/// `deriveMetadataFeatureMetaclass` binds `metaclassTypes` and reads
/// `metaClassTypes`; `validateRedefinitionFeaturingTypes` binds
/// `redefinedFeaturingTypes` and reads `redefinedFeaturingType`;
/// `InstantiationExpression::instantiatedType` binds `members` and reads
/// `typeMembers`. Nothing binds the name any of them reads.
/// `Feature::isCompatibleWith(otherType)` reads `supertype`, which nothing
/// binds either -- the pilot implementation writes that guard as
/// `supertype instanceof Feature`, of the other type.
///
/// Five more came of scanning every identifier the generated OCL writes
/// and keeping those no metaclass declares, no operation answers to and
/// nothing binds. Each is written correctly beside the slip:
/// `deriveRequirementConstraintMembershipReferencedConstraint` binds
/// `referencedFeature` and reads `refrencedFeature` back;
/// `Namespace::resolveLocal` guards on `owningNamespace` and recurses
/// through `owningNamspace`; `featureMembersip` and `featureMemberhsip`
/// are two manglings of `featureMembership`; `Feature::modelLevelEvaluable`
/// calls `isOclKindOf`.
///
/// `ControlNode::multiplicityHasBounds` calls `allSuperTypes()` of a
/// multiplicity that is no range, and the operation `Type` declares is
/// `allSupertypes()`. It is the branch an end's multiplicity takes: the
/// one SysML gives an end unwritten has no bounds of its own and subsets
/// `Base::exactlyOne`, which is where the bounds are.
///
/// This is not the same as [`MISWRITTEN`]: those say something other than
/// the constraint's own words, and running them would report a sound model
/// as violating. Each of these is read as meant where the body calls it,
/// which is the only place a name belonging to nothing can appear.
const MISSPELLED: [(&str, &str); 14] = [
    ("excludedType", "excludedTypes"),
    ("allSuperTypes", "allSupertypes"),
    ("referencedFeaureTarget", "referencedFeatureTarget"),
    ("oclisKindOf", "oclIsKindOf"),
    ("exist", "exists"),
    ("metaClassTypes", "metaclassTypes"),
    ("redefinedFeaturingType", "redefinedFeaturingTypes"),
    ("typeMembers", "members"),
    ("supertype", "otherType"),
    ("refrencedFeature", "referencedFeature"),
    ("featureMembersip", "featureMembership"),
    ("featureMemberhsip", "featureMembership"),
    ("owningNamspace", "owningNamespace"),
    ("isOclKindOf", "oclIsKindOf"),
];

/// Metaclasses the specification's OCL names and neither metamodel has.
///
/// A name that stands for no metaclass cannot be answered, and a question
/// that cannot be answered is not false: each of these silently turns a
/// constraint into one that holds of whatever it is asked about.
/// `validateSubjectMembershipOwningType` was answered eighteen times over
/// the corpus and could not have been false in any of them.
///
/// All six read one way only, and each is written correctly in the words
/// beside it. `Feature::modelLevelEvaluable` reads `MetaClass` where the
/// metaclass is `Metaclass` -- spelt that way nineteen times elsewhere --
/// and its call is spelt `isOclKindOf`, so the name was never looked up at
/// all. The subject membership's owning types are "a RequirementDefinition,
/// RequirementUsage, CaseDefinition, or CaseUsage", the second written
/// `RequiremenCaseRequirementDefinition`. The stakeholder parameter is
/// spelt `StakholderMembership` and `AStakholderMembership`.
/// `LoopActionUsage::bodyAction` is declared an `ActionUsage` and read as
/// an `Action`; `Usage::nestedFlow` is declared a `FlowUsage` and read as
/// a `FlowConnectionUsage`, what that metaclass was called before it was
/// renamed.
///
/// Kept apart from the names above because they are looked up somewhere
/// else: `Action` is an ordinary enough word that repairing it wherever a
/// body binds one would be a much broader claim.
const MISNAMED: [(&str, &str); 6] = [
    ("RequiremenCaseRequirementDefinition", "RequirementUsage"),
    ("StakholderMembership", "StakeholderMembership"),
    ("AStakholderMembership", "StakeholderMembership"),
    ("Action", "ActionUsage"),
    ("FlowConnectionUsage", "FlowUsage"),
    ("MetaClass", "Metaclass"),
];

/// Where the specification's own OCL does not close what it opens, and the
/// one place the closing can go.
///
/// `deriveFeatureCrossFeature` writes two `if`s and one `endif`:
///
/// ```text
/// crossFeature =
///     if ownedCrossSubsetting = null then null
///     else
///         let chainingFeatures : Sequence(Feature) =
///             ownedCrossSubsetting.crossedFeature.chainingFeature in
///         if chainingFeatures->size() < 2 then null
///         else chainingFeatures->at(2)
///     endif
/// ```
///
/// A `let` runs to the end of what follows it, so the inner `if` is the
/// whole of the outer one's `else` and the single `endif` can only close
/// the inner. The grammar leaves one position for the other, not a choice.
///
/// `validateFeatureEndNoDirection` is written `isEnd implied direction =
/// null`, and `implied` is no OCL operator. Choosing one would be choosing
/// among readings rather than closing a bracket, so it was left unread
/// until the pilot implementation said which: `checkFeature` writes `if
/// (f.isEnd && f.direction !== null) error(...)`, which is `implies`.
///
/// `Type::multiplicities` closes its `closure(` after the `else` of the
/// `if` inside it. It is not mended here: the operation is answered
/// natively, by the walk its words describe -- see the `multiplicities`
/// arm of `Scope::operation` and [`NARROWED`].
const UNCLOSED: [(&str, &str, &str); 5] = [
    (
        "validateFeatureEndNoDirection",
        "isEnd implied",
        "isEnd implies",
    ),
    (
        "deriveFeatureCrossFeature",
        "chainingFeatures->at(2)",
        "chainingFeatures->at(2) endif",
    ),
    // `deriveTransitionUsageSource` opens an `if` and closes none, and
    // the text ends there.
    (
        "deriveTransitionUsageSource",
        "oclAsType(ActionUsage)",
        "oclAsType(ActionUsage) endif",
    ),
    // `ControlNode::multiplicityHasBounds` opens an `exists(` and
    // closes it nowhere; the `endif` that ends the `if` it sits in is
    // the one place the `)` can go before.
    (
        "multiplicityHasBounds",
        "hasBounds(lower, upper)\nendif",
        "hasBounds(lower, upper))\nendif",
    ),
    // `Expression::modelLevelEvaluable` opens two `forAll(` and closes
    // one, and stops in the middle of the second.
    (
        "modelLevelEvaluable",
        "f.oclAsType(Expression).modelLevelEvaluable(visited)",
        "f.oclAsType(Expression).modelLevelEvaluable(visited))",
    ),
];

/// Constraints whose OCL reads, and says something other than the words
/// beside it -- with what the words say.
///
/// "A variation `Definition` may not specialize any other variation
/// `Definition`", and the OCL asks it of `ownedSpecialization.specific`:
/// the variation itself, which is a variation, so every variation broke it
/// and the two were left unrun with the rest of [`MISWRITTEN`]. What a
/// type specializes is the `general` end, and that is all there is to
/// mend: `enum def F :> E;`, one enumeration extending another, went
/// unreported.
///
/// `validateFeatureIsVariable` asks whether the owning type
/// `specializes('Occurrences::Occurrence')`. `Type::specializes` takes a
/// type and this hands it a name; the operation that takes a name is
/// `specializesFromLibrary`, which the derivation of `mayTimeVary` writes
/// of the same library class in the same file. Unmended, no variable
/// feature could answer, and `datatype D { var feature v; }` passed.
///
/// `validateClassSpecialization` -- "a Class must not specialize a
/// DataType and it can only specialize an Association if it is also
/// itself a kind of Association" -- is written `A and B implies C`,
/// which OCL reads as `(A and B) implies C`: a class that does
/// specialize a data type makes the left side false and the whole true.
/// The sentence is `A and (B implies C)`, written here with the `or`
/// that `not B implies C` is.
///
/// `validateMetadataFeatureBody` runs four conditions together -- no
/// declared name, no declared short name, a value that is model-level
/// evaluable where there is one, and exactly one redefined feature --
/// with a single `implies` in the middle, so the two names are part of
/// what is implied *from* and a feature that declares one is held to
/// nothing. "Each ownedFeature of a MetadataFeature must have no
/// declared name, redefine a single Feature, [and] either have no
/// featureValue or a featureValue with a value Expression that is
/// model-level evaluable": only the value is conditional, and "no
/// value, or one that is evaluable" is how it is written here.
///
/// `validateTransitionFeatureMembershipGuardExpression` -- "its
/// transitionFeature must be a kind of Expression whose result is a
/// Boolean value" -- binds `guard : Expression` to
/// `transitionFeature.oclIsKindOf(Expression)`, a truth value, where the
/// cast `oclAsType` is meant; nothing after it could be read of a truth
/// value, and `transition first a if 1 then b;` passed. It then holds
/// the result to owning a multiplicity of `1..1`, which no expression
/// the notation writes owns and the words do not ask for. What the
/// words ask is the first of its three conjuncts, and that one is asked
/// of the expression rather than of a `result` feature an operator
/// expression is not built with: see
/// [`Scope::result_specializes`], which answers the way the pilot
/// implementation's `isBoolean` does.
///
/// `validateElementFilterMembershipConditionIsBoolean` -- "the result
/// parameter of the condition Expression must directly or indirectly
/// specialize ScalarValues::Boolean" -- is the same question, and read
/// off the result feature it is false of `filter @Safety | @Security;`
/// in the published examples: the operator table maps `|` to
/// `DataFunctions::'|'`, which returns a `DataValue`. The pilot says so
/// in as many words -- "Non-conditional 'Boolean' operations in
/// DataFunctions actually have result DataValue" -- and infers the
/// boolean from the operands, which is what is done here.
///
/// `validateInvocationExpressionParameterRedefinition` -- "each input
/// parameter of an InvocationExpression must redefine exactly one input
/// parameter of the instantiatedType" -- asks it of `input`, which is
/// every input the expression has: the ones it inherits from the
/// function as well as the ones it was handed. `-x` is typed by
/// `DataFunctions::'-'`, which takes two, and is handed one; the `y` it
/// inherits is itself a parameter of the function and redefines none,
/// so the rule is false of every operator written with fewer operands
/// than its function has -- `-x`, `x istype T`, `as T` -- once the
/// typing the standard implies is in the model. The parameters *of the
/// expression* are the ones it owns. And `ExtentExpression = 'all'
/// TypeReferenceMember` hands the type over as a parameter, of a
/// `BaseFunctions::'all'` that takes none.
///
/// `validateSubsettingFeaturingTypes` is
/// `subsettingFeature.canAccess(subsettedFeature)`, which holds the
/// subsetted feature to being featured within a featuring type the
/// subsetting feature reaches by walking up. Read as the metamodel states
/// it, it is asked of every subsetting, the implied ones too, and half the
/// corpus fails it. It is run here as the pilot's `checkSubsetting` runs
/// it: only of a subsetting the model writes -- which those of the ends
/// of a binding the standard implies are not -- only where the subsetted
/// feature has a featuring type, and with `canAccess` recursing up through
/// a featuring type that is itself a feature. Nor is it run of the
/// parameter `x` that `f(x = 1)` redefines, which the argument is of by
/// the invocation being of `f`. `part e :> A::b::c;` beside
/// `b` reaches nothing, and is reported; `part e :> b.c;` is not.
///
/// `validateRedefinitionFeaturingTypes` says in words that the redefining
/// feature "must have at least one featuringType that is not also a
/// featuringType of the redefinedFeature", and in OCL that the two sets
/// are unequal, reading a `featuringTypes` no metaclass has. Neither holds
/// of `FeatureChains.kerml`, where `redefinition b.f redefines b.a;` has
/// both featured by `B` alone: a dotted operand is an anonymous `Feature`
/// the relationship owns. It is run as the pilot runs it, which asks that
/// the two differ and skips a redefinition owning the feature it
/// redefines, and only of what a model writes.
///
/// `validateFunctionResultExpressionMembership` and its twin for an
/// expression count the `membership`s, of which `Type::
/// inheritedMembership` is a subset: "Only one (owned or inherited)
/// result expression is allowed", as the pilot has it. [`Scope`] answers
/// `membership` with the owned and the imported, which is what every
/// other rule asking for it is about, so the inherited are named here.
///
/// `validateConstructorExpressionNoDuplicateFeatureRedefinition` selects
/// the features whose `visibility` is public, which a feature has none
/// of; `checkConstructorExpressionResultFeatureRedefinition` writes
/// `owningMembership.visibility` of the same features.
///
/// `validateCrossSubsettingCrossedFeature` -- "The crossedFeature of a
/// CrossSubsetting must have exactly two chainingFeatures. If the
/// crossingFeature of the CrossSubsetting is one of two end Features,
/// then the first chainingFeature must be the other" -- writes the two
/// sentences with one `and` and a second `implies`, so a chain that is
/// not of two was held to nothing.
///
/// `validateMultiplicityRangeBoundResultTypes` holds every bound to coming
/// to a `ScalarValues::Integer`, and `[nCauses]` counts with an attribute
/// the notation gives no type. Some of the corpus's ranges are written
/// that way, the standard library's own among them. The pilot does not run
/// the OCL at all: `checkMultiplicityRange` carries "TODO: Correct
/// validateMultiplicityBoundResults OCL from KERML-199" and asks instead
/// whether the bound evaluates to an integer. So it is asked of the bounds
/// that are literals, `[1.5]`, which are in no doubt, and whose sign the
/// notation does not write.
const MISREAD: [(&str, &str, &str); 15] = [
    (
        "validateMultiplicityRangeBoundResultTypes",
        "b.result.specializesFromLibrary('ScalarValues::Integer') and\n    let value : \
         UnlimitedNatural = valueOf(b) in\n    value <> null implies value >= 0",
        "b.oclIsKindOf(LiteralExpression) implies\n    \
         b.resultSpecializesFromLibrary('ScalarValues::Integer')",
    ),
    (
        "validateFunctionResultExpressionMembership",
        "membership->selectByKind",
        "membership->union(inheritedMembership)->selectByKind",
    ),
    (
        "validateExpressionResultExpressionMembership",
        "membership->selectByKind",
        "membership->union(inheritedMembership)->selectByKind",
    ),
    (
        "validateConstructorExpressionNoDuplicateFeatureRedefinition",
        "select(visibility =",
        "select(owningMembership.visibility =",
    ),
    (
        "validateCrossSubsettingCrossedFeature",
        "chainingFeatures->size() = 2 and\n    endFeatures->size() = 2 implies \n        \
         chainingFeatures->at(1) = endFeatures->excluding(crossingFeature)->at(1)",
        "chainingFeatures->size() = 2 and\n    (endFeatures->size() = 2 implies \n        \
         chainingFeatures->at(1) = endFeatures->excluding(crossingFeature)->at(1))",
    ),
    (
        "validateRedefinitionFeaturingTypes",
        REDEFINITION_FEATURING_TYPES,
        "not isImplied and redefinedFeature <> null and redefinedFeature.owner <> self implies\n\
         let redefining: Set(Type) =\n\
             if redefiningFeature.isVariable then Set{redefiningFeature.owningType}\n\
             else redefiningFeature.featuringType->asSet() endif in\n\
         let redefined: Set(Type) =\n\
             if redefinedFeature.isVariable then Set{redefinedFeature.owningType}\n\
             else redefinedFeature.featuringType->asSet() endif in\n\
         not (redefining->forAll(t | redefined->includes(t)) and\n\
              redefined->forAll(t | redefining->includes(t)))",
    ),
    (
        "validateSubsettingFeaturingTypes",
        "subsettingFeature.canAccess(subsettedFeature)",
        "not isImplied and subsettingFeature <> null and (subsettingFeature.owner.oclIsKindOf(Relationship) implies not subsettingFeature.owner.oclAsType(Relationship).isImplied) and subsettedFeature <> null and not subsettingFeature.owner.oclIsKindOf(InstantiationExpression) and (subsettingFeature.owner <> null implies not subsettingFeature.owner.owner.oclIsKindOf(ConstructorExpression)) and subsettedFeature.featuringType->notEmpty() implies\n\
         (subsettingFeature.featuringType->isEmpty() and subsettedFeature.isFeaturedWithin(null) or\n\
         subsettingFeature.featuringType->union(subsettingFeature.featuringType->closure(t |\n\
             if t.oclIsKindOf(Feature) then t.oclAsType(Feature).featuringType else Set{} endif))\n\
           ->exists(t | subsettedFeature.isFeaturedWithin(t)))",
    ),
    (
        "validateInvocationExpressionParameterRedefinition",
        "input->forAll(inp |",
        "input->select(inp | inp.owningType = self and not \
         (oclIsKindOf(OperatorExpression) and oclAsType(OperatorExpression).operator = 'all'))->forAll(inp |",
    ),
    (
        "validateElementFilterMembershipConditionIsBoolean",
        "condition.result.specializesFromLibrary(",
        "condition.resultSpecializesFromLibrary(",
    ),
    (
        "validateTransitionFeatureMembershipGuardExpression",
        "let guard : Expression = transitionFeature.oclIsKindOf(Expression) in\n    \
         guard.result.specializesFromLibrary('ScalarValues::Boolean') and\n    \
         guard.result.multiplicity <> null and\n    \
         guard.result.multiplicity.hasBounds(1,1)",
        "let guard : Expression = transitionFeature.oclAsType(Expression) in\n    \
         guard.resultSpecializesFromLibrary('ScalarValues::Boolean')",
    ),
    (
        "validateDefinitionVariationSpecialization",
        "ownedSpecialization.specific",
        "ownedSpecialization.general",
    ),
    (
        "validateUsageVariationSpecialization",
        "ownedSpecialization.specific",
        "ownedSpecialization.general",
    ),
    (
        "validateFeatureIsVariable",
        "owningType.specializes('Occurrences::Occurrence')",
        "owningType.specializesFromLibrary('Occurrences::Occurrence')",
    ),
    (
        "validateClassSpecialization",
        "and\nnot oclIsKindOf(Association) implies\n    ownedSpecialization.general->\n        \
         forAll(not oclIsKindOf(Association))",
        "and\n(oclIsKindOf(Association) or\n    ownedSpecialization.general->\n        \
         forAll(not oclIsKindOf(Association)))",
    ),
    (
        "validateMetadataFeatureBody",
        "f.valuation <> null implies f.valuation.value.isModelLevelEvaluable and",
        "(f.valuation = null or f.valuation.value.isModelLevelEvaluable) and",
    ),
];

/// What the specification writes of the featuring types of a redefinition.
const REDEFINITION_FEATURING_TYPES: &str = "let anythingType: Type =
    redefiningFeature.resolveGlobal('Base::Anything').modelElement.oclAsType(Type) in 
-- Including \"Anything\" accounts for implicit featuringType of Features
-- with no explicit featuringType.
let redefiningFeaturingTypes: Set(Type) =
    if redefiningFeature.isVariable then Set{redefiningFeature.owningType}
    else redefiningFeature.featuringTypes->asSet()->including(anythingType) 
    endif in
let redefinedFeaturingTypes: Set(Type) =
    if redefinedFeature.isVariable then Set{redefinedFeature.owningType}
    else redefinedFeature.featuringTypes->asSet()->including(anythingType)
    endif in
redefiningFeaturingTypes <> redefinedFeaturingType";

/// Constraints asked of less than they are written of, because the
/// specification's own models break the rest of them.
///
/// `validateFeatureEndMultiplicity` -- "if a Feature has isEnd = true,
/// then it must have multiplicity 1..1" -- is `isEnd implies
/// multiplicities().allSuperTypes()->flatten()->
/// selectByKind(MultiplicityRange)->exists(hasBounds(1,1))`:
/// the end's own multiplicity, or where it declares none the nearest
/// ones of what it specializes, and one of those must be a range of
/// exactly one or specialize such a range. (`allSuperTypes` is
/// `allSupertypes`, and is in [`MISSPELLED`].)
///
/// A binary end meets it without writing anything, through the end it
/// redefines: `Links::BinaryLink::source : Anything[1]`. An end of a
/// connection of three or more redefines nothing that is counted, and
/// what it does specialize is counted otherwise -- `Links::Link::
/// participant [2..*]`, or the `causes [*]`, `effects [*]`,
/// `originalRequirements [*]` and `derivedRequirements [*]` that
/// `#cause`, `#effect`, `#original` and `#derive` make it subset. Read
/// as written, the rule is false of 26 ends in five files of the
/// published examples (`CauseAndEffectExample`, `MedicalDeviceFailure`,
/// `RequirementDerivationExample`, `VehicleRequirementDerivation`,
/// `ConnectionTest`), every one of them an end of such a connection
/// that writes no multiplicity. The pilot implementation walks the same
/// way (`TypeUtil.getMultiplicitiesOf`) and says it as a warning, the
/// only constraint of `checkFeature` it does not make an error.
///
/// So the rule is asked of an end that declares a multiplicity of its
/// own, where the OCL reads nothing else and the answer is not in
/// doubt: `end feature e : C [2];` is reported. An end that only
/// inherits its count is left unasked. Taking the entry out asks the
/// constraint as it is written.
///
/// `validateTriggerInvocationExpressionAfterArgument` holds `after
/// 10[SI::s]` to coming to a scalar quantity measured in a duration unit.
/// The operator table sends `[` to `BaseFunctions::'['`, which is abstract
/// and returns `Anything`. The library does declare a `[` returning a
/// `ScalarQuantityValue`, but nothing selects it: the table names the base
/// function alone, and the pilot implementation looks in `BaseFunctions`,
/// `DataFunctions` and `ControlFunctions` and nowhere else. All three of
/// the corpus's trigger invocations come out typed by `Base::Anything`.
/// Answering would take working out the quantity from the unit, which no
/// part of the specification states. A literal has no unit, so `after 10`
/// and `after true` are reported and the rest is not asked.
const NARROWED: [(&str, &str, &str); 2] = [
    (
        "validateFeatureEndMultiplicity",
        "isEnd implies",
        "isEnd and multiplicity <> null implies",
    ),
    (
        "validateTriggerInvocationExpressionAfterArgument",
        AFTER_ARGUMENT,
        "not argument->exists(oclIsKindOf(LiteralExpression))",
    ),
];

/// What the specification asks of what an `after` waits for, beyond there
/// being such a thing.
const AFTER_ARGUMENT: &str =
    "argument->at(1).result.specializesFromLibrary('Quantities::ScalarQuantityValue') and
    let mRef : Element = 
        resolveGlobal('Quantities::TensorQuantityValue::mRef').ownedMemberElement in
    argument->at(1).result.feature->
        select(ownedRedefinition.redefinedFeature->
           closure(ownedRedefinition.redefinedFeature)->
           includes(mRef))->
        exists(specializesFromLibrary('ISQBase::DurationUnit'))";

/// The specification's OCL for one of its rules, with what it leaves
/// open closed and what it misreads read as its words say.
fn closed(name: &str, ocl: &'static str) -> std::borrow::Cow<'static, str> {
    match UNCLOSED
        .iter()
        .chain(MISREAD.iter())
        .chain(NARROWED.iter())
        .find(|(rule, _, _)| *rule == name)
    {
        Some((_, written, meant)) => ocl.replace(written, meant).into(),
        None => ocl.into(),
    }
}

/// Constraints whose OCL parses and says something other than what the
/// constraint says in words.
///
/// `Specialization::specific` is the type doing the specializing -- the
/// element the constraint is asked of -- so
/// `ownedSpecialization.specific->exists(isVariation)` asks whether a
/// variation is a variation, and the rule reports every well-formed
/// variation in the corpus: 17 usages and 16 definitions. The words -- "a
/// variation may not specialize any variation" -- are about `general`, and
/// read that way all 33 hold. The pilot implementation runs neither.
///
/// `validateMergeNodeIncomingSuccessions` and
/// `validateDecisionNodeOutgoingSuccessions` hand a connector *end* to
/// `multiplicityHasBounds`, whose parameter is a `Multiplicity`. An end is
/// not a `MultiplicityRange`, so both fall to that operation's `else`,
/// which reads `allSuperTypes()` -- unimplemented here -- and neither is
/// answered of anything. Their two siblings in the same file are written
/// the same way down to the line breaks and say
/// `connectorEnd->at(2).multiplicity`, so what was left out is not in
/// doubt.
///
/// Reading it in does not help, because the four cannot all hold. These
/// multiplicities are enforced "in the abstract syntax, even if not shown
/// explicitly in the concrete syntax notation", and `ActionTest.sysml`
/// writes `then decide; if true then m;` with `m` a merge node: that one
/// succession must have its target end both 0..1 and 1..1, and its source
/// end both 0..1 and 1..1. The corpus says which pair to keep -- with the
/// `.multiplicity` its siblings write, the mended pair is false of every
/// decision node and merge node, and the ControlNode two hold of every
/// one of them. The pilot implementation runs none of these four and
/// records an issue of its own, SYSML21-306.
///
/// Running any of these would report a violation of a sound model, so what
/// they are is said instead. The two the OCL subset cannot parse are
/// pinned in `ocl.rs` alongside.
const MISWRITTEN: [(&str, &str); 2] = [
    (
        "validateMergeNodeIncomingSuccessions",
        "the OCL hands a connector end to `multiplicityHasBounds`, which takes a multiplicity, \
         and reading in the `.multiplicity` its siblings write contradicts \
         `validateControlNodeIncomingSuccessions` on the corpus's own decision-to-merge \
         succession",
    ),
    (
        "validateDecisionNodeOutgoingSuccessions",
        "the OCL hands a connector end to `multiplicityHasBounds`, which takes a multiplicity, \
         and reading in the `.multiplicity` its siblings write contradicts \
         `validateControlNodeOutgoingSuccessions` on the corpus's own decision-to-merge \
         succession",
    ),
];

/// A row of [`TYPINGS`]: every type a `$metaclass` is written with is a
/// `$kind`, unless the element is one of the `$but`.
macro_rules! typing {
    ($name:literal, $metaclass:ident, $kind:ident, $says:literal) => {
        typing!($name, $metaclass, $kind, [], $says)
    };
    ($name:literal, $metaclass:ident, $kind:ident, [$($but:ident),*], $says:literal) => {
        sysml_model::Rule {
            name: $name,
            metaclass: ElementKind::$metaclass,
            ocl: concat!(
                $("oclIsKindOf(", stringify!($but), ") or ",)*
                "ownedSpecialization->selectByKind(FeatureTyping)->forAll(t | t.isImplied or t.type.oclIsKindOf(", stringify!($kind), "))"
            ),
            says: $says,
        }
    };
}

/// A row of [`TYPINGS`] that asks for one type: where two are written,
/// one specializes the other, and the more general is no type of the
/// feature besides it (`deriveFeatureType`).
macro_rules! single {
    ($name:literal, $metaclass:ident, $kind:ident, $says:literal) => {
        sysml_model::Rule {
            name: $name,
            metaclass: ElementKind::$metaclass,
            ocl: concat!(
                "ownedSpecialization->selectByKind(FeatureTyping)->reject(isImplied)->forAll(t | t.type.oclIsKindOf(",
                stringify!($kind),
                ") and self.ownedSpecialization->selectByKind(FeatureTyping)->reject(isImplied)->forAll(u | t.type.specializes(u.type) or u.type.specializes(t.type)))"
            ),
            says: $says,
        }
    };
}

/// A row of [`TYPINGS`] about the ends of an interface.
macro_rules! port_ends {
    ($name:literal, $metaclass:ident, $says:literal) => {
        sysml_model::Rule {
            name: $name,
            metaclass: ElementKind::$metaclass,
            ocl: "ownedEndFeature->forAll(oclIsKindOf(PortUsage))",
            says: $says,
        }
    };
}

/// What the abstract syntax holds the types of a feature to, where it
/// narrows `type` by redefinition rather than by a constraint.
///
/// `Usage::definition : Classifier [0..*] {redefines type}` (SysML
/// 8.3.6.3), `OccurrenceUsage::occurrenceDefinition : Class [0..*]
/// {redefines definition}` (8.3.9.4: "An OccurrenceUsage is a Usage whose
/// types are all Classes"), and so on down: a derived property that
/// redefines another with a narrower type says that every value of the
/// other is of that type. The derivations select by kind
/// (`type->selectByKind(Classifier)`), so no OCL constraint states it, and
/// [`RULES`](sysml_model::RULES) has none of them; but where `type` holds
/// something of another kind, the redefinition cannot be had at all. A
/// part typed by an attribute of the same name -- which is what the name
/// resolves to when the attribute is a member of the namespace the part
/// is declared in (KerML 8.2.3.5.4) -- is the case: its typing is no
/// Class, and the model says something the abstract syntax cannot hold.
/// The reference implementation refuses it ("An occurrence, item or part
/// must be typed by occurrence definitions").
///
/// Asked of what a feature is typed by in its own declaration (its owned
/// typings that are not implied), which is what a model can get wrong by
/// a name: the typing `materialize_implied` writes to a base classifier
/// is this crate's, not the model's, and the
/// types it has by what it subsets and redefines are the library's, and
/// what a redefinition carries over from a KerML feature typed by
/// `Anything` is narrowed by an implied specialization the reader does not
/// always make. A connection is not held to `occurrenceDefinition`: the
/// standard library types one by a KerML `assoc`, which is no Class
/// (`connection :MatesWith connect ...` in `ShapeItems`), and the reference
/// implementation asks a connection only what it asks of a connection.
/// Nor is a KerML connector held to `Connector::association : Association
/// {redefines type}`: the specification's own examples type one by a
/// `classifier` that unions associations (`A-3-3-OneToOneConnectors`), and
/// the reference implementation does not ask it either.
///
/// One row per property whose chain of redefinitions reaches `type`; a
/// property that only subsets (`itemDefinition`, `partDefinition`,
/// `Step::behavior`) narrows nothing, and has no row unless the text of
/// the specification says what it does not: "A view usage must be defined
/// by a single view definition" (7.26.2). Each row is named by
/// the property, since the specification names no constraint for it, and
/// asked only of the elements no more specific row is about: a port typed
/// by an attribute breaks `OccurrenceUsage::occurrenceDefinition` as well,
/// and is said once, by `PortUsage::portDefinition`.
const TYPINGS: &[sysml_model::Rule] = &[
    typing!("Usage::definition", Usage, Classifier,
        "The types of a Usage are Classifiers: `/definition : Classifier [0..*] {redefines type}`."),
    typing!("AttributeUsage::attributeDefinition", AttributeUsage, DataType,
        "The types of an AttributeUsage are DataTypes: `/attributeDefinition : DataType [0..*] {redefines definition}`."),
    single!("EnumerationUsage::enumerationDefinition", EnumerationUsage, EnumerationDefinition,
        "The types of an EnumerationUsage are EnumerationDefinitions: `/enumerationDefinition : EnumerationDefinition [1] {redefines attributeDefinition}`."),
    typing!("OccurrenceUsage::occurrenceDefinition", OccurrenceUsage, Class, [ConnectorAsUsage],
        "An OccurrenceUsage is a Usage whose types are all Classes: `/occurrenceDefinition : Class [0..*] {redefines definition}`."),
    typing!("PortUsage::portDefinition", PortUsage, PortDefinition,
        "The types of a PortUsage are PortDefinitions: `/portDefinition : PortDefinition [0..*] {redefines occurrenceDefinition}`."),
    typing!("InterfaceUsage::interfaceDefinition", InterfaceUsage, InterfaceDefinition,
        "The types of an InterfaceUsage are InterfaceDefinitions: `/interfaceDefinition : InterfaceDefinition [0..*] {redefines connectionDefinition}`, which redefines `association`."),
    typing!("AllocationUsage::allocationDefinition", AllocationUsage, AllocationDefinition,
        "The types of an AllocationUsage are AllocationDefinitions: `/allocationDefinition : AllocationDefinition [0..*] {redefines connectionDefinition}`, which redefines `association`."),
    typing!("ActionUsage::actionDefinition", ActionUsage, Behavior,
        "The types of an ActionUsage are Behaviors: `/actionDefinition : Behavior [0..*] {redefines behavior, occurrenceDefinition}`."),
    single!("CalculationUsage::calculationDefinition", CalculationUsage, Function,
        "The types of a CalculationUsage are Functions: `/calculationDefinition : Function [0..1] {redefines function, actionDefinition}`."),
    single!("CaseUsage::caseDefinition", CaseUsage, CaseDefinition,
        "The types of a CaseUsage are CaseDefinitions: `/caseDefinition : CaseDefinition [0..1] {redefines calculationDefinition}`."),
    single!("AnalysisCaseUsage::analysisCaseDefinition", AnalysisCaseUsage, AnalysisCaseDefinition,
        "The types of an AnalysisCaseUsage are AnalysisCaseDefinitions: `/analysisCaseDefinition : AnalysisCaseDefinition [0..1] {redefines caseDefinition}`."),
    single!("UseCaseUsage::useCaseDefinition", UseCaseUsage, UseCaseDefinition,
        "The types of a UseCaseUsage are UseCaseDefinitions: `/useCaseDefinition : UseCaseDefinition [0..1] {redefines caseDefinition}`."),
    single!("VerificationCaseUsage::verificationCaseDefinition", VerificationCaseUsage, VerificationCaseDefinition,
        "A VerificationCaseUsage is typed by a single VerificationCaseDefinition: `/verificationCaseDefinition : VerificationCaseDefinition [0..1] {subsets caseDefinition}`."),
    single!("ConstraintUsage::constraintDefinition", ConstraintUsage, Predicate,
        "A ConstraintUsage is typed by a single Predicate: `/constraintDefinition : Predicate [0..1] {redefines predicate}`."),
    single!("RequirementUsage::requirementDefinition", RequirementUsage, RequirementDefinition,
        "A RequirementUsage is typed by a single RequirementDefinition: `/requirementDefinition : RequirementDefinition [0..1] {redefines constraintDefinition}`."),
    single!("ConcernUsage::concernDefinition", ConcernUsage, ConcernDefinition,
        "A ConcernUsage is typed by a single ConcernDefinition: `/concernDefinition : ConcernDefinition [0..1] {redefines requirementDefinition}`."),
    single!("ViewpointUsage::viewpointDefinition", ViewpointUsage, ViewpointDefinition,
        "A ViewpointUsage is typed by a single ViewpointDefinition: `/viewpointDefinition : ViewpointDefinition [0..1] {redefines requirementDefinition}`."),
    single!("ViewUsage::viewDefinition", ViewUsage, ViewDefinition,
        "A ViewUsage is typed by a single ViewDefinition: `/viewDefinition : ViewDefinition [0..1] {redefines partDefinition}`."),
    single!("RenderingUsage::renderingDefinition", RenderingUsage, RenderingDefinition,
        "A RenderingUsage is typed by a single RenderingDefinition: `/renderingDefinition : RenderingDefinition [0..1] {redefines partDefinition}`."),
    typing!("ConnectionUsage::connectionDefinition", ConnectionUsage, Association,
        "The types of a ConnectionUsage are Associations: `/connectionDefinition : AssociationStructure [0..*] {redefines association}`."),
    typing!("FlowUsage::flowDefinition", FlowUsage, Interaction,
        "The types of a FlowUsage are Interactions: `/flowDefinition : Interaction [0..*] {redefines actionDefinition, interaction}`."),
    port_ends!("InterfaceDefinition::interfaceEnd", InterfaceDefinition,
        "The ends of an InterfaceDefinition are PortUsages: `/interfaceEnd : PortUsage [0..*] {redefines connectionEnd}`."),
    port_ends!("InterfaceUsage::interfaceEnd", InterfaceUsage,
        "The ends of an InterfaceUsage are PortUsages: \"All the end features of an interface definition or usage must be port usages\" (SysML 7.14.2)."),
];

/// The property a derivation is about, read off its name where the body
/// does not say: `derive` then the metaclass then the property.
fn named_after(rule: &sysml_model::Rule) -> String {
    let tail = rule
        .name
        .strip_prefix("derive")
        .and_then(|rest| rest.strip_prefix(rule.metaclass.name()))
        .unwrap_or(rule.name);
    let mut chars = tail.chars();
    let first: String = chars
        .by_ref()
        .take(1)
        .flat_map(char::to_lowercase)
        .collect();
    first + chars.as_str()
}

/// How many derivations and operations deep one evaluation may go.
///
/// The specification writes them in terms of one another, so something has
/// to stop a chain that comes back round. A bound stops it by
/// construction; watching for the return needs a guard no model can be
/// shown to reach.
///
/// Six is what this can answer for. Past it the walk reaches
/// `Type::directionOfExcluding`, which climbs the supertypes of every
/// feature of every type, and opens constraints the model cannot yet meet:
/// each step past it reports more of the corpus
/// as violations. Those are the model missing what the
/// specification counts, not the bound being too low.
///
/// The bound also only buys work: inherited memberships go through five
/// operations that call one another over every supertype, and no depth
/// completes them -- a deeper bound spends most operations and time
/// arriving at the same "cannot say".
const DEPTH: usize = 6;

/// One constraint that does not hold, and of what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    /// The constraint, by the name the specification gives it.
    pub rule: &'static str,
    /// What the specification says it means.
    pub says: &'static str,
    /// The element it does not hold of.
    pub element: ElementId,
    /// What of that element breaks it, said of this model rather than in
    /// the specification's general words, where that can be said: which
    /// name is declared twice.
    pub detail: Option<String>,
    /// The other element it is about, where there is one: the first
    /// declaration of the name a second one repeats.
    pub also: Option<ElementId>,
}

impl Violation {
    /// Whether it is certain, and so an error wherever it is shown.
    ///
    /// Every constraint fails a check on the command line, but an editor
    /// shows most of them as warnings: several are asked of what this
    /// toolchain builds of the abstract syntax, and are only as right as
    /// that. Two declarations of one name in one namespace are not a
    /// matter of how the model was built -- the text says it twice -- and
    /// a name that means both reaches only one of them.
    pub fn certain(&self) -> bool {
        self.detail.is_some() && self.rule == "validateNamespaceDistinguishibility"
    }
}

/// What running the constraints over a model came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    /// Every constraint that did not hold, with the element it is about.
    pub violations: Vec<Violation>,
    /// The constraints that were asked of something and held, by name.
    pub held: Vec<&'static str>,
    /// Constraints no element of the model could answer, by name and
    /// why -- the property the abstract syntax has and this model does
    /// not, or the defect in the specification's own text.
    pub unevaluated: Vec<(&'static str, String)>,
    /// Constraints some elements answered and others could not: by name,
    /// how many could not, and why the first of them could not. Such a
    /// constraint is in neither `held` nor `unevaluated` -- what it says
    /// of the ones that answered is in `violations`, and nothing is known
    /// of the rest.
    pub partly: Vec<(&'static str, usize, String)>,
}

impl Workspace {
    /// Run every constraint the specification states over the elements
    /// of `files`.
    ///
    /// A constraint is asked of every element of the metaclass it is
    /// about, subtypes included, since that is what "of every instance"
    /// means.
    pub fn check_rules(&mut self, files: &[usize]) -> Checked {
        let parsed = constraints();
        // Grouped by metaclass once: asked element by element, every rule walks
        // the whole model to find the few it is about.
        // Every element under those files, not only the ones a syntax node stands
        // for. Name resolution reifies what the notation leaves implicit -- a
        // typing, a subsetting, the ends of a connector -- and the constraints
        // are about those too. Asking only what was written left every rule about
        // a `Subsetting` asked of nothing, however many are in the model.
        let mut under: Vec<ElementId> = Vec::new();
        let mut seen: HashSet<ElementId> = HashSet::new();
        for &file in files {
            for &elem in self.file_elements(file) {
                let mut stack = vec![elem];
                while let Some(id) = stack.pop() {
                    if !seen.insert(id) {
                        continue;
                    }
                    under.push(id);
                    stack.extend(self.model().owned(id).iter().copied());
                }
            }
        }
        // in the order the model holds them, so a report reads down the
        // file rather than in the order the walk came upon them
        under.sort_unstable();
        // Each paired with the element a violation of it names: a
        // membership is not an element of this model, so what is
        // reported is the member it holds, which is what the source
        // wrote and what a reader would go and look at.
        let mut by_kind: HashMap<ElementKind, Vec<(ElementId, Val)>> = HashMap::new();
        for elem in under {
            by_kind
                .entry(self.model().kind(elem))
                .or_default()
                .push((elem, Val::Elem(elem)));
            // Every member of a namespace is held under a membership, and this model
            // keeps the containment rather than the membership itself. Twenty-two
            // constraints are about one -- what a `SubjectMembership` may own, which
            // way a `ParameterMembership` passes it -- and were asked of nothing. Put
            // back together, they are asked of what the model holds, the way an
            // interchange writer puts them back. A relationship is owned outright
            // rather than through a membership, and the root is owned by nothing.
            let held = self
                .model()
                .owner(elem)
                .filter(|_| !is_bare_relationship(self.model().kind(elem)));
            if let Some(owner) = held {
                by_kind
                    .entry(sysml_model::membership_kind(self.model(), elem))
                    .or_default()
                    .push((
                        elem,
                        Val::Membership {
                            owner,
                            member: elem,
                        },
                    ));
            }
        }

        // Which metaclasses this model builds at all. A `selectByKind`
        // that keeps nothing says one thing where the model has such
        // elements elsewhere and another where it has none anywhere:
        // the second is this toolchain not building them.
        //
        // Anywhere in the model, and not only under the files asked: what
        // the toolchain builds does not depend on which files are checked.
        // Tallied over those alone, a check of SysML files -- which have no
        // `chains` -- would have no `FeatureChaining`, and every rule reading
        // a `featureTarget` would go unevaluated until an unrelated KerML
        // file with one was checked beside them.
        let present = with_what_they_are(
            self.model()
                .ids()
                .map(|it| self.model().kind(it))
                .chain(by_kind.keys().copied()),
        );

        let mut checked = Checked::default();
        for (rule, expr, refused) in parsed {
            let Some(expr) = expr else {
                let why = (*refused).expect("refused, or it parsed");
                checked.unevaluated.push((rule.name, why.to_string()));
                continue;
            };
            // in the order the model holds them: gathered from a hash map,
            // the same model reported its violations in a different order
            // from one run to the next
            let mut about: Vec<(&str, ElementId, Val)> = by_kind
                .iter()
                .filter(|(kind, _)| kind.is_a(rule.metaclass))
                .flat_map(|(kind, them)| {
                    them.iter()
                        .map(|(elem, it)| (kind.name(), *elem, it.clone()))
                })
                .collect();
            about.sort_by_key(|&(kind, elem, _)| (elem, kind));
            // a row of `TYPINGS` is said of what no more specific row is
            // about
            if TYPINGS.iter().any(|it| it.name == rule.name) {
                let model = self.model();
                about.retain(|&(_, elem, _)| {
                    let kind = model.kind(elem);
                    !TYPINGS.iter().any(|other| {
                        other.metaclass != rule.metaclass
                            && other.metaclass.is_a(rule.metaclass)
                            && kind.is_a(other.metaclass)
                    })
                });
            }
            let about = about.into_iter().map(|(_, elem, it)| (elem, it));
            let mut asked = false;
            let mut unknown = None;
            let mut unknowns = 0;
            for (elem, it) in about {
                // a name declared twice is said at the second declaration,
                // with the first, rather than of the namespace both are in
                if rule.name == "validateNamespaceDistinguishibility" {
                    let repeated = self.owned_repeats(elem);
                    asked = true;
                    if repeated.is_empty() {
                        if !self.distinguishable(elem) {
                            checked.violations.push(Violation {
                                rule: rule.name,
                                says: rule.says,
                                element: elem,
                                detail: None,
                                also: None,
                            });
                        }
                        continue;
                    }
                    let within = self.qualified_name_written(elem);
                    for (again, first, name) in repeated {
                        checked.violations.push(Violation {
                            rule: rule.name,
                            says: rule.says,
                            element: again,
                            detail: Some(format!(
                                "`{}` is declared again in `{within}`, and a name that means it \
                                 reaches only one of the two",
                                sysml_syntax::quote(&name)
                            )),
                            also: Some(first),
                        });
                    }
                    continue;
                }
                let answer = self.holds(expr, &it, &present);
                match answer {
                    Ok(true) => asked = true,
                    Ok(false) => {
                        asked = true;
                        checked.violations.push(Violation {
                            rule: rule.name,
                            says: rule.says,
                            element: elem,
                            detail: None,
                            also: None,
                        });
                    }
                    // an element that cannot answer says nothing about
                    // whether another one can
                    Err(why) => {
                        unknowns += 1;
                        unknown = unknown.or(Some(why));
                    }
                }
            }
            match (asked, unknown) {
                // held of every element it was asked of
                (true, None) => checked.held.push(rule.name),
                // held, or not, of some: counting it as held would say
                // the model was checked where it was not
                (true, Some(why)) => checked.partly.push((rule.name, unknowns, why)),
                (false, Some(why)) => checked.unevaluated.push((rule.name, why)),
                // no element of that metaclass is in the model at all,
                // which is not a rule failing to be evaluated
                (false, None) => {}
            }
        }
        checked
    }

    /// `validateNamespaceDistinguishibility` of one namespace: "All
    /// `memberships` of a `Namespace` must be distinguishable from each
    /// other", `membership->forAll(m1 | membership->forAll(m2 | m1 <> m2
    /// implies m1.isDistinguishableFrom(m2)))`.
    ///
    /// Answered here rather than from the OCL, which cannot be: the body
    /// of `Membership::isDistinguishableFrom` closes one bracket more than
    /// it opens, calls `oclKindOf` and reads `shortMemberName`, none of
    /// which exists. What it means is plain from the prose beside it --
    /// two memberships are told apart unless one's name or short name is
    /// the other's name or short name and the metaclass of either member
    /// conforms to the other's -- and read as written it would compare
    /// every membership with every other, which over a namespace that
    /// imports a quantities library is millions of evaluations.
    ///
    /// Only the namespace's own memberships, aliases among them, are
    /// compared. An imported membership whose name clashes with an owned
    /// member or with another import "is hidden and is not included in
    /// the set of imported memberships" (KerML 7.2.5.4), so it can never
    /// be what breaks this. And only declared names: a feature that names
    /// nothing answers to the name of what it redefines, and two of those
    /// redefining different things are a model the resolver reads without
    /// complaint.
    ///
    /// A type's memberships are its inherited ones as well (KerML 7.3.2.2:
    /// "the member names of all inherited memberships must be distinct
    /// from each other and from the member names of all owned
    /// memberships"), so those are compared too -- see
    /// [`inherited_distinguishable`](Self::inherited_distinguishable).
    fn distinguishable(&mut self, namespace: ElementId) -> bool {
        self.owned_distinguishable(namespace)
            && (!self.model().kind(namespace).is_a(ElementKind::Type)
                || self.inherited_distinguishable(namespace))
    }

    /// The owned memberships of `namespace`, each with the member it
    /// holds -- what an alias stands for, where it is one -- and the
    /// names it answers to.
    fn named_memberships(
        &self,
        memberships: impl IntoIterator<Item = ElementId>,
    ) -> Vec<(ElementId, ElementId, Vec<String>)> {
        let model = self.model();
        let mut out = Vec::new();
        for owned in memberships {
            let kind = model.kind(owned);
            let member = if kind == ElementKind::Membership {
                match model.maybe(owned, "memberElement") {
                    Some(sysml_model::Value::Ref(target)) => *target,
                    _ => continue,
                }
            } else if is_bare_relationship(kind) {
                continue;
            } else {
                owned
            };
            let mut names: Vec<String> = Vec::new();
            for name in [
                model.name(owned),
                model
                    .get(owned, "declaredShortName")
                    .and_then(sysml_model::Value::as_str),
            ]
            .into_iter()
            .flatten()
            {
                if !names.iter().any(|it| it == name) {
                    names.push(name.to_string());
                }
            }
            out.push((owned, member, names));
        }
        out
    }

    /// The inherited half of `validateNamespaceDistinguishibility`: no
    /// inherited membership may share a name with an owned one or with
    /// another inherited one where the metaclass of either member conforms
    /// to the other's.
    ///
    /// `part def B :> A { part x; }` beside `A`'s own `part x` declares a
    /// second `x` rather than redefining the first, and a reader of `B::x`
    /// cannot tell which is meant. What a redefinition has replaced is not
    /// inherited at all (`removeRedefinedFeatures`), and one membership
    /// reached through two supertypes is one membership. Where one of two
    /// clashing members specializes the other -- a parameter redefining
    /// the one at its position, which the model does not write down, or a
    /// redefinition inherited beside what it redefined by another path --
    /// the refinement stands in its place, as a lookup takes it, and the
    /// two are not told apart by name because they need not be.
    fn inherited_distinguishable(&mut self, ty: ElementId) -> bool {
        let owned = self.model().owned(ty).to_vec();
        let mut seen: Vec<(String, ElementId, ElementKind)> = Vec::new();
        let mut candidates: Vec<ElementId> = Vec::new();
        for (owned, member, names) in self.named_memberships(owned) {
            candidates.push(member);
            // The builder names what it stands up for a statement that
            // writes none -- a transition's inline `do send s to p` is
            // reified as the `effect` it redefines -- and a name the model
            // never wrote is not one it can be faulted for repeating.
            if !self.source.contains_key(&owned) {
                continue;
            }
            let kind = self.model().kind(member);
            for name in names {
                seen.push((name, member, kind));
            }
        }
        let mut inherited: Vec<ElementId> = Vec::new();
        let mut members: HashSet<ElementId> = HashSet::new();
        // What a supertype imports is left out: an import whose name
        // clashes with a member there is hidden there and not one of its
        // memberships, and which of them is hidden is the importing
        // namespace's business, not a reason to fault this one.
        for (from, membership) in self.inherited_memberships(ty) {
            if self.model().owner(membership) == Some(from)
                && !self.model().kind(membership).is_a(ElementKind::Import)
            {
                inherited.push(membership);
            }
        }
        let inherited = self.named_memberships(inherited);
        candidates.extend(inherited.iter().map(|&(_, member, _)| member));
        for (inherited, member, names) in inherited {
            if !members.insert(member) {
                continue;
            }
            // as of an owned member above: the `effect` the builder names
            // a transition's inline `do send s to p` is inherited by
            // whatever specializes the transition -- the result of an
            // expression that refers to it, `T.s.x` -- and stands beside
            // the library's `effect` there under a name nobody wrote
            if !self.source.contains_key(&inherited) {
                continue;
            }
            let kind = self.model().kind(member);
            for name in names {
                let clashes: Vec<ElementId> = seen
                    .iter()
                    .filter(|(other_name, other, other_kind)| {
                        *other_name == name
                            && *other != member
                            && (kind.is_a(*other_kind) || other_kind.is_a(kind))
                    })
                    .map(|&(_, other, _)| other)
                    .collect();
                if clashes.is_empty() {
                    seen.push((name, member, kind));
                    continue;
                }
                // Redefined by a member of its own name or of another --
                // `in v` standing at the place of an inherited `in x`,
                // which the model does not write down -- it is not
                // inherited at all (`removeRedefinedFeatures`).
                let replaced = candidates
                    .clone()
                    .into_iter()
                    .any(|other| other != member && self.reaches(other, member));
                if replaced {
                    continue;
                }
                for other in clashes {
                    if !self.reaches(member, other)
                        && !self.refine_alike(member, other)
                        && !self.reached_through_a_namesake(member, ty)
                        && !self.reached_through_a_namesake(other, ty)
                    {
                        return false;
                    }
                }
                seen.push((name, member, kind));
            }
        }
        true
    }

    /// Whether two features redefine one feature between them: `in item
    /// fuelCmd redefines pwrCmd` written in a port typed by a definition
    /// whose own `fuelCmd` redefines `pwrCmd` too. Each stands in the
    /// place of the same inherited feature, under the same name, and
    /// which of the two a reader means makes no difference to what
    /// either is the refinement of. The specification's own examples
    /// write this, and the reference implementation lets it pass.
    fn refine_alike(&self, one: ElementId, other: ElementId) -> bool {
        let mut of_one = HashSet::new();
        self.collect_redefined(one, &mut of_one);
        if of_one.is_empty() {
            return false;
        }
        let mut of_other = HashSet::new();
        self.collect_redefined(other, &mut of_other);
        !of_one.is_disjoint(&of_other)
    }

    /// Whether `elem` comes from a file other than `ty`'s, under a root
    /// package that another file declares a root package of the same
    /// name beside. Which of the two a name then reaches is the
    /// collision's doing, and `findings` reports the collision: the KerML
    /// and the SysML editions of the specification's examples both
    /// declare `VehicleDefinitions`, and loaded together a KerML usage
    /// inherits the SysML `Wheel`'s `hub` beside the one it declares.
    fn reached_through_a_namesake(&mut self, elem: ElementId, ty: ElementId) -> bool {
        if self.element_file(elem) == self.element_file(ty) {
            return false;
        }
        let root = self.root();
        // the element under the root that `elem` is, or is inside
        let top = std::iter::successors(Some(elem), |&at| self.model().owner(at))
            .find(|&at| self.model().owner(at) == Some(root));
        let Some(name) = top.and_then(|top| self.model().name(top)).map(String::from) else {
            return false;
        };
        self.members_named(root, &name).len() > 1
    }

    fn owned_distinguishable(&self, namespace: ElementId) -> bool {
        self.owned_repeats(namespace).is_empty()
    }

    /// Each owned membership of `namespace` that answers to a name an
    /// earlier one of a conforming metaclass answers to: the repeat, the
    /// first, and the name.
    fn owned_repeats(&self, namespace: ElementId) -> Vec<(ElementId, ElementId, String)> {
        let mut repeats = Vec::new();
        let model = self.model();
        let mut by_name: HashMap<&str, Vec<(ElementId, ElementKind)>> = HashMap::new();
        for &owned in model.owned(namespace) {
            let kind = model.kind(owned);
            // `alias X for A;` is a membership of its own, with a name of
            // its own, whose member is what it stands for
            let member = if kind == ElementKind::Membership {
                match model.maybe(owned, "memberElement") {
                    Some(sysml_model::Value::Ref(target)) => *target,
                    _ => continue,
                }
            } else if is_bare_relationship(kind) {
                continue;
            } else {
                owned
            };
            let names = [
                model.name(owned),
                model
                    .get(owned, "declaredShortName")
                    .and_then(sysml_model::Value::as_str),
            ];
            let mut seen_here: Vec<&str> = Vec::new();
            for name in names.into_iter().flatten() {
                // `part def <A> A;` is one membership answering to one
                // name twice, which is not two memberships
                if seen_here.contains(&name) {
                    continue;
                }
                seen_here.push(name);
                let alike = by_name.entry(name).or_default();
                let member_kind = model.kind(member);
                let first = alike.iter().find(|&&(other, other_kind)| {
                    other != owned && (member_kind.is_a(other_kind) || other_kind.is_a(member_kind))
                });
                if let Some(&(first, _)) = first {
                    // said once of each repeat, by the first name it repeats
                    if !repeats.iter().any(|&(again, _, _)| again == owned) {
                        repeats.push((owned, first, name.to_string()));
                    }
                    continue;
                }
                alike.push((owned, member_kind));
            }
        }
        repeats
    }

    /// Every membership a type inherits: those of everything it specializes,
    /// and of everything those specialize in turn, less what is private to
    /// them and less what a redefinition has replaced.
    ///
    /// A supertype's imports are inherited with its own memberships, and the
    /// resolver works out what an import brings in already.
    pub(crate) fn inherited_memberships(&mut self, elem: ElementId) -> Vec<(ElementId, ElementId)> {
        let mut queue = self.supertypes(elem);
        let mut seen = vec![elem];
        let mut at = 0;
        let mut memberships: Vec<(ElementId, ElementId)> = Vec::new();
        while at < queue.len() {
            let up = queue[at];
            at += 1;
            if seen.contains(&up) {
                continue;
            }
            seen.push(up);
            for member in self.model().owned(up).to_vec() {
                // what a type keeps to itself is not inherited
                if self.model().member_visibility(member) == Some(sysml_model::Vis::Private) {
                    continue;
                }
                memberships.push((up, member));
            }
            for member in self.inheritable_imported_members(up) {
                memberships.push((up, member));
            }
            queue.extend(self.supertypes(up));
        }
        // A feature that redefines another stands in its place, so what
        // it replaced is not inherited beside it -- whether the
        // redefining feature is one of these or one the type declares
        // itself.
        let mut replaced = HashSet::new();
        let mine = self.model().owned(elem).to_vec();
        for &feature in memberships
            .iter()
            .map(|(_, member)| member)
            .chain(mine.iter())
        {
            self.collect_redefined(feature, &mut replaced);
        }
        // A member declared with a role the standard allows one of
        // stands in the place of the one that would be inherited: a
        // requirement's own subject replaces the subject it inherits,
        // as a function's own result parameter replaces the one of the
        // function it specializes. The standard says so with an implied
        // redefinition, which is written into a model only where the
        // implied relationships are materialised.
        let mut taken: Vec<Role> = mine
            .iter()
            .filter_map(|&it| role_of_one(self, it))
            .collect();
        memberships.retain(|(_, member)| {
            if replaced.contains(member) {
                return false;
            }
            match role_of_one(self, *member) {
                // nearest first, so the first of a role is the one that
                // stands and the rest are the ones it stands for
                Some(role) if taken.contains(&role) => false,
                Some(role) => {
                    taken.push(role);
                    true
                }
                None => true,
            }
        });
        memberships
    }

    /// Everything a feature redefines, directly or through what it
    /// redefines in turn.
    fn collect_redefined(&self, feature: ElementId, into: &mut HashSet<ElementId>) {
        // `redefinedFeature` is Redefinition's alone, so what holds one
        // is a redefinition and what does not is not
        for owned in self.model().owned(feature) {
            let target = match self.model().maybe(*owned, "redefinedFeature") {
                Some(Value::Ref(target)) => *target,
                _ => continue,
            };
            if into.insert(target) {
                self.collect_redefined(target, into);
            }
        }
    }

    /// `Usage::mayTimeVary`, where this model can say.
    pub(crate) fn time_varies(&mut self, usage: ElementId) -> bool {
        let mut scope = Scope {
            ws: self,
            bound: HashMap::new(),
            self_: Val::Elem(usage),
            implicit: None,
            depth: 0,
            present: &HashSet::new(),
        };
        scope.may_time_vary(usage) == Val::Bool(true)
    }

    /// Evaluate one constraint of one element: whether it holds, or why
    /// this model cannot say.
    fn holds(
        &mut self,
        expr: &Expr,
        about: &Val,
        present: &HashSet<ElementKind>,
    ) -> Result<bool, String> {
        let mut scope = Scope {
            ws: self,
            bound: HashMap::new(),
            self_: about.clone(),
            implicit: None,
            depth: 0,
            present,
        };
        match scope.eval(expr) {
            Val::Bool(it) => Ok(it),
            Val::Unknown(why) => Err(why),
            // a constraint whose body comes to a value rather than a
            // condition is one this cannot judge either
            other => Err(format!("the constraint came to {other:?}")),
        }
    }
}

/// What an OCL expression comes to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Val {
    /// Nothing here can answer: a property the abstract syntax has and
    /// this model does not, or an operation not implemented. Carries
    /// what could not be answered, for the report.
    Unknown(String),
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    /// `*`, the unbounded end of a multiplicity: equal to itself and to
    /// no number, which is what the bounds of a multiplicity are
    /// compared for.
    Unlimited,
    Elem(ElementId),
    /// A membership the model keeps as containment rather than as an
    /// element: the standard owns every member through one, and this
    /// model owns it directly and keeps what the membership said on the
    /// member itself. Put back together here, of the pair it relates,
    /// the way an interchange writer puts it back together.
    Membership {
        owner: ElementId,
        member: ElementId,
    },
    Set(Vec<Val>),
    /// A collection in no order -- a `Set` or a `Bag` -- whose elements
    /// are still kept in the order they arrived, for whatever reads the
    /// first of them. Two of these are equal holding the same, however
    /// each came to be in the order it is: `crossFeature.type->asSet() =
    /// type->asSet()` asks whether a cross feature has the types its end
    /// has, not whether it lists them the same way round.
    Bag(Vec<Val>),
}

impl Val {
    /// The elements of a value, whether it is one thing or many.
    fn many(&self) -> Vec<Val> {
        match self {
            Val::Set(items) | Val::Bag(items) => items.clone(),
            Val::Null => Vec::new(),
            other => vec![other.clone()],
        }
    }

    fn unknown(&self) -> Option<Val> {
        match self {
            Val::Unknown(_) => Some(self.clone()),
            Val::Set(items) | Val::Bag(items) => items.iter().find_map(Val::unknown),
            _ => None,
        }
    }

    /// `items`, as a collection kept in order or not as this one is.
    /// What is selected from a set or collected over one has no order
    /// either; anything else keeps the one it came in.
    fn like(&self, items: Vec<Val>) -> Val {
        match self {
            Val::Bag(_) => Val::Bag(items),
            _ => Val::Set(items),
        }
    }
}

struct Scope<'a> {
    ws: &'a mut Workspace,
    /// `let` and lambda variables.
    bound: HashMap<String, Val>,
    self_: Val,
    /// What an unqualified name is read of where a collection operation
    /// left its variable unwritten. `self` is not taken over by one --
    /// it still means the element the constraint is being asked of --
    /// so the two are kept apart.
    implicit: Option<Val>,
    /// How many derivations and operations deep this already is. They
    /// are written in terms of one another, so a bound is what stops a
    /// chain that comes back round to where it started -- which
    /// terminates by construction rather than by watching for it.
    depth: usize,
    /// The metaclasses this model builds anywhere, each with every
    /// metaclass it is a kind of ([`with_what_they_are`]).
    present: &'a HashSet<ElementKind>,
}

impl Scope<'_> {
    fn eval(&mut self, expr: &Expr) -> Val {
        match expr {
            Expr::Null => Val::Null,
            Expr::Bool(it) => Val::Bool(*it),
            Expr::Int(it) => Val::Int(*it),
            Expr::Str(it) => Val::Str(it.clone()),
            Expr::Unlimited => Val::Unlimited,
            // an enumeration literal is the word the model stores
            Expr::Enum(_, literal) => Val::Str(literal.clone()),
            // `Sequence{2..n}` is the whole numbers from two to n, not
            // a collection holding one collection: what a range comes
            // to is already the elements.
            Expr::Collection(items, ordered) => {
                let items = items
                    .iter()
                    .flat_map(|item| self.eval(item).many())
                    .collect();
                match ordered {
                    true => Val::Set(items),
                    false => Val::Bag(items),
                }
            }
            Expr::Name(name) => self.name(name),
            Expr::Not(inner) => match self.eval(inner) {
                Val::Bool(it) => Val::Bool(!it),
                other => unknown_from(&other, "not"),
            },
            Expr::If(condition, then, otherwise) => match self.eval(condition) {
                Val::Bool(true) => self.eval(then),
                Val::Bool(false) => self.eval(otherwise),
                other => unknown_from(&other, "the condition of an `if`"),
            },
            Expr::Let(name, value, body) => {
                let value = self.eval(value);
                let shadowed = self.bound.insert(name.clone(), value);
                let result = self.eval(body);
                match shadowed {
                    Some(old) => self.bound.insert(name.clone(), old),
                    None => self.bound.remove(name),
                };
                result
            }
            Expr::Binary(op, left, right) => self.binary(*op, left, right),
            Expr::Nav(target, name) => {
                let target = self.eval(target);
                self.navigate(&target, name)
            }
            Expr::Call {
                target,
                arrow,
                name,
                args,
                lambda,
            } => self.call(target.as_deref(), *arrow, name, args, lambda.as_ref()),
        }
    }

    /// A bare name: a variable in scope, `self`, or a property of the
    /// element the rule is about.
    fn name(&mut self, name: &str) -> Val {
        if let Some(value) = self.bound.get(name) {
            return value.clone();
        }
        // A name the body binds under one spelling and reads back under
        // another. Only where what it meant is bound: a property that
        // happens to be spelled like a slip still answers as itself.
        if let Some(value) = self.bound.get(meant(name)) {
            return value.clone();
        }
        if name == "self" {
            return self.self_.clone();
        }
        let target = self.implicit.clone().unwrap_or_else(|| self.self_.clone());
        self.navigate(&target, name)
    }

    fn binary(&mut self, op: Op, left: &Expr, right: &Expr) -> Val {
        // the three that answer without their second half
        let left = self.eval(left);
        match (op, &left) {
            (Op::And, Val::Bool(false)) => return Val::Bool(false),
            (Op::Or, Val::Bool(true)) => return Val::Bool(true),
            (Op::Implies, Val::Bool(false)) => return Val::Bool(true),
            _ => {}
        }
        let right = self.eval(right);
        match (op, &left, &right) {
            (Op::Eq, _, _) => equal(&left, &right),
            (Op::Ne, _, _) => match equal(&left, &right) {
                Val::Bool(it) => Val::Bool(!it),
                other => other,
            },
            (Op::And, Val::Bool(a), Val::Bool(b)) => Val::Bool(*a && *b),
            (Op::Or, Val::Bool(a), Val::Bool(b)) => Val::Bool(*a || *b),
            (Op::Xor, Val::Bool(a), Val::Bool(b)) => Val::Bool(a != b),
            (Op::Implies, Val::Bool(a), Val::Bool(b)) => Val::Bool(!a || *b),
            (Op::Lt, Val::Int(a), Val::Int(b)) => Val::Bool(a < b),
            (Op::Le, Val::Int(a), Val::Int(b)) => Val::Bool(a <= b),
            (Op::Gt, Val::Int(a), Val::Int(b)) => Val::Bool(a > b),
            (Op::Ge, Val::Int(a), Val::Int(b)) => Val::Bool(a >= b),
            (Op::Sub, Val::Int(a), Val::Int(b)) => Val::Int(a - b),
            (Op::Add, Val::Int(a), Val::Int(b)) => Val::Int(a + b),
            // `qualifiedName + '::' + escapedName()` -- the one thing
            // the specification adds strings for is building a name
            (Op::Add, Val::Str(a), Val::Str(b)) => Val::Str(format!("{a}{b}")),
            (Op::Range, Val::Int(a), Val::Int(b)) => Val::Set((*a..=*b).map(Val::Int).collect()),
            _ => match right.unknown() {
                Some(unknown) => unknown,
                None => unknown_from(&left, "an operand"),
            },
        }
    }

    /// `a.b`: the property `b` of everything `a` came to.
    fn navigate(&mut self, target: &Val, name: &str) -> Val {
        match target {
            Val::Unknown(_) => target.clone(),
            Val::Null => Val::Null,
            // OCL collects a property over a collection
            Val::Set(items) | Val::Bag(items) => {
                let mut out = Vec::new();
                for item in items {
                    // a collection never holds nothing -- `Set{null}`
                    // is the empty collection -- so what comes back is
                    // either one thing or several
                    match self.navigate(&item.clone(), name) {
                        Val::Set(more) | Val::Bag(more) => out.extend(more),
                        // and nothing at all where this one has no
                        // such thing: a feature with no value adds no
                        // valuation to the valuations of several
                        Val::Null => {}
                        one => out.push(one),
                    }
                }
                target.like(out)
            }
            Val::Elem(elem) => self.property(*elem, name),
            Val::Membership { owner, member } => self.membership_property(*owner, *member, name),
            other => unknown_from(other, &format!("`{name}` of it")),
        }
    }

    /// The operator an expression was written with, where it was.
    fn written_operator(&self, target: &Val) -> Option<String> {
        let Val::Elem(elem) = target else {
            return None;
        };
        self.ws
            .model()
            .maybe(*elem, "operator")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// The metaclass a value stands for, where it stands for one.
    fn kind_of(&self, value: &Val) -> Option<ElementKind> {
        match value {
            Val::Elem(elem) => Some(self.ws.model().kind(*elem)),
            Val::Membership { member, .. } => {
                Some(sysml_model::membership_kind(self.ws.model(), *member))
            }
            _ => None,
        }
    }

    /// One property of a membership the model keeps as containment.
    ///
    /// Only what the specification's own constraints navigate on one is
    /// answered; anything else is said to be unknown rather than guessed
    /// at, the way any property this model does not carry is.
    fn membership_property(&mut self, owner: ElementId, member: ElementId, name: &str) -> Val {
        match name {
            // what it relates, from either side.
            // `validateRedefinitionFeaturingTypes` reads `modelElement`
            // off what `resolveGlobal` answers with; no metaclass
            // declares such a property, and every other caller of
            // `resolveGlobal` in the metamodel writes `memberElement`.
            "memberElement"
            | "modelElement"
            | "ownedMemberElement"
            | "ownedMemberFeature"
            | "ownedRelatedElement"
            | "relatedElement" => Val::Elem(member),
            // Each membership metaclass names what it owns under a name
            // of its own -- `SubjectMembership::ownedSubjectParameter`,
            // `VariantMembership::ownedVariantUsage` -- and every one of
            // them is the member. The metaclass this membership stands
            // for is what says which of the names it answers to: the
            // `referenced` half of the pairs beside them names something
            // the membership does not own, and is not this.
            name if OWNED_MEMBER.contains(&name)
                && sysml_model::membership_kind(self.ws.model(), member)
                    .feature(name)
                    .is_some() =>
            {
                Val::Elem(member)
            }
            "membershipOwningNamespace"
            | "owningRelatedElement"
            | "owningNamespace"
            | "owner"
            | "owningType" => Val::Elem(owner),
            // `RequirementKind : RequirementConstraintMembership =
            // 'assume' { kind = 'assumption' } | 'require' { kind =
            // 'requirement' }`, and a `verify` and a `frame` are
            // requirements too. A transition's is which of its three
            // parts the member is, which the model works out from the
            // property the transition holds it under.
            "kind" => {
                let model = self.ws.model();
                match sysml_model::membership_kind(model, member) {
                    ElementKind::TransitionFeatureMembership => Val::Str(
                        sysml_model::transition_role(model, member)
                            .expect("it is one of the three because the transition holds it")
                            .to_string(),
                    ),
                    kind if kind.is_a(ElementKind::RequirementConstraintMembership) => {
                        match model.member_role(member) {
                            Some(Role::Assume) => Val::Str("assumption".to_string()),
                            _ => Val::Str("requirement".to_string()),
                        }
                    }
                    // `EntryActionMember : StateSubactionMembership =
                    // MemberPrefix kind = 'entry' ...`, and the same of
                    // `do` and `exit`: the keyword is the kind, and it
                    // is what made the member this membership at all.
                    // `isUnique(kind)` was asked of something said to
                    // be written nowhere, so two `entry` actions in one
                    // state passed.
                    ElementKind::StateSubactionMembership => Val::Str(
                        match model.member_role(member) {
                            Some(Role::Entry) => "entry",
                            Some(Role::Do) => "do",
                            _ => "exit",
                        }
                        .to_string(),
                    ),
                    kind => Val::Unknown(format!(
                        "`kind` of a `{}`, which the notation writes nowhere",
                        kind.name()
                    )),
                }
            }
            "memberName" => match self.ws.model().name(member) {
                Some(named) => Val::Str(named.to_string()),
                None => Val::Null,
            },
            // `public` unless the source wrote otherwise, which is what
            // the model records on the member
            "visibility" => Val::Str(
                match self.ws.model().member_visibility(member) {
                    Some(sysml_model::Vis::Private) => "private",
                    Some(sysml_model::Vis::Protected) => "protected",
                    _ => "public",
                }
                .to_string(),
            ),
            _ => Val::Unknown(format!(
                "`{name}` of a membership, which this model keeps as the containment it stands for"
            )),
        }
    }

    /// What features `elem`: what a `featured by` writes, else the type that
    /// owns it as a feature -- and where nothing does either, what features
    /// the feature it is written inside.
    ///
    /// That last step tells a multiplicity apart from a feature. A type owns
    /// its multiplicity through an `OwningMembership` and not a
    /// `FeatureMembership`, so a multiplicity has no `owningType` and is
    /// featured wherever its feature is -- which is what
    /// `validateFeatureMultiplicityDomain` asks for, and
    /// `validateClassifierMultiplicityDomain` from the other side.
    ///
    /// A chain is featured where its first step is. Both walks end: the first
    /// climbs the ownership tree, the second reads a `chainingFeature`, which
    /// a connector end carries and the `u.v` of an expression `x.u.v`.
    /// `deriveFeatureFeaturingType` gives a chain the featurings it owns and
    /// those of its first step, so what it is written inside adds nothing.
    fn collect_featuring_types(&mut self, elem: ElementId, into: &mut Vec<ElementId>) {
        let model = self.ws.model();
        let written: Vec<ElementId> = model
            .owned(elem)
            .iter()
            .copied()
            .filter(|&it| model.kind(it).is_a(ElementKind::TypeFeaturing))
            .flat_map(|it| model.featuring_type(it))
            .copied()
            .collect();
        let owner = model.owner(elem);
        let owns_it_as_a_feature = owner.is_some_and(|_| {
            sysml_model::membership_kind(model, elem).is_a(ElementKind::FeatureMembership)
        });
        let inside = owner.filter(|&it| model.kind(it).is_a(ElementKind::Feature));
        let first_step = match model.maybe(elem, "chainingFeature") {
            Some(Value::RefList(chain)) => chain.first().copied(),
            _ => None,
        };
        // `checkFeatureOwnedCrossFeatureTypeFeaturing`: the cross feature a
        // binary association's end owns is featured by the other end's types.
        // shortcut: an N-ary association's cross features are featured by a
        // cartesian product the pilot builds and this does not; they fall to
        // the owning end below, as before.
        let other_end = inside
            .filter(|&end| written.is_empty() && self.ws.owned_cross_feature(end) == Some(elem))
            .and_then(|end| {
                let ends = self.ws.own_ends(model.owner(end)?);
                (ends.len() == 2).then(|| ends.into_iter().find(|&it| it != end))?
            });
        if let Some(other) = other_end {
            if let Val::Set(types) = self.property(other, "type") {
                for it in types {
                    if let Val::Elem(it) = it {
                        into.push(it);
                    }
                }
            }
            return;
        }
        match (written.is_empty(), owns_it_as_a_feature, inside) {
            (false, _, _) => into.extend(written),
            (true, true, _) => into.extend(owner),
            // a chain is found where its first step is and nowhere else:
            // the `u.v` of `x.u.v` is no feature of what the expression
            // holding it is a feature of
            (true, false, Some(inside)) if first_step.is_none() => {
                self.collect_featuring_types(inside, into);
            }
            (true, false, _) => {}
        }
        if let Some(step) = first_step {
            self.collect_featuring_types(step, into);
        }
    }

    /// The name an element answers to from the root namespace, or null
    /// where it has none: an unnamed element, or one inside one.
    fn qualified_name(&self, elem: ElementId) -> Val {
        let model = self.ws.model();
        let mut segments = Vec::new();
        let mut at = Some(elem);
        while let Some(it) = at.filter(|&it| it != self.ws.root) {
            let Some(named) = model.name(it) else {
                return Val::Null;
            };
            segments.push(named);
            at = model.owner(it);
        }
        segments.reverse();
        match segments.is_empty() {
            // the root namespace is what every other name is read from
            // and answers to no name of its own
            true => Val::Null,
            false => Val::Str(segments.join("::")),
        }
    }

    /// The element a qualified name names, read from the root.
    fn global(&mut self, qualified: &str) -> Option<ElementId> {
        self.ws.named_globally(qualified)
    }

    /// Whether a name written inside `connector`'s own statement resolved
    /// to nothing -- which, among what a connector writes, is an end.
    fn an_end_resolves_to_nothing(&self, connector: ElementId) -> bool {
        let (Some(file), Some((written, _))) = (
            self.ws.element_file(connector),
            self.ws.element_ranges(connector),
        ) else {
            return false;
        };
        self.ws
            .unresolved()
            .iter()
            .any(|it| it.file == file && written.contains_range(it.range))
    }

    /// One property of one element, or [`Val::Unknown`] where this model
    /// does not carry it.
    fn property(&mut self, elem: ElementId, name: &str) -> Val {
        // `Expression::function` is "the Function that types this
        // Expression", and it redefines `Step::behavior`, which
        // redefines `Feature::type`. An operator expression is typed by
        // no membership -- its instantiated type is worked out from the
        // symbol -- so reading it as a type finds nothing. It is the
        // same question `instantiatedType()` answers, kept where the
        // answer is a function.
        if name == "function" && self.ws.model().kind(elem).is_a(ElementKind::Expression) {
            let invoked = self.operation(&Val::Elem(elem), "instantiatedType", &[]);
            return match invoked {
                Val::Elem(it) if self.ws.model().kind(it).is_a(ElementKind::Function) => {
                    Val::Elem(it)
                }
                _ => Val::Null,
            };
        }
        let model = self.ws.model();
        // `Function::isModelLevelEvaluable` is derived, the metamodel
        // states no derivation for it, and no function in the Kernel
        // Function Library writes it -- so read off the model alone it
        // is false of every function there is, and every constraint
        // asking whether an expression can be evaluated says no. The
        // specification's own operator table has the column.
        let evaluable = || {
            if name != "isModelLevelEvaluable" || !model.kind(elem).is_a(ElementKind::Function) {
                return None;
            }
            let stated = crate::evaluable_at_model_level(&self.ws.qualified_name_of(elem));
            // The functions that are so are the Kernel Function Library's:
            // one a model declares is not, whatever it comes to.
            let own = (!self.ws.in_library(elem)).then_some(false);
            stated.or(own)
        };
        if let Some(evaluable) = evaluable() {
            return Val::Bool(evaluable);
        }
        // A connector's ends are what its operands resolved to, and an
        // operand that resolved to nothing is no end at all: counted, it
        // says `succession step1 then camera.focusedState;` relates one
        // feature, which is not what the model says but what the
        // workspace failed to find. The name is reported as unresolved
        // already; the count is not this model's to be judged by.
        if matches!(
            name,
            "relatedFeature"
                | "relatedElement"
                | "connectorEnd"
                | "sourceFeature"
                | "targetFeature"
                | "target"
                | "source"
        ) && self.ws.model().kind(elem).is_a(ElementKind::Connector)
            && self.an_end_resolves_to_nothing(elem)
        {
            return Val::Unknown(format!(
                "an end of `{}` resolves to nothing",
                self.ws.qualified_name_of(elem)
            ));
        }
        let model = self.ws.model();
        let name = written_as_meant(model.kind(elem), name);
        // What the metamodel calls an owned X is an owned element that
        // is an X, and an owning Y the owner where the owner is a Y.
        // Both are the containment the model does keep.
        // `alias A for B { doc /* ... */ }` owns the annotation that owns
        // its documentation, with no membership between them
        if name == "ownedAnnotatingElement" {
            let annotating = model
                .owned(elem)
                .iter()
                .find(|&&it| model.kind(it).is_a(ElementKind::AnnotatingElement));
            return annotating.map_or(Val::Null, |&it| Val::Elem(it));
        }
        if let Some(kind) = owned_kind(name) {
            // A relationship that is not itself a feature -- a typing, a subsetting,
            // an import -- is an owned relationship outright. Everything else is a
            // *member*, owned through a membership the model keeps as the containment
            // itself, so the membership is put back together here. A connector is
            // both, and it is the feature half that says how it is owned.
            let owned: Vec<Val> = model
                .owned(elem)
                .iter()
                .filter_map(|&child| {
                    if is_bare_relationship(model.kind(child)) {
                        return model.kind(child).is_a(kind).then_some(Val::Elem(child));
                    }
                    let member = Val::Membership {
                        owner: elem,
                        member: child,
                    };
                    // Every membership is a relationship, so asked for
                    // relationships at large the answer is every child
                    // and which membership each stands for need not be
                    // worked out. It is the most asked-for property
                    // there is, and working it out is the walk that
                    // `membership_kind` does.
                    if kind == ElementKind::Relationship {
                        return Some(member);
                    }
                    sysml_model::membership_kind(model, child)
                        .is_a(kind)
                        .then_some(member)
                })
                .collect();
            // Owning none of them is not "cannot say", though the builder
            // reifies some of the abstract syntax's relationships and not
            // others: the published abstract syntax says a literal is written
            // closed on itself, owning nothing, and "cannot say" would cost
            // a great many answers over the corpus.
            //
            // What the metamodel declares single-valued answers with the value rather
            // than a collection of one.
            if model
                .kind(elem)
                .feature(name)
                .is_some_and(|meta| !meta.many)
            {
                return owned.into_iter().next().unwrap_or(Val::Null);
            }
            return Val::Set(owned);
        }
        // An owning Y is the owner where the owner is a Y, and the
        // membership an element is owned through is the one standing for
        // that containment. A relationship is owned without one.
        if let Some(kind) = owning_kind(name) {
            let Some(owner) = model.owner(elem) else {
                return Val::Null;
            };
            if kind.is_a(ElementKind::Relationship) {
                if is_bare_relationship(model.kind(elem)) {
                    return Val::Null;
                }
                let membership = Val::Membership {
                    owner,
                    member: elem,
                };
                return match self.kind_of(&membership) {
                    Some(actual) if actual.is_a(kind) => membership,
                    _ => Val::Null,
                };
            }
            return match model.kind(owner).is_a(kind) {
                true => Val::Elem(owner),
                false => Val::Null,
            };
        }
        // `Usage::definition` -- "the Definitions that are types of this Usage"
        // -- and the narrower names beside it. The metamodel states each in prose
        // and none in OCL, so nothing the evaluation reads can work them out;
        // each is the usage's types of the kind its own metaclass declares,
        // whether the source wrote the type or the standard implied it.
        let typed_by = TYPED_BY
            .contains(&name)
            .then(|| model.kind(elem).feature(name).map(|meta| meta.ty))
            .flatten();
        if let Some(sysml_model::FeatureType::Class(of)) = typed_by {
            return self.typed_by(elem, of);
        }
        // A conjugated port definition is declared inside the port it
        // is the conjugate of, which is how the metamodel states its
        // `originalPortDefinition`: "the `owningNamespace` of the
        // `ConjugatedPortDefinition`". A port conjugation states a
        // property of the same name meaning the other end of itself,
        // and the model holds that one, so the two are told apart by
        // what is being asked rather than by the name.
        if name == "originalPortDefinition"
            && model.kind(elem).is_a(ElementKind::ConjugatedPortDefinition)
        {
            return model.owner(elem).map_or(Val::Null, Val::Elem);
        }
        // An annotation is owned by the annotating element -- the comment,
        // the metadata usage -- or, in the body of a relationship, by the
        // relationship it annotates.
        if name == "owningAnnotatedElement" && model.kind(elem).is_a(ElementKind::Annotation) {
            return model
                .owner(elem)
                .filter(|&it| !model.kind(it).is_a(ElementKind::AnnotatingElement))
                .map_or(Val::Null, Val::Elem);
        }
        // The one derived property of a Type the metamodel states in
        // prose alone: it "indicates whether this Type has an
        // ownedConjugator", and a conjugator is a Conjugation the type
        // owns. `class B conjugates A;` writes one; the statement form
        // gives it to the namespace instead, and by the standard's own
        // account that leaves the type it names unconjugated.
        if name == "isConjugated" && model.kind(elem).is_a(ElementKind::Type) {
            return Val::Bool(
                model
                    .owned(elem)
                    .iter()
                    .any(|&child| model.kind(child).is_a(ElementKind::Conjugation)),
            );
        }
        // The connectors that relate this feature, from either end.
        // The metamodel writes both as ends owned by an association, so
        // no metaclass declares them, and the model keeps a connector's
        // related features rather than a feature's connectors -- so the
        // answer is found by looking the other way about.
        if matches!(name, "sourceConnector" | "targetConnector")
            && model.kind(elem).is_a(ElementKind::Feature)
        {
            // the first related feature is what a connector goes from,
            // and the rest are what it goes to
            let from = name == "sourceConnector";
            return Val::Set(
                model
                    .ids()
                    .filter(|&it| model.kind(it).is_a(ElementKind::Connector))
                    .filter(|&it| {
                        let mut related = model.related_feature(it).iter();
                        match from {
                            true => related.next() == Some(&elem),
                            false => related.skip(1).any(|&at| at == elem),
                        }
                    })
                    .map(Val::Elem)
                    .collect(),
            );
        }
        // What a transition runs from and to. The metamodel reads the
        // first off a membership the transition holds beside its
        // features -- `sourceFeature()`, "the first ownedMembership that
        // is not a FeatureMembership" -- and the second off the
        // succession it owns. This model keeps both where the succession
        // keeps them, as the two things it relates, so that is where
        // both are read: derived as written, `source` was null of every
        // transition there is, and a constraint that begins `source <>
        // null and ...` held of all of them.
        if matches!(name, "source" | "target") && model.kind(elem) == ElementKind::TransitionUsage {
            return transition_end(model, elem, name == "source").map_or(Val::Null, Val::Elem);
        }
        // And the same the other way about: the transitions that leave
        // an action and the ones that arrive at it. Each is an end the
        // association owns -- `A_source_outgoingTransition` -- so no
        // metaclass declares it, and
        // `validateStateUsageParallelSubactions` asks for both.
        if matches!(name, "incomingTransition" | "outgoingTransition")
            && model.kind(elem).is_a(ElementKind::ActionUsage)
        {
            let leaves = name == "outgoingTransition";
            return Val::Set(
                model
                    .ids()
                    .filter(|&it| model.kind(it) == ElementKind::TransitionUsage)
                    .filter(|&it| transition_end(model, it, leaves) == Some(elem))
                    .map(Val::Elem)
                    .collect(),
            );
        }
        // A property no metaclass declares, because the association
        // that has it owns the end: `Feature::typing` is "the
        // FeatureTypings for which a certain Feature is the
        // typedFeature". The model keeps the relationship, so the
        // answer is found by looking the other way about, the way
        // `sourceConnector` is above.
        if let Some(&(end, ..)) = REVERSE_ENDS.iter().find(|(end, ..)| *end == name) {
            let found: Vec<ElementId> =
                self.ws.reverse_ends(index_reverse_ends, end, elem).to_vec();
            // `A_valuation_featureWithValue` gives a feature at most one
            // valuation, and the constraints read it as the one thing it
            // is: `f.valuation <> null implies
            // f.valuation.value.isModelLevelEvaluable`. Answered as a
            // collection, it was never null and what it led to was never
            // a truth value.
            if ONE_AT_MOST.contains(&end) {
                return found.first().map_or(Val::Null, |&it| Val::Elem(it));
            }
            return Val::Set(found.into_iter().map(Val::Elem).collect());
        }
        // "The Types that feature this Feature". The metamodel derives
        // it from a `featuring` that no metaclass declares, so the
        // derivation cannot be read -- but the metamodel says what it
        // comes to all the same, in `Feature::isFeaturingType`: "if not
        // isVariable then type = owningType".
        if name == "featuringType" && model.kind(elem).is_a(ElementKind::Feature) {
            let mut them = Vec::new();
            self.collect_featuring_types(elem, &mut them);
            return Val::Set(them.into_iter().map(Val::Elem).collect());
        }
        // `FlowDefinition::flowEnd` is declared derived and derived
        // nowhere, and what it comes to is in the declaration: it
        // redefines `Association::associationEnd`, "the Usages that
        // define the things related by the FlowDefinition". Read as the
        // `FlowEnd`s a definition owns -- KerML's reading of a `Flow`,
        // which is a connector -- it was empty of every definition
        // written `end a; end b; end c;`, and "may not have more than
        // two" held of all of them.
        if name == "flowEnd" && model.kind(elem).is_a(ElementKind::FlowDefinition) {
            return self.property(elem, "associationEnd");
        }
        // Every membership in a namespace: the containments it keeps
        // and what its imports bring in. The metamodel derives it as a
        // union of the two, and the resolver works out what an import
        // brings in for name lookup already.
        if name == "membership" && model.kind(elem).is_a(ElementKind::Namespace) {
            let mut all: Vec<Val> = model
                .owned(elem)
                .iter()
                // an import is a relationship and not a membership, so
                // it is not one of them however many it brings in
                .filter(|&&member| !is_bare_relationship(model.kind(member)))
                .map(|&member| Val::Membership {
                    owner: elem,
                    member,
                })
                .collect();
            for member in self.ws.imported_members(elem) {
                all.push(Val::Membership {
                    owner: elem,
                    member,
                });
            }
            return Val::Set(once_each(all));
        }
        // The memberships a type inherits. The metamodel works this out through
        // five operations that call one another over every supertype, and no
        // depth of evaluation completes them: two thirds of every operation the
        // check invoked went on that chain, to arrive at "cannot say". The
        // resolver walks the same specializations to find a name, so that walk is
        // the answer.
        if name == "inheritedMembership" && model.kind(elem).is_a(ElementKind::Type) {
            return Val::Set(self.inherited(elem));
        }
        if name == "owner" {
            return match model.owner(elem) {
                Some(owner) => Val::Elem(owner),
                None => Val::Null,
            };
        }
        // `owningNamespace.qualifiedName + '::' + escapedName()`, one
        // namespace at a time, through an `escapedName()` the metamodel
        // writes with `indexOf`. The resolver spells the same name to
        // resolve one, so that is the answer -- and null where anything
        // along the way has no name, which is where the derivation's own
        // `null` would have propagated from.
        if name == "qualifiedName" {
            return self.qualified_name(elem);
        }
        // What an element was written with, which the model keeps on the
        // element rather than on the membership standing over it --
        // `private import P::*` says the import is private, and the
        // default the standard gives a member is `public`.
        if name == "visibility" && model.kind(elem).feature(name).is_some() {
            // Writing nothing means `public` of a member and `private`
            // of an import: what a namespace declares is visible from
            // outside it, and what it brings in is not passed on.
            let unwritten = match model.kind(elem).is_a(ElementKind::Import) {
                true => sysml_model::Vis::Private,
                false => sysml_model::Vis::Public,
            };
            let visibility = model.member_visibility(elem).unwrap_or(unwritten);
            return Val::Str(visibility.keyword().to_string());
        }
        // `Usage::mayTimeVary` redefines `Feature::isVariable`, and
        // `deriveUsageMayTimeVary` says what it is: a usage may vary over
        // time where what owns it is an occurrence, whatever the text
        // wrote. So nothing held answers for either name -- `:=` makes
        // no usage variable, and `validateFeatureValueIsInitial` is how
        // an initial value on one that cannot vary is reported.
        let of_a_usage = model.kind(elem).is_a(ElementKind::Usage);
        let unsaid_of_an_end =
            of_a_usage && model.flag(elem, "isEnd") && !model.flag(elem, "isConstant");
        if matches!(name, "isVariable" | "mayTimeVary") && of_a_usage {
            return self.may_time_vary(elem);
        }
        // "A Usage parsed with isEnd = true for which mayTimeVary = true
        // must also have isConstant set to true, even though this is not
        // explicitly notated in the textual notation" -- the note the
        // grammar puts under `ValuePart`. So the end of a connection is
        // constant without saying so, and the end of a binding, which
        // may not vary, is not.
        if name == "isConstant" && unsaid_of_an_end {
            if let Val::Bool(true) = self.may_time_vary(elem) {
                return Val::Bool(true);
            }
        }
        let model = self.ws.model();
        // A property that redefines another is the one a model holds:
        // `Subsetting::subsettedFeature` redefines `Specialization::general`, and
        // a constraint written of the general one asks about the same thing.
        //
        // `maybe` rather than `get`, because this is the one place where any
        // property may fairly be asked of any element: the abstract syntax a
        // constraint reaches through is the specification's rather than this
        // model's. Many pairs go through here that the
        // metaclass does not have, and none is a misspelling.
        let held = model.maybe(elem, name).or_else(|| {
            redefining(model.kind(elem), name).and_then(|under| model.maybe(elem, under))
        });
        match held {
            Some(Value::Bool(it)) => Val::Bool(*it),
            Some(Value::String(it)) => Val::Str(it.clone()),
            Some(Value::EnumLit(it)) => Val::Str(it.to_string()),
            Some(Value::Int(it)) => Val::Int(*it),
            Some(Value::Real(_)) => Val::Unknown(format!("`{name}` holds a real number")),
            Some(Value::Ref(it)) => Val::Elem(*it),
            Some(Value::RefList(them)) => Val::Set(them.iter().map(|&it| Val::Elem(it)).collect()),
            // A derived property is never stored -- the metamodel says
            // so -- and what answers for it is the specification's own
            // account of how it is worked out.
            // A flag the builder reads off the source for every
            // metaclass that has it: nothing written is the model
            // saying what the specification declares the default to be,
            // and the metamodel states that beside the property.
            None if (sysml_model::BUILT_FLAGS.contains(&name) || WRITTEN_FLAGS.contains(&name))
                && model
                    .kind(elem)
                    .feature(name)
                    .is_some_and(|meta| meta.default.is_some()) =>
            {
                Val::Bool(
                    model
                        .kind(elem)
                        .feature(name)
                        .and_then(|meta| meta.default)
                        .expect("the arm this matched"),
                )
            }
            // `direction` is the one property of a feature the builder
            // reads off every declaration that can carry one, and the
            // notation writes it only where it holds: `in`, `out` and
            // `inout` are all there is to write, and a feature written
            // without one has none. The metamodel declares it optional
            // and states no default, so nothing written is the model
            // saying it is null rather than the model being silent.
            None if name == "direction" && model.kind(elem).feature(name).is_some() => Val::Null,
            // A name is the same: `Identification = ( '<'
            // declaredShortName = NAME '>' )? ( declaredName = NAME )?`,
            // read off every declaration there is, and an element
            // written without one has none. Said to be not built, "must
            // have no declared name" could be answered of nothing.
            None if matches!(name, "declaredName" | "declaredShortName") => Val::Null,
            None => match self.derive(elem, name) {
                Some(value) => value,
                // A property the metaclass does not declare at all is not one this model
                // fails to build. Some are the specification asking for something that is
                // not there -- `connectorEnds` where the metamodel declares `connectorEnd`
                // -- and some are navigations it writes as an association end rather than
                // an attribute. Either way the fault is not here.
                None if self.ws.model().kind(elem).feature(name).is_none() => {
                    Val::Unknown(format!(
                        "the metamodel declares no `{name}` on `{}`",
                        self.ws.model().kind(elem).name()
                    ))
                }
                // A property with nothing under it is not an empty one.
                // Whether the builder would have filled it in is not
                // something the absence can say -- `relatedFeature` is
                // kept for some metaclasses and not others -- and
                // reading it as empty is how a checker comes to report a
                // violation of a model that never said anything of the
                // sort.
                None => Val::Unknown(format!(
                    "`{name}` is part of the abstract syntax that this model does not build here"
                )),
            },
        }
    }

    /// Every membership a type inherits; see
    /// [`Workspace::inherited_memberships`].
    fn inherited(&mut self, elem: ElementId) -> Vec<Val> {
        self.ws
            .inherited_memberships(elem)
            .into_iter()
            .map(|(owner, member)| Val::Membership { owner, member })
            .collect()
    }

    /// `deriveUsageMayTimeVary`, of one usage:
    ///
    /// ```text
    /// mayTimeVary =
    ///     owningType <> null and
    ///     owningType.specializesFromLibrary('Occurrences::Occurrence') and
    ///     not (
    ///         isPortion or
    ///         specializesFromLibrary('Links::SelfLink') or
    ///         specializesFromLibrary('Occurrences::HappensLink') or
    ///         isComposite and specializesFromLibrary('Actions::Action')
    ///     )
    /// ```
    ///
    /// Read in two halves, because of `isComposite`: the builder says it
    /// of every usage a declaration can make composite, and a usage that
    /// holds nothing for it is one stood up as a parameter or an end,
    /// which is referential. Asked through the derivation as written,
    /// "not built" there left every constraint about a variable feature
    /// answered only in part.
    fn may_time_vary(&mut self, usage: ElementId) -> Val {
        static HALVES: OnceLock<(Expr, Expr)> = OnceLock::new();
        let (varies, acts) = HALVES.get_or_init(|| {
            let read = |ocl| ocl::parse(ocl).expect("written here, in what this reads");
            (
                read(
                    "owningType <> null and \
                     owningType.specializesFromLibrary('Occurrences::Occurrence') and \
                     not (isPortion or specializesFromLibrary('Links::SelfLink') or \
                     specializesFromLibrary('Occurrences::HappensLink'))",
                ),
                read("specializesFromLibrary('Actions::Action')"),
            )
        });
        if self.depth >= DEPTH {
            return Val::Unknown("`mayTimeVary` is derived too deep to follow".to_string());
        }
        let composite = self.ws.model().flag(usage, "isComposite");
        let mut scope = Scope {
            ws: self.ws,
            bound: HashMap::new(),
            self_: Val::Elem(usage),
            implicit: None,
            depth: self.depth + 1,
            present: self.present,
        };
        let varies = scope.eval(varies);
        let acts = match varies {
            Val::Bool(true) if composite => scope.eval(acts),
            _ => Val::Bool(false),
        };
        match (varies, acts) {
            (Val::Bool(true), Val::Bool(acts)) => Val::Bool(!acts),
            (Val::Bool(true), unknown) | (unknown, _) => unknown,
        }
    }

    /// A derived property, worked out the way the specification says.
    ///
    /// The derivation is evaluated of the element itself, in a scope of
    /// its own: what it says is about that element, not about whatever
    /// lambda the navigation happened to be inside.
    fn derive(&mut self, elem: ElementId, name: &str) -> Option<Val> {
        let kind = self.ws.model().kind(elem);
        // A derivation that reads another goes one level deeper. Past
        // four the answer has stopped improving, and the bound is what
        // keeps two properties derived from each other from going round
        // for ever.
        let mut wanted = name;
        let found = loop {
            let hit = derivations()
                .iter()
                .find(|(about, property, _)| property == wanted && kind.is_a(*about));
            match (hit, redefined_property(kind, wanted)) {
                (Some(hit), _) => break Some(hit),
                (None, Some(up)) => wanted = up,
                (None, None) => break None,
            }
        };
        let (_, _, body) = found.filter(|_| self.depth < DEPTH)?;
        let mut scope = Scope {
            ws: self.ws,
            bound: HashMap::new(),
            self_: Val::Elem(elem),
            implicit: None,
            depth: self.depth + 1,
            present: self.present,
        };
        Some(scope.eval(body))
    }

    fn call(
        &mut self,
        target: Option<&Expr>,
        arrow: bool,
        name: &str,
        args: &[Expr],
        lambda: Option<&(String, Box<Expr>)>,
    ) -> Val {
        let target = match target {
            Some(expr) => self.eval(expr),
            None => self.implicit.clone().unwrap_or_else(|| self.self_.clone()),
        };
        // A name read from the root namespace does not depend on where
        // it is read from, and the metamodel writes `resolveGlobal` of
        // things that are not there to read it from: `Feature::canAccess`
        // writes it of `subsettingFeature`, which is a property of a
        // Subsetting and not of the Feature the operation is about.
        if name != "resolveGlobal" {
            if let Some(unknown) = target.unknown() {
                return unknown;
            }
        }
        // Read as meant before it is dispatched, so that both the
        // operations written here and those the metamodel defines are
        // found under the name the specification's own body calls them.
        let name = meant(name);
        // a collection operation reads its target as many things; an
        // operation on an element reads it as one
        if arrow || COLLECTION.contains(&name) {
            return self.collection(&target, name, args, lambda);
        }
        // `supertypes(excludeImplied)->reject(...).nonPrivateMemberships(...)`
        // -- an operation written of many things is written of each of
        // them, the way a property read of many is read of each.
        if let Val::Set(items) | Val::Bag(items) = &target {
            let mut out = Vec::new();
            for item in items.clone() {
                match self.operation(&item, name, args) {
                    Val::Set(more) | Val::Bag(more) => out.extend(more),
                    one => out.push(one),
                }
            }
            return target.like(out);
        }
        self.operation(&target, name, args)
    }

    /// The collection operations, over whatever the target came to.
    fn collection(
        &mut self,
        target: &Val,
        name: &str,
        args: &[Expr],
        lambda: Option<&(String, Box<Expr>)>,
    ) -> Val {
        let items = target.many();
        // The operations that take one. Evaluated here so that an
        // argument nothing can answer stops the operation rather than
        // being compared against and found unequal, which would make an
        // unknown come out as a definite `false`.
        const TAKES: [&str; 7] = [
            "at",
            "including",
            "excluding",
            "includes",
            "excludes",
            "union",
            "intersection",
        ];
        let taken = if TAKES.contains(&name) {
            let argument = self.argument(args);
            if let Some(unknown) = argument.unknown() {
                return unknown;
            }
            argument
        } else {
            Val::Null
        };
        match name {
            "size" => Val::Int(items.len() as i64),
            "isEmpty" => Val::Bool(items.is_empty()),
            "notEmpty" => Val::Bool(!items.is_empty()),
            // A `Set` and an `OrderedSet` hold each value once; a `Bag`
            // and a `Sequence` hold what they were given.
            // and a `Set` and a `Bag` keep no order, which is what
            // comparing two of them depends on
            "asSet" => Val::Bag(once_each(items.iter().flat_map(Val::many).collect())),
            "asOrderedSet" => Val::Set(once_each(items.iter().flat_map(Val::many).collect())),
            "asBag" => Val::Bag(items.iter().flat_map(Val::many).collect()),
            "asSequence" => Val::Set(items.iter().flat_map(Val::many).collect()),
            "flatten" => target.like(items.iter().flat_map(Val::many).collect()),
            "first" => items.first().cloned().unwrap_or(Val::Null),
            "last" => items.last().cloned().unwrap_or(Val::Null),
            "at" => match taken {
                // OCL counts from one
                Val::Int(index) if index >= 1 => {
                    items.get(index as usize - 1).cloned().unwrap_or(Val::Null)
                }
                other => unknown_from(&other, "the index of `at`"),
            },
            // `relatedFeature->subSequence(2, relatedFeature->size())`
            // is how a connector says every end but the first. Counted
            // from one and taking both ends, as OCL does.
            "subSequence" => {
                let [first, last] = args else {
                    return Val::Unknown(
                        "`subSequence` written without the two ends it takes".to_string(),
                    );
                };
                let (first, last) = (self.eval(first), self.eval(last));
                let (from, to) = match (&first, &last) {
                    (Val::Int(from), Val::Int(to)) => (*from, *to),
                    (other, Val::Int(_)) | (_, other) => {
                        return unknown_from(other, "an end of `subSequence`")
                    }
                };
                // one past the end is the empty sequence, which is what
                // `subSequence(2, 1)` of a single related feature says
                if from < 1 || to < from - 1 {
                    return Val::Unknown(format!(
                        "`subSequence({from}, {to})`, which is no part of a sequence"
                    ));
                }
                Val::Set(
                    items
                        .iter()
                        .take(to as usize)
                        .skip(from as usize - 1)
                        .cloned()
                        .collect(),
                )
            }
            "including" => {
                let mut out = items;
                out.push(taken);
                target.like(out)
            }
            "excluding" => {
                let dropped = taken;
                target.like(
                    items
                        .into_iter()
                        .filter(|item| equal(item, &dropped) != Val::Bool(true))
                        .collect(),
                )
            }
            "includes" | "excludes" => {
                let wanted = taken;
                let found = items
                    .iter()
                    .any(|item| equal(item, &wanted) == Val::Bool(true));
                Val::Bool(if name == "includes" { found } else { !found })
            }
            "union" => {
                let mut out = items;
                out.extend(taken.many());
                target.like(once_each(out))
            }
            "intersection" => {
                let other = taken.many();
                target.like(
                    items
                        .into_iter()
                        .filter(|item| other.iter().any(|it| equal(item, it) == Val::Bool(true)))
                        .collect(),
                )
            }
            "isUnique" => {
                // written over a lambda, and what it says is that no two
                // of them agree
                let mut seen: Vec<Val> = Vec::new();
                for item in items {
                    // `->isUnique()` with nothing written at all says
                    // no two of the elements agree; anything written is
                    // read of each of them
                    let value = match (lambda, args) {
                        (None, []) => item,
                        _ => self.over(&item, args, lambda),
                    };
                    if let Some(unknown) = value.unknown() {
                        return unknown;
                    }
                    if seen.iter().any(|it| equal(it, &value) == Val::Bool(true)) {
                        return Val::Bool(false);
                    }
                    seen.push(value);
                }
                Val::Bool(true)
            }
            "selectByKind" | "selectAsKind" => {
                let Some(kind) = args.first().and_then(metaclass_named) else {
                    return Val::Unknown(format!("`{name}` of a kind this does not know"));
                };
                let kept: Vec<Val> = items
                    .into_iter()
                    .filter(|item| self.kind_of(item).is_some_and(|it| it.is_a(kind)))
                    .collect();
                // Keeping none of them is the ambiguous answer where the
                // model has no element of that kind anywhere: an
                // implicit conjugated port definition is not absent from
                // one port, it is absent from this toolchain.
                // A membership is put back together from the
                // containment rather than built, so it is in no such
                // tally: keeping none of them means there are none.
                if kept.is_empty()
                    && !kind.is_a(ElementKind::Membership)
                    && !self.present.contains(&kind)
                {
                    return Val::Unknown(format!(
                        "no `{}` is built anywhere in this model",
                        kind.name()
                    ));
                }
                target.like(kept)
            }
            "closure" => {
                // The transitive closure: the body read of each element, then of
                // everything that comes back, until nothing new turns up.
                //
                // What it started from is in the answer too. `allRedefinedFeatures()`
                // ends `->prepend(self)`, and without it says nothing a feature redefines
                // directly -- which is all that nearly every feature redefines.
                let mut found: Vec<Val> = items.clone();
                let mut queue = items;
                while let Some(item) = queue.pop() {
                    let value = self.over(&item, args, lambda);
                    if let Some(unknown) = value.unknown() {
                        return unknown;
                    }
                    for next in value.many() {
                        if !found.iter().any(|it| equal(it, &next) == Val::Bool(true)) {
                            found.push(next.clone());
                            queue.push(next);
                        }
                    }
                }
                target.like(found)
            }
            "forAll" | "exists" | "select" | "reject" | "collect" | "any" => {
                let mut kept = Vec::new();
                for item in items {
                    let value = self.over(&item, args, lambda);
                    if let Some(unknown) = value.unknown() {
                        return unknown;
                    }
                    match (name, &value) {
                        // "the result is flattened": a `collect` whose
                        // body comes to many things adds each of them,
                        // not the collection they arrived in
                        ("collect", Val::Set(more) | Val::Bag(more)) => kept.extend(more.clone()),
                        ("collect", _) => kept.push(value),
                        ("forAll", Val::Bool(false)) => return Val::Bool(false),
                        ("exists", Val::Bool(true)) => return Val::Bool(true),
                        ("select", Val::Bool(true)) | ("any", Val::Bool(true)) => kept.push(item),
                        ("reject", Val::Bool(false)) => kept.push(item),
                        ("forAll" | "exists" | "select" | "reject" | "any", Val::Bool(_)) => {}
                        _ => return unknown_from(&value, &format!("the body of `{name}`")),
                    }
                }
                match name {
                    "forAll" => Val::Bool(true),
                    "exists" => Val::Bool(false),
                    "any" => kept.first().cloned().unwrap_or(Val::Null),
                    // what is collected over a set has no order, as what
                    // is selected from one has none
                    _ => target.like(kept),
                }
            }
            _ => Val::Unknown(format!("`->{name}` is not implemented")),
        }
    }

    /// A lambda body, over one element of a collection.
    fn over(&mut self, item: &Val, args: &[Expr], lambda: Option<&(String, Box<Expr>)>) -> Val {
        let Some((bound, body)) = lambda else {
            // `->exists(not oclIsKindOf(OwningMembership))` names no
            // variable: OCL reads the body of each element in turn, and
            // that is what an unqualified name in it stands for.
            let [body] = args else {
                return Val::Unknown(
                    "a collection operation written with more than one body".to_string(),
                );
            };
            let outer = self.implicit.replace(item.clone());
            let result = self.eval(body);
            self.implicit = outer;
            return result;
        };
        let shadowed = self.bound.insert(bound.clone(), item.clone());
        let result = self.eval(body);
        match shadowed {
            Some(old) => self.bound.insert(bound.clone(), old),
            None => self.bound.remove(bound),
        };
        result
    }

    /// An operation on one thing rather than on a collection of them.
    fn operation(&mut self, target: &Val, name: &str, args: &[Expr]) -> Val {
        match name {
            // `oclIsType` is the metamodel's own spelling, used in three constraints
            // and nowhere defined; `oclIsTypeOf`, the exact question, it never writes
            // at all. What it means is the kind question:
            // `validateObjectiveMembershipOwningType` asks that the owning type "be a
            // CaseDefinition or CaseUsage", and all twenty-nine objectives in the
            // corpus are owned by a subtype, none of them exactly a `CaseDefinition`.
            "oclIsKindOf" | "oclIsTypeOf" | "oclIsType" => {
                let (Some(kind), Some(actual)) =
                    (args.first().and_then(metaclass_named), self.kind_of(target))
                else {
                    return Val::Unknown(format!("`{name}` of a kind this does not know"));
                };
                Val::Bool(match name {
                    "oclIsTypeOf" => actual == kind,
                    _ => actual.is_a(kind),
                })
            }
            // the metamodel casts to read a property, and reading a
            // property does not need the cast -- it spells the cast
            // both ways
            "oclAsType" | "oclAsKindOf" => target.clone(),
            // What the model calls this element's metaclass. The
            // reflective libraries hold one per class of the abstract
            // syntax, and every constraint that asks for a type asks
            // for it so as to name it and look it up again -- so the
            // answer is that declaration, found the way the pilot
            // implementation finds it.
            "oclType" => {
                let Some(kind) = self.kind_of(target) else {
                    return Val::Unknown(
                        "the metaclass of something that is not an element".to_string(),
                    );
                };
                METACLASS_PACKAGES
                    .iter()
                    .find_map(|package| self.global(&format!("{package}::{}", kind.name())))
                    .map_or_else(
                        || {
                            Val::Unknown(format!(
                                "the library declares no metaclass `{}`",
                                kind.name()
                            ))
                        },
                        Val::Elem,
                    )
            }
            // A name read from the root namespace, which answers with
            // the membership the namespace holds it under.
            "resolveGlobal" => match self.argument(args) {
                Val::Str(qualified) => match self.global(&qualified) {
                    Some(found) => Val::Membership {
                        // a name resolves inside a namespace; the root
                        // is the one thing held under no membership,
                        // and it answers to no name to be found by
                        owner: self.ws.model().owner(found).unwrap_or(self.ws.root),
                        member: found,
                    },
                    // not in this workspace, which is the answer OCL
                    // gives for a name that resolves to nothing
                    None => Val::Null,
                },
                other => unknown_from(&other, "a name to resolve that is not a string"),
            },
            "specializes" => {
                let (Val::Elem(elem), Val::Elem(up)) = (target, self.argument(args)) else {
                    return Val::Unknown(
                        "`specializes` of something that is not an element".to_string(),
                    );
                };
                Val::Bool(self.specializes(*elem, up))
            }
            "specializesFromLibrary" => {
                let (Val::Elem(elem), Val::Str(qualified)) = (target, self.argument(args)) else {
                    return Val::Unknown(
                        "`specializesFromLibrary` of something that is not an element".to_string(),
                    );
                };
                match self.global(&qualified) {
                    Some(up) => Val::Bool(self.specializes(*elem, up)),
                    // the library is not loaded, which is not the model
                    // failing a rule
                    None => Val::Unknown(format!("`{qualified}` is not in this workspace")),
                }
            }
            // Which way a feature is passed, as seen from a type:
            // `Type::directionOf(feature)` and `Feature::directionFor(type)`. The
            // specification defines it by recursion over every supertype of every
            // feature of every type, which the depth bound stops short of -- and it
            // stands between every constraint counting what a behaviour is handed and
            // an answer.
            "directionOf" | "directionOfExcluding" => match (target, self.argument(args)) {
                (Val::Elem(of), Val::Elem(feature)) => self.direction_of(*of, feature),
                (_, other) => {
                    unknown_from(&other, "the direction of something that is not a feature")
                }
            },
            "directionFor" => match (target, self.argument(args)) {
                (Val::Elem(feature), Val::Elem(of)) => self.direction_of(of, *feature),
                (_, other) => unknown_from(
                    &other,
                    "the direction seen from something that is not a type",
                ),
            },
            // `OperatorExpression::instantiatedType()` resolves the
            // symbol against `BaseFunctions`, `DataFunctions` and
            // `ControlFunctions`, and an operator expression writes no
            // membership naming what it invokes. The metamodel states
            // the body and writes its strings in double quotes, which
            // OCL spells with single ones, so it cannot be read as it
            // stands.
            "instantiatedType" if self.written_operator(target).is_some() => {
                let operator = self.written_operator(target).expect("checked by the guard");
                crate::invoked_function(&operator)
                    .and_then(|named| self.global(named))
                    .map_or(Val::Null, Val::Elem)
            }
            // What a type specializes. The specification writes `Feature::supertypes`
            // in terms of `Type::supertypes` through an `oclAsType`, which an
            // operation looked up by the metaclass of its target cannot tell apart
            // from the call it is written inside. This workspace works the same
            // question out for inherited-member lookup, so that is the answer -- with
            // what the standard implies included.
            "supertypes" => match (target, self.argument(args)) {
                (Val::Elem(elem), Val::Bool(false)) => Val::Set(
                    self.ws
                        .supertypes(*elem)
                        .into_iter()
                        .map(Val::Elem)
                        .collect(),
                ),
                (_, other) => unknown_from(
                    &other,
                    "`supertypes` of something that is not a type, or excluding what the \
                     standard implies",
                ),
            },
            // `result.specializesFromLibrary(...)` asked of the
            // expression: see `result_specializes`. No metaclass has an
            // operation of this name; it is what [`MISREAD`] writes
            // where the specification reads a result feature that an
            // expression of this model need not own.
            "resultSpecializesFromLibrary" => {
                let (Val::Elem(elem), Val::Str(qualified)) = (target, self.argument(args)) else {
                    return unknown_from(
                        target,
                        "the result of something that is not an expression",
                    );
                };
                let Some(up) = self.global(&qualified) else {
                    return Val::Unknown(format!("`{qualified}` is not in this workspace"));
                };
                match self.result_specializes(*elem, up) {
                    Some(answer) => Val::Bool(answer),
                    None => Val::Unknown(format!(
                        "what a `{}` comes to is not worked out",
                        self.ws.model().kind(*elem).name()
                    )),
                }
            }
            // `Type::multiplicities()`: the type's own multiplicity, or
            // those of the nearest types it specializes that have one.
            // The metamodel's body closes its `closure(` after the
            // `else` of the `if` inside it and cannot be read; what it
            // says is plain, and is how the pilot implementation walks
            // it (`TypeUtil.getMultiplicitiesOf`): a general type that
            // has a multiplicity answers with it and is not looked past.
            "multiplicities" => match target {
                Val::Elem(elem) => {
                    let mut seen = Vec::new();
                    let mut found = Vec::new();
                    self.multiplicities(*elem, &mut seen, &mut found);
                    Val::Set(found.into_iter().map(Val::Elem).collect())
                }
                other => unknown_from(other, "`multiplicities()` of something that is not a type"),
            },
            // The abstract syntax defines its own operations in OCL
            // beside its constraints, so what one answers is what the
            // specification says it answers.
            _ => self
                .invoke(target, name, args)
                .unwrap_or_else(|| match self.kind_of(target) {
                    // an operation the metamodel states of no metaclass
                    // this target is
                    Some(_) => Val::Unknown(format!("`{name}()` is not implemented")),
                    // and one asked of a property this model leaves
                    // empty, which is a different thing to say
                    None => unknown_from(
                        target,
                        &format!("`{name}()` of something that is not an element"),
                    ),
                }),
        }
    }

    /// One of the abstract syntax's own operations, worked out the way
    /// the specification defines it.
    fn invoke(&mut self, target: &Val, name: &str, args: &[Expr]) -> Option<Val> {
        // Every operation the specification defines is of a metaclass,
        // so one of a number or a string is none of them -- and one of a
        // membership is of the metaclass this model keeps as the
        // containment standing for it, which is what
        // `ParameterMembership::parameterDirection()` is asked of.
        let kind = self.kind_of(target)?;
        // The most specific metaclass answers:
        // `ReturnParameterMembership::parameterDirection()` returns
        // `out` and redefines the `in` a `ParameterMembership` returns,
        // and it is one -- so the general one would answer for both.
        let defined = operations()
            .iter()
            .filter(|it| it.called == name && it.parameters.len() == args.len() && kind.is_a(it.of))
            .max_by_key(|it| it.of.ancestors().len())
            .filter(|_| self.depth < DEPTH)?;
        let bound: HashMap<String, Val> = defined
            .parameters
            .iter()
            .map(|it| it.to_string())
            .zip(args.iter().map(|arg| self.eval(arg)))
            .collect();
        let mut scope = Scope {
            ws: self.ws,
            bound,
            self_: target.clone(),
            implicit: None,
            depth: self.depth + 1,
            present: self.present,
        };
        Some(scope.eval(&defined.body))
    }

    /// Whether what an expression comes to is a value of the library
    /// type `of`, where that can be said without evaluating it.
    ///
    /// The specification asks it of `result`: a literal's is typed by
    /// the scalar type of its kind, a feature reference's subsets its
    /// referent (`checkFeatureReferenceExpressionResultSpecialization`),
    /// and an operator's redefines the result of the function the symbol
    /// names. `DataFunctions::'not'`, `xor`, `&` and `|` return a
    /// `DataValue` -- the functions that return a `Boolean` specialize
    /// them, and nothing selects those -- so, as the pilot implementation
    /// does ("this infers that they are actually BooleanFunctions if
    /// their arguments are Boolean"), one of the four is what its
    /// operands all are. An arithmetic operator over anything is not a
    /// truth value. Every other shape -- a conditional, an index, a
    /// chain, an invocation whose function does not say -- is left
    /// unanswered rather than called wrong.
    ///
    /// An expression that only holds another as its result -- the body
    /// `{ e }`, or a guard built as a wrapper around what was written --
    /// comes to what that one comes to.
    fn result_specializes(&mut self, expr: ElementId, of: ElementId) -> Option<bool> {
        let model = self.ws.model();
        let kind = model.kind(expr);
        let literal = match kind {
            ElementKind::LiteralBoolean => Some("ScalarValues::Boolean"),
            ElementKind::LiteralInteger => Some("ScalarValues::Integer"),
            ElementKind::LiteralRational => Some("ScalarValues::Rational"),
            ElementKind::LiteralString => Some("ScalarValues::String"),
            ElementKind::LiteralInfinity => Some("ScalarValues::Positive"),
            _ => None,
        };
        if let Some(named) = literal {
            let typed = self.global(named)?;
            return Some(self.specializes(typed, of));
        }
        if kind.is_a(ElementKind::FeatureReferenceExpression) {
            let members = model.owned(expr);
            let referent = sysml_model::referent_of(model, expr)
                .or_else(|| members.iter().find_map(|&it| named_by(model, it)))?;
            // a reference to an expression comes to what that one
            // evaluates to, which is not what it specializes
            if model.kind(referent).is_a(ElementKind::Expression) {
                return None;
            }
            return Some(self.specializes(referent, of));
        }
        // `q.ok` comes to what it chains to: the result of a
        // `FeatureChainExpression` specializes its `targetFeature`
        // (`checkFeatureChainExpressionResultSpecialization`).
        if kind == ElementKind::FeatureChainExpression {
            let target = sysml_model::referent_of(model, expr)?;
            if model.kind(target).is_a(ElementKind::Expression) {
                return None;
            }
            return Some(self.specializes(target, of));
        }
        if let Some(operator) = self.written_operator(&Val::Elem(expr)) {
            let returned = crate::invoked_function(&operator)
                .and_then(|named| self.global(named))
                .and_then(|function| self.returned_by(function));
            if returned.is_some_and(|it| self.specializes(it, of)) {
                return Some(true);
            }
            return match operator.as_str() {
                "not" | "xor" | "&" | "|" => {
                    let operands = self.operands(expr);
                    // an operator with nothing under it is one this
                    // model did not build as a tree
                    let mut all = (!operands.is_empty()).then_some(true);
                    for operand in operands {
                        match self.result_specializes(operand, of) {
                            Some(false) => return Some(false),
                            Some(true) => {}
                            None => all = None,
                        }
                    }
                    all
                }
                "+" | "-" | "*" | "/" | "%" | "^" | "**" | ".." => Some(false),
                _ => None,
            };
        }
        if kind.is_a(ElementKind::InvocationExpression) {
            // an invocation is typed by what it invokes, and comes to
            // what that returns; said only where it says yes, since a
            // result declared without a type may be anything
            //
            // What it invokes is named by the membership it owns --
            // `InvocationExpression = ownedRelationship += InstantiatedType
            // Member ArgumentList` -- and is what it is typed by once the
            // typing the standard implies is written.
            let mut queue = self.ws.supertypes(expr);
            let model = self.ws.model();
            queue.extend(model.types_of(expr));
            let members = model.owned(expr).iter();
            queue.extend(members.filter_map(|&it| named_by(model, it)));
            let mut seen = vec![expr];
            while let Some(up) = queue.pop() {
                if seen.contains(&up) {
                    continue;
                }
                seen.push(up);
                if let Some(returned) = self.returned_by(up) {
                    return self.specializes(returned, of).then_some(true);
                }
                queue.extend(self.ws.supertypes(up));
            }
            return None;
        }
        if let (ElementKind::Expression, [inner]) = (kind, &self.operands(expr)[..]) {
            return self.result_specializes(*inner, of);
        }
        None
    }

    /// The result parameter a function, or anything else that returns,
    /// declares.
    fn returned_by(&self, function: ElementId) -> Option<ElementId> {
        let model = self.ws.model();
        model.owned(function).iter().copied().find(|&child| {
            !is_bare_relationship(model.kind(child))
                && sysml_model::membership_kind(model, child)
                    == ElementKind::ReturnParameterMembership
        })
    }

    /// The expressions an expression is of: each one it owns, and each
    /// one a parameter it owns is given as its value. An operator's
    /// operands are built as parameters holding them, and an expression
    /// that stands for another holds it outright.
    fn operands(&self, expr: ElementId) -> Vec<ElementId> {
        let model = self.ws.model();
        let is_expression = |it: ElementId| model.kind(it).is_a(ElementKind::Expression);
        let mut found = Vec::new();
        for &child in model.owned(expr) {
            if is_bare_relationship(model.kind(child)) {
                continue;
            }
            if is_expression(child) {
                found.push(child);
            } else if model.kind(child).is_a(ElementKind::Feature)
                && sysml_model::membership_kind(model, child)
                    != ElementKind::ReturnParameterMembership
            {
                // the parameter's value, held by the `FeatureValue` the
                // parameter owns
                for &held in model.owned(child) {
                    found.extend(Some(held).filter(|&it| is_expression(it)));
                    found.extend(model.owned(held).iter().copied().filter(|&it| {
                        model.kind(held) == ElementKind::FeatureValue && is_expression(it)
                    }));
                }
            }
        }
        found
    }

    /// See the `multiplicities` arm of [`operation`](Self::operation).
    fn multiplicities(
        &mut self,
        of: ElementId,
        seen: &mut Vec<ElementId>,
        found: &mut Vec<ElementId>,
    ) {
        if seen.contains(&of) {
            return;
        }
        seen.push(of);
        // `deriveTypeMultiplicity`: the `Multiplicity` a type owns, whether
        // or not anything recorded it as the type's -- the one an end
        // SysML writes is given unwritten has no bounds and is recorded
        // nowhere else.
        let model = self.ws.model();
        let own = match model.maybe(of, "multiplicity") {
            Some(Value::Ref(own)) => Some(*own),
            _ => model
                .owned(of)
                .iter()
                .copied()
                .find(|&it| model.kind(it).is_a(ElementKind::Multiplicity)),
        };
        if let Some(own) = own {
            if !found.contains(&own) {
                found.push(own);
            }
            return;
        }
        for general in self.ws.supertypes(of) {
            self.multiplicities(general, seen, found);
        }
    }

    /// What a usage is typed by, of a kind.
    ///
    /// `individual timeslice t3 :> ind;` is typed by what `ind` is
    /// typed by, so the walk carries on past a feature rather than
    /// stopping at it.
    fn typed_by(&mut self, elem: ElementId, of: ElementKind) -> Val {
        let mut queue = self.ws.supertypes(elem);
        let mut seen = vec![elem];
        let mut types = Vec::new();
        let mut at = 0;
        while at < queue.len() {
            let up = queue[at];
            at += 1;
            if seen.contains(&up) {
                continue;
            }
            seen.push(up);
            if self.ws.model().kind(up).is_a(of) {
                types.push(Val::Elem(up));
                continue;
            }
            queue.extend(self.ws.supertypes(up));
        }
        Val::Set(types)
    }

    /// Which way a feature is passed, as seen from a type.
    ///
    /// The direction a type gives a feature is the one the feature was
    /// declared with where the type owns it, and otherwise the first
    /// one its supertypes give -- reversed at each conjugation, since
    /// conjugating a type turns what it takes in into what it puts out.
    fn direction_of(&mut self, of: ElementId, feature: ElementId) -> Val {
        let mut seen = Vec::new();
        match self.direction_seen(of, feature, &mut seen) {
            Some(direction) => Val::Str(direction.to_string()),
            None => Val::Null,
        }
    }

    fn direction_seen(
        &mut self,
        of: ElementId,
        feature: ElementId,
        seen: &mut Vec<ElementId>,
    ) -> Option<&'static str> {
        if seen.contains(&of) {
            return None;
        }
        seen.push(of);
        if self.ws.model().owner(feature) == Some(of) {
            return match self.ws.model().maybe(feature, "direction") {
                Some(Value::EnumLit(it)) => Some(it),
                _ => None,
            };
        }
        let direction = self
            .ws
            .supertypes(of)
            .into_iter()
            .find_map(|up| self.direction_seen(up, feature, seen))?;
        let conjugated = self
            .ws
            .model()
            .owned(of)
            .iter()
            .any(|&child| self.ws.model().kind(child).is_a(ElementKind::Conjugation));
        Some(match (conjugated, direction) {
            (true, "in") => "out",
            (true, "out") => "in",
            (_, it) => it,
        })
    }

    /// Whether `elem` specializes `up`, directly or through anything in
    /// between. An element specializes itself, as OCL's `specializes`
    /// does.
    ///
    /// What it specializes is what the resolver worked out and, beside
    /// that, every specialization it owns in the model: the end of
    /// `connect a to b` has no text of its own for the resolver to have
    /// read, and what it refers to is the `ReferenceSubsetting` stood up
    /// under it -- `ownedSpecialization.general`, which is how the
    /// specification defines the operation.
    fn specializes(&mut self, elem: ElementId, up: ElementId) -> bool {
        let mut queue = vec![elem];
        let mut seen = Vec::new();
        while let Some(current) = queue.pop() {
            if current == up {
                return true;
            }
            if seen.contains(&current) {
                continue;
            }
            seen.push(current);
            queue.extend(self.ws.supertypes(current));
            let model = self.ws.model();
            for &owned in model.owned(current) {
                if !model.kind(owned).is_a(ElementKind::Specialization) {
                    continue;
                }
                let general = [
                    "redefinedFeature",
                    "referencedFeature",
                    "crossedFeature",
                    "subsettedFeature",
                    "type",
                    "superclassifier",
                    "general",
                ]
                .iter()
                .find_map(|named| model.maybe(owned, named).and_then(Value::as_id));
                queue.extend(general);
            }
            // and a chain what its last step does: `Feature::supertypes`
            // ends "if featureTarget = self then supertypes else
            // supertypes->append(featureTarget)"
            queue.extend(model.chaining_feature(current).last());
        }
        false
    }

    fn argument(&mut self, args: &[Expr]) -> Val {
        match args.first() {
            Some(expr) => self.eval(expr),
            None => Val::Unknown("an operation written without the argument it takes".to_string()),
        }
    }
}

/// An unknown carrying where it came from, or a fresh one saying what
/// could not be judged.
fn unknown_from(value: &Val, what: &str) -> Val {
    match value.unknown() {
        Some(unknown) => unknown,
        None => Val::Unknown(format!("{what} came to {value:?}")),
    }
}

/// The same collection with nothing in it twice.
///
/// Inherited memberships arrive by as many routes as a type's supertypes
/// have in common -- a literal reaches `Base::things::that` five times. An
/// OCL `Set` holds each value once, so counting duplicates makes "exactly
/// one return parameter" true of nothing, and the walk several times the
/// work.
fn once_each(items: Vec<Val>) -> Vec<Val> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|it| seen.insert(it.clone()))
        .collect()
}

/// Two values, compared the way OCL compares them.
fn equal(left: &Val, right: &Val) -> Val {
    if let Some(unknown) = left.unknown().or_else(|| right.unknown()) {
        return unknown;
    }
    match (left, right) {
        // a property with nothing in it is the empty collection or null
        // depending on how the metamodel declared it, and a rule asking
        // whether it is null means the same by both
        (Val::Null, Val::Set(items) | Val::Bag(items))
        | (Val::Set(items) | Val::Bag(items), Val::Null) => Val::Bool(items.is_empty()),
        // A set or a bag is the same as another holding the same, each
        // as many times, in whatever order: `Set{1, 2} = Set{2, 1}`.
        // Only where both keep an order does the order count.
        (Val::Bag(one), Val::Bag(other) | Val::Set(other)) | (Val::Set(one), Val::Bag(other)) => {
            if one.len() != other.len() {
                return Val::Bool(false);
            }
            let mut unmatched: Vec<&Val> = other.iter().collect();
            for item in one {
                match unmatched
                    .iter()
                    .position(|it| equal(item, it) == Val::Bool(true))
                {
                    Some(at) => {
                        unmatched.swap_remove(at);
                    }
                    None => return Val::Bool(false),
                }
            }
            Val::Bool(true)
        }
        (Val::Set(one), Val::Set(other)) => Val::Bool(
            one.len() == other.len()
                && one
                    .iter()
                    .zip(other)
                    .all(|(a, b)| equal(a, b) == Val::Bool(true)),
        ),
        _ => Val::Bool(left == right),
    }
}

/// [`REVERSE_ENDS`] for the whole model, in one pass.
///
/// Handed to [`Workspace::reverse_ends`], which decides when it is worth
/// running and remembers what it built.
fn index_reverse_ends(
    model: &sysml_model::Model,
) -> HashMap<(&'static str, ElementId), Vec<ElementId>> {
    let mut index: HashMap<(&'static str, ElementId), Vec<ElementId>> = HashMap::new();
    for it in model.ids() {
        let kind = model.kind(it);
        for &(end, relationship, forward) in &REVERSE_ENDS {
            if !kind.is_a(relationship) {
                continue;
            }
            let held = model
                .maybe(it, forward)
                .or_else(|| redefining(kind, forward).and_then(|under| model.maybe(it, under)));
            if let Some(Value::Ref(of)) = held {
                index.entry((end, *of)).or_default().push(it);
            }
        }
    }
    index
}

/// The ends of an association the metamodel declares on neither of the
/// classes it relates: the association owns them, so a metaclass names
/// only the way in and this is the way back out. Each pairs the name a
/// constraint asks for with the relationship to look through and the
/// property of it that names the element asked about.
///
/// `ReferenceSubsetting::referencingFeature` and `CrossSubsetting::
/// crossingFeature` each redefine two properties, `owningFeature` and
/// `subsettingFeature`, and the model's account of a metaclass keeps one
/// name a property redefines. Read through that alone, `connect a to b`
/// subset nothing: its ends refer to `a` and `b` by a reference
/// subsetting, `typingFeatures()` never reached them, and an end had the
/// types of the association's end and not of what it connects.
const REVERSE_ENDS: [(&str, ElementKind, &str); 8] = [
    ("typing", ElementKind::FeatureTyping, "typedFeature"),
    ("subsetting", ElementKind::Subsetting, "subsettingFeature"),
    (
        "subsetting",
        ElementKind::ReferenceSubsetting,
        "referencingFeature",
    ),
    (
        "subsetting",
        ElementKind::CrossSubsetting,
        "crossingFeature",
    ),
    (
        "redefinition",
        ElementKind::Redefinition,
        "redefiningFeature",
    ),
    ("specialization", ElementKind::Specialization, "specific"),
    ("conjugator", ElementKind::Conjugation, "conjugatedType"),
    ("valuation", ElementKind::FeatureValue, "featureWithValue"),
];

/// Which of [`REVERSE_ENDS`] the metamodel bounds at one.
const ONE_AT_MOST: [&str; 1] = ["valuation"];

/// The feature a transition runs from, or the one it runs to: the first
/// or the second of what the succession it owns relates.
fn transition_end(
    model: &sysml_model::Model,
    transition: ElementId,
    source: bool,
) -> Option<ElementId> {
    let succession = model
        .owned(transition)
        .iter()
        .copied()
        .find(|&it| model.kind(it).is_a(ElementKind::Succession))?;
    model
        .related_feature(succession)
        .get(usize::from(!source))
        .copied()
}

/// Where the reflective libraries declare a metaclass, in the order the
/// pilot implementation looks for one: `KerML.kerml` splits the KerML
/// abstract syntax into three packages and `SysML.sysml` keeps the SysML
/// one in a single package, and the class name is the same in each.
const METACLASS_PACKAGES: [&str; 4] = [
    "KerML::Root",
    "KerML::Core",
    "KerML::Kernel",
    "SysML::Systems",
];

/// The property `name` itself redefines, where it redefines one.
///
/// This is `redefining` read the other way. A constraint written of a
/// redefining property -- `connectorEnd`, say -- is answered by the
/// derivation of what it redefines (`endFeature`) when the metamodel
/// gives the redefining name no derivation of its own.
fn redefined_property(kind: ElementKind, name: &str) -> Option<&'static str> {
    std::iter::once(kind)
        .chain(kind.ancestors().iter().copied())
        .flat_map(|it| it.own_features())
        .find(|meta| meta.name == name)
        .and_then(|meta| meta.redefines.first().copied())
}

/// The property of `kind` that redefines `name`, where one does.
///
/// A model holds the redefining name -- a `Subclassification` says
/// `superclassifier`, not `general` -- so a constraint written of the
/// property it redefines has to be told where to look. Redefinition
/// chains, so the walk keeps going until it runs out.
fn redefining(kind: ElementKind, name: &str) -> Option<&'static str> {
    let of_kind = || {
        std::iter::once(kind)
            .chain(kind.ancestors().iter().copied())
            .flat_map(|it| it.own_features())
    };
    let mut found = None;
    let mut wanted = name;
    // Redefinition chains -- `referencedFeature` redefines
    // `subsettedFeature`, which redefines `general` -- so the walk keeps
    // going, and the deepest name is the one the model holds.
    while let Some(next) = of_kind().find(|meta| meta.redefines.contains(&wanted)) {
        wanted = next.name;
        found = Some(next.name);
    }
    found
}

/// A property name the specification's OCL writes with an `s` the
/// metaclass does not declare, read as the one it does.
///
/// `featuringTypes`, `associationEnds`, `connectorEnds`,
/// `featureMemberships` and `subsettedFeatures` are written that way and
/// declared in the singular. There is no other reading, and the
/// alternative is answering none of the constraints that navigate
/// through them.
///
/// Only where the written name is declared nowhere on the metaclass, so a
/// property the model does not build still says so.
fn written_as_meant(kind: ElementKind, name: &str) -> &str {
    if kind.feature(name).is_some() {
        return name;
    }
    match name.strip_suffix('s').and_then(|one| kind.feature(one)) {
        Some(meta) => meta.name,
        // and a name that is not the plural of one either may still be
        // one the specification wrote wrong
        None => meant(name),
    }
}

/// What the specification's OCL meant by a name it does not declare.
fn meant(written: &str) -> &str {
    match MISSPELLED.iter().find(|(slip, _)| *slip == written) {
        Some((_, meant)) => meant,
        None => written,
    }
}

/// The role of a member the standard allows a type only one of.
///
/// A function has one result parameter, a requirement one subject, a
/// case one objective, a view one rendering. A type may have any number
/// of variants or state subactions, so those say nothing about what is
/// replaced. A result expression redefines nothing, and one beside an
/// inherited one is two.
fn role_of_one(ws: &Workspace, member: ElementId) -> Option<Role> {
    match ws.model().member_role(member) {
        Some(role @ (Role::Return | Role::Subject | Role::Objective | Role::Render)) => Some(role),
        _ => None,
    }
}

/// What a membership that owns nothing names.
fn named_by(model: &sysml_model::Model, member: ElementId) -> Option<ElementId> {
    let named = model.maybe(member, "memberElement")?.as_id();
    named.filter(|_| model.kind(member) == ElementKind::Membership)
}

/// Whether an element is owned as a relationship rather than as a
/// member.
///
/// A typing, a subsetting or an import is a relationship and nothing
/// else, and its owner owns it directly. A connector is a relationship
/// too, but it is also a feature, and a feature of a type is owned
/// through a membership like any other member.
fn is_bare_relationship(kind: ElementKind) -> bool {
    kind.is_a(ElementKind::Relationship) && !kind.is_a(ElementKind::Feature)
}

/// `ownedX` where every owned element that is an `X` is one.
fn owned_kind(name: &str) -> Option<ElementKind> {
    let kind = match name {
        "ownedRelationship" => ElementKind::Relationship,
        "ownedMembership" => ElementKind::Membership,
        "ownedSpecialization" => ElementKind::Specialization,
        "ownedSubsetting" => ElementKind::Subsetting,
        // `[0..1]`, and a feature may own at most one -- which is what
        // `validateFeatureOwnedCrossSubsetting` asks
        "ownedCrossSubsetting" => ElementKind::CrossSubsetting,
        "ownedRedefinition" => ElementKind::Redefinition,
        // The metamodel writes `Feature::redefinition` as an end owned
        // by an association rather than as an attribute of the class,
        // so no metaclass declares it. It is the redefinitions of a
        // feature, and in this model a feature owns every one it has.
        "redefinition" => ElementKind::Redefinition,
        "ownedFeatureMembership" => ElementKind::FeatureMembership,
        "ownedImport" => ElementKind::Import,
        // `port def P` owns its conjugate, and the conjugate owns the
        // conjugation that says what it is the conjugate of
        "ownedPortConjugator" => ElementKind::PortConjugation,
        "ownedConjugator" => ElementKind::Conjugation,
        _ => return None,
    };
    Some(kind)
}

/// `owningX` where the owner is an `X`.
fn owning_kind(name: &str) -> Option<ElementKind> {
    let kind = match name {
        "owningType" => ElementKind::Type,
        "owningNamespace" => ElementKind::Namespace,
        "owningMembership" => ElementKind::Membership,
        "owningFeatureMembership" => ElementKind::FeatureMembership,
        "owningRelationship" => ElementKind::Relationship,
        // `import P::*;` is owned by the namespace it brings the names
        // into, which is the containment like any other
        "importOwningNamespace" => ElementKind::Namespace,
        // The feature a cross subsetting crosses *from* is the one that
        // owns it -- `crossingFeature` redefines `owningFeature`, and
        // `end cart ... crosses selectedProduct.inCart` is written on
        // the end it crosses from.
        "crossingFeature" => ElementKind::Feature,
        // `comment about A` reifies the annotation under the comment,
        // so the annotating element is the one that owns it
        "owningAnnotatingElement" => ElementKind::AnnotatingElement,
        // The other side of that: an annotating element is owned by an
        // annotation only where the abstract syntax nests it inside
        // one, and this model never does -- the annotation is what the
        // comment owns, so a comment is owned by whatever it is written
        // in and never by an annotation.
        "owningAnnotatingRelationship" => ElementKind::Annotation,
        _ => return None,
    };
    Some(kind)
}

/// What the specification's OCL meant by a metaclass nothing has.
fn named_as_meant(written: &str) -> &str {
    match MISNAMED.iter().find(|(slip, _)| *slip == written) {
        Some((_, meant)) => meant,
        None => written,
    }
}

/// `kinds`, and every metaclass one of them is a kind of.
///
/// "Does this model build a `Feature` anywhere" is asked wherever a
/// `selectByKind` keeps nothing, and is true where it builds anything
/// that is one. Asked of the metaclasses the model builds, that is a
/// walk over all of them per question, and the question is asked very
/// many times in one check; closed upwards once, it is one lookup.
fn with_what_they_are(kinds: impl Iterator<Item = ElementKind>) -> HashSet<ElementKind> {
    let built: HashSet<ElementKind> = kinds.collect();
    let mut all = built.clone();
    for kind in built {
        all.extend(kind.ancestors().iter().copied());
    }
    all
}

/// The metaclass a type name in an OCL expression stands for.
fn metaclass_named(expr: &Expr) -> Option<ElementKind> {
    match expr {
        Expr::Name(name) => ElementKind::from_name(named_as_meant(name)),
        _ => None,
    }
}

/// The operations that read their target as a collection even where the
/// metamodel wrote them with a dot.
const COLLECTION: [&str; 4] = ["size", "isEmpty", "notEmpty", "asSet"];

#[cfg(test)]
impl Workspace {
    /// Evaluate one OCL expression of one element: `Some(true)`,
    /// `Some(false)`, or `None` where this model cannot answer.
    ///
    /// The constraints the specification states reach for parts of the
    /// abstract syntax a model may not have, so most of them cannot be
    /// asked of a model built here. What can be tested for itself is
    /// the evaluation, and this is what tests it.
    fn judge(&mut self, ocl: &str, elem: ElementId) -> Option<bool> {
        let expr = ocl::parse(ocl).expect("the test writes OCL this reads");
        let present = with_what_they_are(self.model().ids().map(|it| self.model().kind(it)));
        self.holds(&expr, &Val::Elem(elem), &present).ok()
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    /// `Type::multiplicities()`, which the specification's text does not
    /// close: a type's own multiplicity, or the nearest ones of what it
    /// specializes -- each once, and none found by going round a cycle.
    #[test]
    fn the_multiplicities_of_a_type_are_its_own_or_the_nearest_it_inherits() {
        let (mut ws, _) = about_kerml(
            "package P {\n\tclass M {\n\t\tfeature two [2];\n\t\tfeature one [1];\n\
             \t\tfeature b :> two;\n\t\tfeature c :> b;\n\t\tfeature d;\n\
             \t\tfeature e :> c, two;\n\t\tfeature f :> g;\n\t\tfeature g :> f;\n\
             \t\tfeature h :> one;\n\t}\n}\n",
            "M",
        );
        let named = |ws: &Workspace, name: &str| {
            ws.named_elements()
                .find(|(_, declared)| *declared == name)
                .map(|(id, _)| id)
                .expect("the feature is declared")
        };
        let mut says = |ocl: &str, name: &str| {
            let elem = named(&ws, name);
            ws.judge(ocl, elem)
        };
        assert_eq!(says("multiplicities()->size() = 1", "two"), Some(true));
        assert_eq!(says("multiplicities()->size() = 1", "b"), Some(true));
        assert_eq!(says("multiplicities()->size() = 1", "c"), Some(true));
        assert_eq!(says("multiplicities()->isEmpty()", "d"), Some(true));
        // reached by two roads, and one multiplicity
        assert_eq!(says("multiplicities()->size() = 1", "e"), Some(true));
        assert_eq!(says("multiplicities()->isEmpty()", "f"), Some(true));
        // of something that is no type
        assert_eq!(says("declaredName.multiplicities()->isEmpty()", "d"), None);
        // `validateFeatureEndMultiplicity` as it is written, `allSuperTypes`
        // and all, of what a feature inherits
        const ONE: &str = "multiplicities().allSuperTypes()->flatten()->\
                           selectByKind(MultiplicityRange)->exists(hasBounds(1,1))";
        assert_eq!(says(ONE, "h"), Some(true));
        assert_eq!(says(ONE, "c"), Some(false));
        assert_eq!(says(ONE, "d"), Some(false));
    }

    /// The end of `connector c from x to y` refers to `x` by a reference
    /// subsetting, which is a subsetting and a specialization: the end
    /// subsets `x`, and specializes it.
    #[test]
    fn an_end_subsets_and_specializes_what_it_refers_to() {
        let (mut ws, c) = about_kerml(
            "package P {\n\tclass A {\n\t\tfeature x : A;\n\t\tfeature y : A;\n\
             \t\tconnector c from x to y;\n\t}\n}\n",
            "c",
        );
        let end = ws
            .model()
            .owned(c)
            .iter()
            .copied()
            .find(|&it| ws.model().flag(it, "isEnd"))
            .expect("a connector has ends");
        assert_eq!(
            ws.judge(
                "subsetting.subsettedFeature->exists(f | f.declaredName = 'x')",
                end
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "specializes(ownedReferenceSubsetting.referencedFeature)",
                end
            ),
            Some(true)
        );
    }

    /// Whether what an expression comes to is a truth value, where that
    /// can be said without evaluating it; and nothing said where it
    /// cannot. The library is stood in for: a function returning a
    /// `Boolean`, the four whose function returns a data value, and one
    /// that says nothing of what it returns.
    #[test]
    fn what_an_expression_comes_to_is_said_where_it_can_be() {
        let (mut ws, _) = about_kerml(
            "package ScalarValues {\n\tdatatype Boolean;\n\tdatatype Integer;\n\
             \tdatatype Rational;\n\tdatatype String;\n\tdatatype Positive;\n}\n\
             package DataFunctions {\n\
             \tfunction '+' { in x; in y; return r; }\n\
             \tfunction 'not' { in x; return r; }\n\
             \tfunction '|' { in x; in y; return r; }\n\
             \tfunction '<' { in x; in y; return r : ScalarValues::Boolean; }\n}\n\
             package T {\n\
             \tfunction yes { return r : ScalarValues::Boolean; }\n\
             \tfunction dunno { return r; }\n\
             \tclass C {\n\
             \t\tfeature n : ScalarValues::Integer;\n\
             \t\tfeature b : ScalarValues::Boolean;\n\
             \t\texpr ex { true }\n\
             \t\tfeature eTrue = true;\n\t\tfeature eOne = 1;\n\
             \t\tfeature eReal = 1.5;\n\t\tfeature eText = \"t\";\n\
             \t\tfeature eMany = *;\n\t\tfeature eNull = null;\n\
             \t\tfeature eB = b;\n\t\tfeature eN = n;\n\t\tfeature eEx = ex;\n\
             \t\tfeature eLess = n < 1;\n\t\tfeature eNot = not b;\n\
             \t\tfeature eOr = b | n;\n\t\tfeature eOrAsked = b | dunno();\n\
             \t\tfeature ePlus = n + 1;\n\t\tfeature eIf = if b ? 1 else 2;\n\
             \t\tfeature eYes = yes();\n\t\tfeature eAsked = dunno();\n\
             \t}\n}\n",
            "C",
        );
        assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
        let mut comes_to_a_boolean = |name: &str| {
            let elem = ws
                .named_elements()
                .find(|(_, declared)| *declared == name)
                .map(|(id, _)| id)
                .expect("the feature is declared");
            ws.judge(
                "valuation.value.resultSpecializesFromLibrary('ScalarValues::Boolean')",
                elem,
            )
        };
        // a literal is typed by the scalar type of its kind
        assert_eq!(comes_to_a_boolean("eTrue"), Some(true));
        for other in ["eOne", "eReal", "eText", "eMany"] {
            assert_eq!(comes_to_a_boolean(other), Some(false), "{other}");
        }
        // a reference comes to what it refers to, unless that is an
        // expression, which comes to something else again
        assert_eq!(comes_to_a_boolean("eB"), Some(true));
        assert_eq!(comes_to_a_boolean("eN"), Some(false));
        assert_eq!(comes_to_a_boolean("eEx"), None);
        // an operator comes to what its function returns ...
        assert_eq!(comes_to_a_boolean("eLess"), Some(true));
        // ... the four that return a data value to what their operands
        // all are ...
        assert_eq!(comes_to_a_boolean("eNot"), Some(true));
        assert_eq!(comes_to_a_boolean("eOr"), Some(false));
        assert_eq!(comes_to_a_boolean("eOrAsked"), None);
        // ... arithmetic to no truth value, and anything else unsaid
        assert_eq!(comes_to_a_boolean("ePlus"), Some(false));
        assert_eq!(comes_to_a_boolean("eIf"), None);
        assert_eq!(comes_to_a_boolean("eNull"), None);
        // an invocation comes to what it invokes returns, where that says
        assert_eq!(comes_to_a_boolean("eYes"), Some(true));
        assert_eq!(comes_to_a_boolean("eAsked"), None);

        // and nothing is said of what is no expression, or against a
        // type this workspace does not hold
        let c = ws
            .named_elements()
            .find(|(_, declared)| *declared == "eTrue")
            .map(|(id, _)| id)
            .expect("declared");
        assert_eq!(
            ws.judge(
                "declaredName.resultSpecializesFromLibrary('ScalarValues::Boolean')",
                c
            ),
            None
        );
        assert_eq!(
            ws.judge(
                "valuation.value.resultSpecializesFromLibrary('No::Such')",
                c
            ),
            None
        );
    }

    /// A workspace over one file, and the element declared under `name`.
    fn about(source: &str, name: &str) -> (Workspace, ElementId) {
        named_in("test.sysml", source, name)
    }

    /// The same of a file the KerML notation is read from.
    fn about_kerml(source: &str, name: &str) -> (Workspace, ElementId) {
        named_in("test.kerml", source, name)
    }

    fn named_in(file: &str, source: &str, name: &str) -> (Workspace, ElementId) {
        let mut ws = Workspace::new();
        ws.add_file(file, source);
        ws.resolve_all();
        let elem = ws
            .named_elements()
            .find(|(_, declared)| *declared == name)
            .map(|(id, _)| id)
            .expect("the element is declared");
        (ws, elem)
    }

    /// `port def PD` declares its conjugate, and `~PD` has what `PD` has
    /// the other way round: `deriveTypeInheritedMembership` reads the
    /// original type of a conjugated one where it reads the supertypes of
    /// any other, and `directionOf` answers `in` for `out`.
    #[test]
    fn a_conjugated_port_definition_has_the_features_of_its_original_reversed() {
        let (mut ws, conjugate) = about(
            "port def PD { in item i1; out item o1; inout item io1; }\n\
             part def PC { port pp : ~PD; }\n",
            "~PD",
        );
        let port = ws
            .named_elements()
            .find(|(_, name)| *name == "pp")
            .map(|(id, _)| id)
            .expect("the port is declared");
        for holds in [
            "isConjugated",
            "ownedConjugator <> null",
            "originalPortDefinition.declaredName = 'PD'",
            "feature->size() = 3",
            "input.declaredName->asSet() = Set{'o1', 'io1'}",
            "output.declaredName->asSet() = Set{'i1', 'io1'}",
        ] {
            assert_eq!(ws.judge(holds, conjugate), Some(true), "{holds}");
        }
        // and so does a port typed by it
        for holds in [
            "input.declaredName->asSet() = Set{'o1', 'io1'}",
            "output.declaredName->asSet() = Set{'i1', 'io1'}",
            "directedFeature->size() = 3",
        ] {
            assert_eq!(ws.judge(holds, port), Some(true), "{holds}");
        }
    }

    /// Some constraints are about a membership, and this model
    /// keeps the containment one stands for rather than the membership
    /// itself. Put back together, they are asked of what the model does
    /// hold -- and what one of them reports is the member, which is
    /// what the source wrote.
    #[test]
    fn a_constraint_about_a_membership_is_asked_of_what_stands_for_it() {
        let mut ws = Workspace::new();
        let file = ws.add_file(
            "test.sysml",
            "use case def U {\n\tobjective inside;\n}\n\
             part def P {\n\tobjective outside;\n}\n",
        );
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);

        // asked, and answered both ways: a use case definition is a
        // kind of case definition and may own an objective, and a part
        // definition may not
        assert!(
            checked
                .held
                .contains(&"validateObjectiveMembershipOwningType"),
            "{checked:?}"
        );
        let named: Vec<Option<&str>> = checked
            .violations
            .iter()
            .filter(|it| it.rule == "validateObjectiveMembershipOwningType")
            .map(|it| ws.model().name(it.element))
            .collect();
        assert_eq!(named, vec![Some("outside")], "the member is what is named");
    }

    /// Which part of a transition a member is, and which kind of
    /// constraint a requirement holds it as: both are written as a
    /// keyword rather than kept on anything, so the membership the
    /// model stands for is where they are worked out.
    #[test]
    fn a_membership_says_which_kind_of_one_it_is() {
        let mut ws = Workspace::new();
        ws.add_file(
            "test.sysml",
            "state def S {\n\tattribute def E;\n\
             \ttransition first a accept e : E if true do action f then b;\n\
             \tstate a;\n\tstate b;\n\taction f;\n}\n",
        );
        ws.resolve_all();
        let transition = ws
            .model()
            .ids()
            .find(|&id| ws.model().kind(id) == ElementKind::TransitionUsage)
            .expect("the transition is built");
        assert_eq!(
            ws.judge(
                "ownedMembership->selectByKind(TransitionFeatureMembership)\
                 ->exists(kind = TransitionFeatureKind::guard)",
                transition
            ),
            Some(true)
        );

        let (mut ws, requirement) = about(
            "requirement def R {\n\tassume constraint c;\n\trequire constraint d;\n}\n",
            "R",
        );
        assert_eq!(
            ws.judge(
                "ownedMembership->selectByKind(RequirementConstraintMembership)\
                 ->collect(kind)->asSet() = Set{'assumption', 'requirement'}",
                requirement
            ),
            Some(true)
        );
        // and a membership the notation says nothing of the sort about
        // says so rather than guessing
        let (mut ws, part) = about("part def P {\n\tpart w;\n}\n", "P");
        assert_eq!(ws.judge("ownedMembership->exists(kind = 'x')", part), None);
    }

    /// `FlowDefinition::flowEnd` is declared derived and derived
    /// nowhere, so what a flow definition has of them is what it owns.
    #[test]
    fn a_flow_definition_has_the_flow_ends_it_owns() {
        let (mut ws, f) = about(
            "flow def F;\npart def P {\n\tpart a;\n\tflow from a to a;\n}\n",
            "F",
        );
        assert_eq!(ws.judge("flowEnd->isEmpty()", f), Some(true));
        assert_eq!(ws.judge("flowEnd->size() <= 2", f), Some(true));
    }

    /// "The Types that feature this Feature": the type that owns it as
    /// a feature, or what a `featured by` says instead -- and, for a
    /// multiplicity, which no type owns as a feature, wherever the
    /// feature carrying it is featured.
    #[test]
    fn what_features_a_feature_is_what_owns_it_or_what_it_says() {
        let source = "package K {\n\
             \tclassifier C;\n\
             \tclassifier D {\n\t\tfeature x : C[0..1];\n\t}\n\
             \tfeature w : C featured by D;\n\
             \tfeature v : C;\n}\n";
        let features_d = "featuringType->size() = 1 and featuringType->forAll(declaredName = 'D')";
        let (mut ws, x) = about_kerml(source, "x");
        assert_eq!(ws.judge(features_d, x), Some(true));
        // the multiplicity of `x` is owned by `x` and not as a feature
        // of it, so it is featured where `x` is
        assert_eq!(
            ws.judge("multiplicity.featuringType = featuringType", x),
            Some(true)
        );

        let (mut ws, w) = about_kerml(source, "w");
        assert_eq!(ws.judge(features_d, w), Some(true));
        // and a package owns nothing as a feature of itself
        let (mut ws, v) = about_kerml(source, "v");
        assert_eq!(ws.judge("featuringType->isEmpty()", v), Some(true));
    }

    /// A metaclass the specification names and neither metamodel has answers
    /// nothing, and nothing is not false.
    ///
    /// `RequirementDefinition::stakeholderParameter` selects by
    /// `StakholderMembership` where the metaclass is a `StakeholderMembership`,
    /// so the select keeps nothing and the property is empty of every model.
    /// Two manglings of `featureMembership` sit beside it.
    #[test]
    fn a_metaclass_named_by_a_name_nothing_has_is_read_as_meant() {
        let (mut ws, requirement) = about(
            "package P {\n\tpart def Who;\n\
             \trequirement def R {\n\t\tstakeholder s : Who;\n\t}\n}\n",
            "R",
        );
        assert_eq!(
            ws.judge("stakeholderParameter->notEmpty()", requirement),
            Some(true)
        );
    }

    /// `Expression::function` is the function an expression is typed
    /// by, and a construction is typed by no function: `new A()`
    /// constructs an `A`, which is a classifier and not one.
    #[test]
    fn what_an_expression_is_typed_by_is_a_function_or_nothing() {
        let (mut ws, _) = about(
            "part def A;\npart def V {\n\tattribute m = new A();\n}\n",
            "m",
        );
        let made = ws
            .model()
            .ids()
            .find(|&id| ws.model().kind(id) == ElementKind::ConstructorExpression)
            .expect("the construction is built");
        assert_eq!(ws.judge("function = null", made), Some(true));
    }

    /// `Function::isModelLevelEvaluable` is derived and the metamodel
    /// gives no derivation for it, so it is read from the operator
    /// table the specification tabulates it in -- by qualified name,
    /// which is what the library declares each symbol under. "For all
    /// other Functions it is false", one a model declares among them.
    #[test]
    fn only_the_functions_the_operator_table_names_answer_whether_they_evaluate() {
        let (mut ws, plus) = about_kerml(
            "package DataFunctions {\n\tfunction '+';\n\tfunction '~';\n}\n",
            "+",
        );
        assert_eq!(ws.judge("isModelLevelEvaluable", plus), Some(true));
        let (mut ws, complement) = about_kerml(
            "package DataFunctions {\n\tfunction '+';\n\tfunction '~';\n}\n",
            "~",
        );
        assert_eq!(ws.judge("isModelLevelEvaluable", complement), Some(false));

        let (mut ws, own) = about_kerml("package K {\n\tfunction F;\n}\n", "F");
        assert_eq!(ws.judge("isModelLevelEvaluable", own), Some(false));
    }

    /// The ends the metamodel gives to an association rather than to
    /// either class it relates, which are read by looking the other way
    /// about -- and read from what was worked out once.
    #[test]
    fn the_ends_an_association_owns_are_read_the_other_way_about() {
        let (mut ws, w) = about("part def Car {\n\tpart v;\n\tpart w : Car :> v;\n}\n", "w");
        assert_eq!(ws.judge("typing->size() = 1", w), Some(true));
        assert_eq!(ws.judge("subsetting->size() = 1", w), Some(true));
        // a subsetting and a typing are both specializations
        assert_eq!(ws.judge("specialization->size() = 2", w), Some(true));
        // asked twice, from the one pass over the model
        assert_eq!(ws.judge("typing->size() = 1", w), Some(true));
        // and nothing redefines it
        assert_eq!(ws.judge("redefinition->isEmpty()", w), Some(true));

        // and the conjugation of `class B conjugates A;` is read from
        // the type it names rather than from the one it conjugates to
        let (mut ws, b) = about_kerml("package K {\n\tclass A;\n\tclass B conjugates A;\n}\n", "B");
        assert_eq!(ws.judge("conjugator->size() = 1", b), Some(true));
        let (mut ws, a) = about_kerml("package K {\n\tclass A;\n\tclass B conjugates A;\n}\n", "A");
        assert_eq!(ws.judge("conjugator->isEmpty()", a), Some(true));
    }

    /// The three the specification writes a metadata feature's
    /// constraint in terms of: the name an element answers to from the
    /// root, the element a name reads back to, and the metaclass of a
    /// thing -- which the constraint names so as to read it back.
    #[test]
    fn a_name_is_read_from_the_root_and_a_metaclass_named_by_it() {
        let mut ws = Workspace::new();
        ws.add_file(
            "kerml.kerml",
            "standard library package KerML {\n\
             \tpackage Core {\n\t\tmetaclass PartDefinition;\n\t}\n}\n",
        );
        ws.add_file(
            "test.sysml",
            "part def Car {\n\tdoc /* what is driven */\n\tpart w;\n}\n",
        );
        ws.resolve_all();
        let named = |ws: &Workspace, want: &str| {
            ws.named_elements()
                .find(|(_, declared)| *declared == want)
                .map(|(id, _)| id)
                .expect("the element is declared")
        };
        let (car, wheel) = (named(&ws, "Car"), named(&ws, "w"));

        assert_eq!(ws.judge("qualifiedName = 'Car'", car), Some(true));
        assert_eq!(ws.judge("qualifiedName = 'Car::w'", wheel), Some(true));
        // and the metaclass by the name it answers to, read back to
        // the same element it was named from
        assert_eq!(
            ws.judge(
                "oclType().qualifiedName = 'KerML::Core::PartDefinition'",
                car
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "resolveGlobal('KerML::Core::PartDefinition').memberElement = oclType()",
                car
            ),
            Some(true)
        );
        // read from the root, so what it is written of does not matter
        // -- `Feature::canAccess` writes it of a property a Feature
        // does not have -- and `modelElement` is what one caller reads
        // off what comes back
        assert_eq!(
            ws.judge(
                "subsettingFeature.resolveGlobal('KerML::Core::PartDefinition').modelElement \
                 = oclType()",
                car
            ),
            Some(true)
        );
        // a name nothing answers to reads back to nothing, which is
        // an answer and not a refusal to answer
        assert_eq!(
            ws.judge("resolveGlobal('Nowhere::atAll') = null", car),
            Some(true)
        );
        // and what cannot be asked says so rather than guessing: a
        // metaclass the library does not declare, the metaclass of
        // something that is not an element, a name that is not one,
        // and the name of something with none
        assert_eq!(ws.judge("oclType() = null", wheel), None);
        assert_eq!(ws.judge("declaredName.oclType() = null", car), None);
        // an operation asked of something that is not an element says
        // so, rather than saying it is not implemented
        assert_eq!(
            ws.judge("declaredName.instantiatedType() = null", car),
            None
        );
        assert_eq!(ws.judge("resolveGlobal(1) = null", car), None);
        let unnamed = ws
            .model()
            .ids()
            .find(|&id| ws.model().name(id).is_none() && ws.model().owner(id).is_some())
            .expect("the model builds something anonymous");
        assert_eq!(ws.judge("qualifiedName = null", unnamed), Some(true));
        let root = ws
            .model()
            .ids()
            .find(|&id| ws.model().owner(id).is_none())
            .expect("everything is read from the root");
        assert_eq!(ws.judge("qualifiedName = null", root), Some(true));
    }

    #[test]
    fn the_evaluation_answers_what_the_model_carries() {
        let (mut ws, car) = about(
            "part def Source;\nabstract part def Car :> Source {\n\tin part w : Source;\n}\n",
            "Car",
        );

        // a property the model keeps, read from the element the rule is
        // about and through a navigation
        assert_eq!(ws.judge("isAbstract = true", car), Some(true));
        assert_eq!(ws.judge("declaredName = 'Car'", car), Some(true));
        assert_eq!(ws.judge("declaredName <> 'Lorry'", car), Some(true));

        // the metaclass tests, over the element and over a collection
        assert_eq!(
            ws.judge("self.oclIsKindOf(PartDefinition)", car),
            Some(true)
        );
        assert_eq!(ws.judge("self.oclIsKindOf(Behavior)", car), Some(false));
        assert_eq!(ws.judge("self.oclIsTypeOf(Definition)", car), Some(false));

        // the logical operators, including the three that answer
        // without their second half
        assert_eq!(ws.judge("false and unmodelled", car), Some(false));
        assert_eq!(ws.judge("true or unmodelled", car), Some(true));
        assert_eq!(ws.judge("false implies unmodelled", car), Some(true));
        assert_eq!(ws.judge("not (declaredName = 'Lorry')", car), Some(true));
        assert_eq!(ws.judge("isAbstract xor false", car), Some(true));

        // `if`, `let`, arithmetic and the range
        assert_eq!(
            ws.judge("if isAbstract then 1 else 2 endif = 1", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("let n : Integer = 3 in n - 1 = 2", car),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Sequence{1..3}->size() = 3 and 2 <= 3 and 3 >= 3 and 1 < 2 and 3 > 2",
                car
            ),
            Some(true)
        );

        // and the collection operations, over what the element owns
        assert_eq!(
            ws.judge("Set{1, 2, 3}->select(n | n > 1)->size() = 2", car),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1, 2}->forAll(n | n > 0) and Set{1, 2}->exists(n | n = 2)",
                car
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1, 2}->including(3)->excluding(1)->includes(3) and Set{1}->excludes(2)",
                car
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1, 2}->union(Set{3})->intersection(Set{2, 3})->asSet()->size() = 2",
                car
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1, 2}->isUnique(n | n) and Set{1, 2}->reject(n | n = 1)->first() = 2",
                car
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1, 2}->collect(n | n - 1)->last() = 1 and Set{1, 2}->at(2) = 2",
                car
            ),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1}->notEmpty() and Set{}->isEmpty() and Set{1, 2}->any(n | n = 2) = 2",
                car
            ),
            Some(true)
        );

        // A library name nothing in this workspace answers to is not a
        // model failing the rule: the library is simply not loaded, and
        // saying `false` would report every model checked without one.
        assert_eq!(
            ws.judge("self.specializesFromLibrary('Parts::Part')", car),
            None
        );
    }

    /// Every corner of the evaluation, reached from OCL a rule could be
    /// written in.
    #[test]
    fn the_corners_of_the_evaluation() {
        let (mut ws, car) = about(
            "package Parts {\n\tpart def Part;\n}\n\
             package Actions {\n\taction def Action;\n}\n\
             part def Car :> Source;\npart def Source;\n",
            "Car",
        );

        // nothing, as a collection and as something to navigate through
        assert_eq!(ws.judge("null->size() = 0", car), Some(true));
        assert_eq!(ws.judge("null.declaredName = null", car), Some(true));
        assert_eq!(ws.judge("null = Set{}", car), Some(true));
        assert_eq!(
            ws.judge("Set{null}.declaredName->isEmpty()", car),
            Some(true)
        );

        // a name bound twice, in a `let` and over a lambda
        assert_eq!(
            ws.judge("let n : Integer = 1 in let n : Integer = 2 in n = 2", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("Set{1}->forAll(n | Set{2}->forAll(n | n = 2))", car),
            Some(true)
        );

        // `or` where the left half does not settle it
        assert_eq!(ws.judge("1 = 2 or 1 = 1", car), Some(true));

        // a collection operation that leaves its variable unwritten is
        // read of each element in turn -- and says so rather than
        // guessing where the elements are not elements at all
        assert_eq!(
            ws.judge("Sequence{1, 2}->exists(oclIsKindOf(Feature))", car),
            None
        );
        // the transitive closure of a body, which stops when nothing
        // new turns up rather than going round for ever, and answers
        // with what it started from as well
        assert_eq!(
            ws.judge("Set{1}->closure(n | Set{})->size() = 1", car),
            Some(true)
        );
        assert_eq!(
            ws.judge(
                "Set{1}->closure(n | if n = 1 then Set{2} else Set{} endif)->size() = 2",
                car
            ),
            Some(true)
        );
        // and one that keeps coming back to where it started stops
        // there rather than going round for ever
        assert_eq!(
            ws.judge("Set{1}->closure(n | Set{1})->size() = 1", car),
            Some(true)
        );
        // a walk it cannot take a step of does not answer half of one
        assert_eq!(
            ws.judge("Set{self}->closure(t | t.operator)->isEmpty()", car),
            None
        );
        // `owningNamespace.qualifiedName + '::' + escapedName()` --
        // the specification adds strings to build a name, and numbers
        // where it counts
        assert_eq!(ws.judge("'a' + 'b' = 'ab'", car), Some(true));
        assert_eq!(ws.judge("1 + 2 = 3", car), Some(true));
        // `Set(Element){}` names the type its emptiness is empty of,
        // which says nothing the values do not
        assert_eq!(ws.judge("Set(Element){}->isEmpty()", car), Some(true));
        // `*` is the unbounded end of a multiplicity: equal to itself
        // and to no number, which is what a bound is compared for
        assert_eq!(ws.judge("* = *", car), Some(true));
        assert_eq!(ws.judge("* = 1", car), Some(false));
        assert_eq!(ws.judge("0 = *", car), Some(false));
        // `relatedFeature->subSequence(2, size)` is every end but the
        // first, counted from one and taking both ends
        assert_eq!(
            ws.judge("Sequence{1, 2, 3}->subSequence(2, 3)->size() = 2", car),
            Some(true)
        );
        // one past the end is the empty sequence, which is what a
        // connector with a single related feature asks for
        assert_eq!(
            ws.judge("Sequence{1}->subSequence(2, 1)->isEmpty()", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("Sequence{1}->subSequence(0, 1)->size() = 1", car),
            None
        );
        // an end that is not a number, on either side, and one written
        // without the pair of them
        assert_eq!(
            ws.judge("Sequence{1}->subSequence('a', 1)->isEmpty()", car),
            None
        );
        assert_eq!(
            ws.judge("Sequence{1}->subSequence(1, 'a')->isEmpty()", car),
            None
        );
        assert_eq!(
            ws.judge("Sequence{1}->subSequence(1)->isEmpty()", car),
            None
        );
        // a cast reads a property and the cast itself adds nothing;
        // the metamodel spells it both ways
        assert_eq!(ws.judge("oclAsType(Type).isAbstract", car), Some(false));
        assert_eq!(ws.judge("oclAsKindOf(Type).isAbstract", car), Some(false));
        // What an operation returns is not one of the arguments it is
        // called with. Six name that parameter `result`, and each is
        // called with one fewer than it declares -- so `evaluate` takes
        // the one the specification passes it.
        assert_eq!(
            sysml_model::OPERATIONS
                .iter()
                .filter(|it| it.name == "evaluate")
                .map(|it| it.parameters)
                .collect::<Vec<_>>(),
            [&["target"]; 5]
        );
        // the exact question, which the specification never writes,
        // beside the kind question it spells `oclIsType`
        assert_eq!(ws.judge("oclIsTypeOf(PartDefinition)", car), Some(true));
        assert_eq!(ws.judge("oclIsTypeOf(Definition)", car), Some(false));
        assert_eq!(ws.judge("oclIsType(Definition)", car), Some(true));
        // an iterator reads one body, and a collection operation
        // written with more than one is not OCL this reads
        assert_eq!(ws.judge("Set{1}->exists(1 = 1, 2 = 2)", car), None);
        // and what a type specializes is worked out here with the
        // standard's implied supertypes in it, which is what every rule
        // asking for them asks for -- so leaving them out is not
        // something this can answer
        assert_eq!(ws.judge("supertypes(true)->isEmpty()", car), None);
        assert_eq!(ws.judge("supertypes(false)->notEmpty()", car), Some(true));
        // a metaclass is a question about something that stands for one,
        // and a number stands for none -- so selecting by kind keeps it
        // out rather than reading it as one
        assert_eq!(
            ws.judge("Set{1}->selectByKind(Package)->isEmpty()", car),
            Some(true)
        );
        // an operation written of many things is written of each of
        // them, and what each answers with joins what the rest do
        assert_eq!(
            ws.judge("Set{self}.supertypes(false)->notEmpty()", car),
            Some(true)
        );
        // and `self` is not taken over by one, however deep: it still
        // means the element the constraint is being asked of
        assert_eq!(
            ws.judge(
                "Set{self}->exists(Set{self}->exists(self.declaredName = 'Car'))",
                car
            ),
            Some(true)
        );

        // navigating a collection of elements, and navigating something
        // that is not an element at all
        assert_eq!(
            ws.judge("Set{self, self}.declaredName->size() = 2", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("Set{self}.ownedRelationship->notEmpty()", car),
            Some(true)
        );
        assert_eq!(ws.judge("Set{1}->first().declaredName = null", car), None);

        // the ways an operation is asked for something it cannot give
        assert_eq!(ws.judge("Set{1}->at(0) = 1", car), None);
        assert_eq!(ws.judge("Set{1}->includes()", car), None);
        assert_eq!(ws.judge("Set{1}->forAll(n | n)", car), None);
        assert_eq!(ws.judge("self.oclIsKindOf(NotAMetaclass)", car), None);
        assert_eq!(ws.judge("self.oclIsKindOf(1)", car), None);
        assert_eq!(
            ws.judge("Set{self}->selectByKind(NotAMetaclass)->isEmpty()", car),
            None
        );
        assert_eq!(ws.judge("Set{1}->first().specializes(self)", car), None);
        assert_eq!(
            ws.judge("Set{1}->first().specializesFromLibrary('Parts::Part')", car),
            None
        );

        // `isUnique`, with and without a variable, and both answers
        assert_eq!(ws.judge("Set{1, 2}->isUnique()", car), Some(true));
        assert_eq!(ws.judge("Set{1, 1}->isUnique(n | n)", car), Some(false));
        assert_eq!(ws.judge("Set{1}->isUnique(n | operator)", car), None);

        // and the library names, answered out of packages that are
        // there: what it does specialize, what it does not, and itself
        assert_eq!(
            ws.judge("self.specializesFromLibrary('Parts::Part')", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("self.specializesFromLibrary('Actions::Action')", car),
            Some(false)
        );
        assert_eq!(ws.judge("self.specializes(self)", car), Some(true));
    }

    /// A `Set` and a `Bag` keep no order, so two of them holding the same
    /// are equal however each lists it; an `OrderedSet` and a `Sequence`
    /// keep one, and are equal only in the same order. Compared as lists,
    /// `validateFeatureCrossFeatureType` -- `crossFeature.type->asSet() =
    /// type->asSet()` -- failed an end whose cross feature named the
    /// same two types the other way round.
    #[test]
    fn a_set_is_equal_to_another_holding_the_same_in_any_order() {
        let (mut ws, car) = about("part def Car;\n", "Car");
        for (ocl, holds) in [
            ("Set{1, 2} = Set{2, 1}", true),
            ("Bag{1, 2, 2} = Bag{2, 1, 2}", true),
            ("Bag{1, 2, 2} = Bag{1, 1, 2}", false),
            ("Set{1, 2} = Set{1, 3}", false),
            ("Sequence{1, 2}->asSet() = Sequence{2, 1}->asSet()", true),
            ("Set{1, 2}->select(n | n > 0) = Set{2, 1}", true),
            ("Set{1, 2}->including(3) = Set{3, 2, 1}", true),
            ("Set{1, 2}->collect(n | n) = Bag{2, 1}", true),
            ("Set{Set{1, 2}} = Set{Set{2, 1}}", true),
            ("Sequence{1, 2} = Sequence{2, 1}", false),
            ("OrderedSet{1, 2} = OrderedSet{2, 1}", false),
            (
                "Sequence{1, 2}->asOrderedSet() = Sequence{2, 1}->asOrderedSet()",
                false,
            ),
            ("Sequence{1, 2} = Sequence{1, 2}", true),
        ] {
            assert_eq!(ws.judge(ocl, car), Some(holds), "{ocl}");
        }
    }

    /// A number the model stores, of the two kinds it stores.
    #[test]
    fn a_number_in_the_model_is_read_as_one() {
        let mut ws = Workspace::new();
        ws.add_file(
            "test.sysml",
            "attribute whole = 1;\nattribute part = 1.5;\n",
        );
        ws.resolve_all();
        let of_kind = |ws: &Workspace, kind: ElementKind| {
            ws.model()
                .ids()
                .find(|&id| ws.model().kind(id) == kind)
                .expect("the literal is built")
        };
        let whole = of_kind(&ws, ElementKind::LiteralInteger);
        let real = of_kind(&ws, ElementKind::LiteralRational);
        assert_eq!(ws.judge("value = 1", whole), Some(true));
        // a real number is not something this compares, and saying so
        // is the honest answer
        assert_eq!(ws.judge("value = 1", real), None);
    }

    /// The answer that is neither true nor false is the point: a model
    /// this toolchain builds is smaller than the abstract syntax the
    /// constraints navigate, and reading what is missing as `false`
    /// reports a violation of a model that never said any such thing.
    #[test]
    fn what_the_model_does_not_build_is_unknown_rather_than_false() {
        let (mut ws, car) = about("part def Car;\n", "Car");

        // a property of the abstract syntax this model does not build
        assert_eq!(ws.judge("operator = '.'", car), None);
        // ownership is the containment this model keeps, so it answers:
        // a definition written at the top of a file is owned by the root
        // namespace, which is no type
        assert_eq!(ws.judge("owner <> null", car), Some(true));
        assert_eq!(ws.judge("owningType <> null", car), Some(false));
        // an operation nothing here implements
        assert_eq!(ws.judge("referencedFeatureTarget() <> null", car), None);
        assert_eq!(ws.judge("self->sortedBy(f | f)->size() = 0", car), None);
        // and anything an unknown reaches
        assert_eq!(ws.judge("not (operator = '.')", car), None);
        assert_eq!(ws.judge("operator = '.' and isAbstract", car), None);
        assert_eq!(
            ws.judge("if operator = '.' then true else false endif", car),
            None
        );
        assert_eq!(ws.judge("Set{1}->forAll(n | operator = '.')", car), None);
        assert_eq!(ws.judge("operator->size() = 0", car), None);
        // a body that is not a condition at all
        assert_eq!(ws.judge("declaredName", car), None);
    }

    /// A derived property is one the metamodel declares is never
    /// stored, so a model that held it would hold it twice. What
    /// answers for it is the specification's own account of how it is
    /// worked out, evaluated the same way a constraint is.
    #[test]
    fn a_derived_property_is_worked_out_the_way_the_specification_says() {
        let (mut ws, a) = about("part def Car {\n\tattribute a;\n\tpart w;\n}\n", "a");
        // `deriveUsageIsReference: isReference = not isComposite`, and
        // an attribute is referential
        assert_eq!(ws.judge("isReference", a), Some(true));

        let (mut ws, w) = about("part def Car {\n\tattribute a;\n\tpart w;\n}\n", "w");
        assert_eq!(ws.judge("isReference", w), Some(false));

        // A derivation reaching for what the model does not build is answered by
        // neither; one reaching for what it does is answered outright.
        // `ownedMember` is read off the memberships, and a membership stands for
        // each member the containment holds -- so nothing an empty answer could
        // be hiding.
        //
        // Relationships answer the same way and once did not: an empty answer was
        // called ambiguous, and the doubt costs a great many answers over the corpus.
        // The published abstract syntax settles it -- a literal is written closed
        // on itself, owning nothing.
        let (mut ws, car) = about("part def Car;\n", "Car");
        assert_eq!(ws.judge("ownedMember->isEmpty()", car), Some(true));
        assert_eq!(ws.judge("ownedSpecialization->isEmpty()", car), Some(true));
        assert_eq!(ws.judge("ownedRelationship->isEmpty()", car), Some(true));
    }

    /// A `selectByKind` that keeps nothing says one thing where the
    /// model has such elements elsewhere and another where it has none
    /// anywhere: the second is this toolchain not building them, and
    /// answering "none, so the rule is satisfied" is a false assurance.
    #[test]
    fn keeping_none_of_a_kind_nothing_builds_is_unknown() {
        let (mut ws, car) = about("part def Car {\n\tpart w;\n}\n", "Car");
        // nothing here builds a conjugation, so "at most one of them"
        // is not something this can vouch for
        assert_eq!(
            ws.judge(
                "ownedRelationship->selectByKind(Conjugation)->size() <= 1",
                car
            ),
            None
        );
        // where the kind is built, the selection is the answer
        let (mut ws, w) = about("part def Car {\n\tpart v;\n\tpart w :> v;\n}\n", "w");
        assert_eq!(
            ws.judge("ownedRelationship->selectByKind(Subsetting)->size() = 1", w),
            Some(true)
        );
    }

    /// `isConjugated` is the one derived property of a Type that the
    /// metamodel states in prose and states nowhere in OCL, so nothing
    /// the evaluation reads can work it out. It is answered from what
    /// the type owns, which is what the prose says it means.
    #[test]
    fn a_type_is_conjugated_when_it_owns_the_conjugation_that_says_so() {
        let conjugated = "package K {\n\tclass A;\n\tclass B conjugates A;\n}\n";
        let mut ws = Workspace::new();
        ws.add_file("c.kerml", conjugated);
        ws.resolve_all();
        let named = |ws: &Workspace, want: &str| {
            ws.named_elements()
                .find(|(_, name)| *name == want)
                .map(|(id, _)| id)
                .expect("the class is declared")
        };
        let (a, b) = (named(&ws, "A"), named(&ws, "B"));
        assert_eq!(ws.judge("isConjugated", b), Some(true));
        // the original of a conjugation is not itself conjugated
        assert_eq!(ws.judge("isConjugated", a), Some(false));
    }

    /// The specification's own OCL names five properties with a final
    /// `s` that no metaclass declares, and declares all five without
    /// it. Read as written they answer nothing at all; read as meant
    /// they answer what the constraint is asking about.
    #[test]
    fn a_name_the_specification_writes_with_an_s_it_declares_without_one() {
        let (mut ws, car) = about("part def Car {\n\tpart w;\n}\n", "Car");
        // `Type::featureMembership` is what the metamodel declares, and
        // `validateElementFilterMembershipConditionIsBoolean` navigates
        // `featureMemberships`
        assert_eq!(
            ws.judge(
                "featureMemberships->size() = featureMembership->size()",
                car
            ),
            Some(true)
        );
        // and the reading only speaks where the written name is
        // declared nowhere: `featuringType` is a Feature's, so asking a
        // definition for it is still unanswered rather than answered
        // under a name that happens to be one letter away
        assert_eq!(ws.judge("featuringTypes->isEmpty()", car), None);
    }

    /// A `Set` and an `OrderedSet` hold each value once; a `Bag` and a
    /// `Sequence` hold what they were given.
    ///
    /// What this is really about is the memberships a type inherits.
    /// They arrive by as many routes as its supertypes have in common,
    /// and a literal reaches `Base::things::that` five times over. Held
    /// five times, "exactly one return parameter" is true of nothing.
    #[test]
    fn a_set_holds_each_value_once_and_a_sequence_holds_what_it_was_given() {
        let (mut ws, car) = about("part def Car {\n\tpart w;\n}\n", "Car");
        assert_eq!(
            ws.judge("Set{1, 1, 2}->asSet()->size() = 2", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("Set{1, 2}->union(Set{2, 3})->size() = 3", car),
            Some(true)
        );
        assert_eq!(
            ws.judge("Set{1, 1, 2}->asSequence()->size() = 3", car),
            Some(true)
        );
    }

    /// A transitive closure answers with what it started from as well.
    ///
    /// `Feature::allRedefinedFeatures()` ends `->prepend(self)`. Read without
    /// the source it says only `self`, since nearly every feature redefines
    /// directly and nothing further -- and `removeRedefinedFeatures`, which is
    /// how a type stops inheriting what it has redefined, goes down with it.
    #[test]
    fn a_closure_answers_with_what_it_started_from() {
        const CHAIN: &str = "part def Car { part u; } part def Van :> Car { part v :>> u; } \
             part def Bus :> Van { part w :>> v; }";
        const WALK: &str =
            "ownedRedefinition.redefinedFeature->closure(ownedRedefinition.redefinedFeature)";
        // `w` redefines `v`, which redefines `u`: the walk answers with
        // both, the one it started from included
        let (mut ws, w) = about(CHAIN, "w");
        assert_eq!(ws.judge(&format!("{WALK}->size() = 2"), w), Some(true));
        // `u` redefines nothing, so the walk answers with nothing
        let (mut ws, u) = about(CHAIN, "u");
        assert_eq!(ws.judge(&format!("{WALK}->isEmpty()"), u), Some(true));
    }

    /// What the metamodel declares single-valued answers with the value, not
    /// with a collection holding it.
    ///
    /// `ownedPortConjugator.originalPortDefinition = originalPortDefinition`
    /// compares one against one, and a collection of one is equal to neither
    /// side of it.
    #[test]
    fn what_the_metamodel_declares_one_of_is_answered_as_one() {
        let (mut ws, b) = about_kerml("package K {\n\tclass A;\n\tclass B conjugates A;\n}\n", "B");
        assert_eq!(ws.judge("ownedConjugator <> null", b), Some(true));
        assert_eq!(
            ws.judge("ownedConjugator.originalType <> null", b),
            Some(true)
        );
        // a class that conjugates nothing has no conjugator, which is
        // null rather than an empty collection
        let (mut ws, a) = about_kerml("package K {\n\tclass A;\n\tclass B conjugates A;\n}\n", "A");
        assert_eq!(ws.judge("ownedConjugator = null", a), Some(true));
        // and what it declares many of still answers with all of them
        let (mut ws, car) = about("part def Car {\n\tpart v;\n\tpart w :> v;\n}\n", "w");
        assert_eq!(ws.judge("ownedSubsetting->size() = 1", car), Some(true));
    }

    /// Every closing this supplies is one the specification's own text
    /// leaves out, and supplying it is what lets the body be read.
    ///
    /// Held so that an entry cannot go stale: were the metamodel to
    /// close one of these itself, the text it is written against would
    /// no longer be there to close.
    #[test]
    fn what_is_closed_here_is_open_in_the_specification() {
        for (name, written, meant) in UNCLOSED {
            let bodies: Vec<&str> = sysml_model::DERIVATIONS
                .iter()
                .filter(|it| it.name == name)
                .map(|it| it.ocl)
                .chain(
                    sysml_model::OPERATIONS
                        .iter()
                        .filter(|it| it.name == name)
                        .map(|it| it.ocl),
                )
                .chain(
                    sysml_model::RULES
                        .iter()
                        .filter(|it| it.name == name)
                        .map(|it| it.ocl),
                )
                .collect();
            // a name may be stated of several metaclasses, and only
            // the text carrying the slip is the one this closes
            let open: Vec<&str> = bodies
                .into_iter()
                .filter(|it| it.contains(written))
                .collect();
            assert_eq!(open.len(), 1, "`{name}` is written `{written}` once");
            let body = |ocl: &str| match ocl.split_once('=') {
                Some((head, body)) if head.trim().chars().all(char::is_alphanumeric) => {
                    body.to_string()
                }
                _ => ocl.to_string(),
            };
            assert!(
                crate::ocl::parse(&body(open[0])).is_err(),
                "`{name}` cannot be read as the specification writes it"
            );
            assert!(
                crate::ocl::parse(&body(&closed(name, open[0]))).is_ok(),
                "`{name}` reads once `{meant}` closes it"
            );
        }
    }

    /// What a type inherits is what it specializes, less what is
    /// private to that and less what a redefinition has replaced.
    ///
    /// The metamodel works this out through five operations that call
    /// one another over every supertype, and no depth of evaluation
    /// completes them. The resolver walks the same specializations to
    /// find a name, so that walk is the answer.
    #[test]
    fn what_a_type_inherits_is_what_it_specializes_declares() {
        const MODEL: &str = "part def Sup {\n\tpart w;\n\tprivate part kept;\n}\n                             part def Sub :> Sup;\n";
        let (mut ws, sub) = about(MODEL, "Sub");
        // `w` and not `kept`: what a type keeps to itself is not
        // inherited
        assert_eq!(ws.judge("inheritedMembership->size() = 1", sub), Some(true));
        let (mut ws, sup) = about(MODEL, "Sup");
        assert_eq!(ws.judge("inheritedMembership->isEmpty()", sup), Some(true));

        // A member declared with a role the standard allows one of
        // stands in the place of the one that would be inherited.
        const ROLES: &str = "requirement def R {\n\tsubject s;\n}\n                             requirement def R2 :> R {\n\tsubject t;\n}\n                             requirement def R3 :> R;\n";
        let (mut ws, two) = about(ROLES, "R2");
        assert_eq!(
            ws.judge(
                "inheritedMembership->selectByKind(SubjectMembership)->isEmpty()",
                two
            ),
            Some(true)
        );
        // and one that declares none inherits the one that is there
        let (mut ws, three) = about(ROLES, "R3");
        assert_eq!(
            ws.judge(
                "inheritedMembership->selectByKind(SubjectMembership)->size() = 1",
                three
            ),
            Some(true)
        );
    }

    /// Every membership in a namespace: the containments it keeps and
    /// what its imports bring in. The metamodel derives it as the union
    /// of the two, and the resolver works out what an import brings in
    /// for name lookup already.
    #[test]
    fn every_membership_of_a_namespace_is_what_it_keeps_and_what_it_brings_in() {
        const MODEL: &str = "package P {\n\tpart a;\n}\n                             package Q {\n\timport P::*;\n\tpart b;\n}\n";
        let (mut ws, q) = about(MODEL, "Q");
        // what it owns is `b`; the import is a relationship and not a
        // membership, however many it brings in
        assert_eq!(ws.judge("ownedMembership->size() = 1", q), Some(true));
        // and `a` comes in besides
        assert_eq!(ws.judge("membership->size() = 2", q), Some(true));
        // a namespace importing nothing keeps only what it owns
        let (mut ws, p) = about(MODEL, "P");
        assert_eq!(ws.judge("membership->size() = 1", p), Some(true));
    }

    /// A flag the builder reads off the source for every metaclass that
    /// has it is one a model can be silent about, and silence there is
    /// the specification's own default rather than something this
    /// cannot answer.
    #[test]
    fn a_flag_the_source_did_not_write_is_the_default_the_specification_states() {
        let (mut ws, car) = about("part def Car;\n", "Car");
        // written nowhere, and the metamodel says what that means
        assert_eq!(ws.judge("isAbstract", car), Some(false));
        assert_eq!(ws.judge("isVariation", car), Some(false));
        // `isUnique` is the one that holds unless the source says
        // otherwise, and the answer comes from the metamodel either way
        let (mut ws, w) = about("part def Car {\n\tpart w;\n}\n", "w");
        assert_eq!(ws.judge("isUnique", w), Some(true));
        let (mut ws, w) = about("part def Car {\n\tpart w [*] nonunique;\n}\n", "w");
        assert_eq!(ws.judge("isUnique", w), Some(false));

        // and a property the builder does not read is still unknown
        assert_eq!(ws.judge("operator = \'.\'", w), None);
    }

    /// What a usage is typed by, under the name its own metaclass gives it.
    ///
    /// `Usage::definition` -- "the Definitions that are types of this Usage"
    /// -- and `occurrenceDefinition`, `partDefinition` and their kin, each
    /// stated in prose and none in OCL. `individual def IO1;` is an occurrence
    /// definition that names no kind, which is what `isIndividual` is declared
    /// on.
    #[test]
    fn a_usage_is_typed_by_the_definitions_it_names() {
        let source = "package K {\n\
                      \tindividual def IO1;\n\
                      \tpart def P;\n\
                      \tpart p : P;\n\
                      \tindividual occurrence io : IO1;\n\
                      \tindividual timeslice t :> io;\n\
                      }\n";
        let (mut ws, part) = about(source, "p");
        assert_eq!(ws.judge("partDefinition->notEmpty()", part), Some(true));
        // `individual def` names no kind and is an occurrence
        // definition all the same
        let (mut ws, occurrence) = about(source, "io");
        assert_eq!(
            ws.judge(
                "occurrenceDefinition->selectByKind(OccurrenceDefinition)\
                 ->select(isIndividual)->size() = 1",
                occurrence
            ),
            Some(true)
        );
        // and a usage is typed by what the usage it subsets is typed by
        let (mut ws, slice) = about(source, "t");
        assert_eq!(ws.judge("individualDefinition <> null", slice), Some(true));
    }

    /// Which way a feature is passed, as seen from a type.
    ///
    /// `Type::directionOfExcluding` is defined by recursion over every
    /// supertype of every feature of every type, which the bound on
    /// derivation depth stops short of -- and it stands between every
    /// constraint that counts what a behaviour is handed and an answer.
    /// A conjugated type turns what it takes in into what it puts out.
    #[test]
    fn the_direction_of_a_feature_is_seen_from_a_type() {
        let (mut ws, def) = about(
            "port def P {\n\tin attribute a;\n}\npart def Q :> P;\n",
            "P",
        );
        assert_eq!(
            ws.judge(
                "directionOf(feature->any(true)) = FeatureDirectionKind::_'in'",
                def
            ),
            Some(true)
        );
        // what a type does not own, it gives the direction its
        // supertypes give
        let (mut ws, sub) = about(
            "port def P {\n\tin attribute a;\n}\npart def Q :> P;\n",
            "Q",
        );
        assert_eq!(
            ws.judge(
                "feature->select(f | directionOf(f) = FeatureDirectionKind::_'in')->notEmpty()",
                sub
            ),
            Some(true)
        );
        // and one it never heard of has none
        assert_eq!(ws.judge("directionOf(self) = null", sub), Some(true));
        // asked of something that is not a feature of a type, it cannot
        // say either way
        assert_eq!(ws.judge("directionOf(1) = null", sub), None);
        assert_eq!(ws.judge("self.isAbstract.directionFor(self)", sub), None);

        // a conjugated type turns what it takes in into what it puts
        // out, and the other way about: `port p : ~P` is typed by the
        // conjugate `P` owns
        let source = "port def P {\n\tin attribute a;\n\tout attribute b;\n}\n\
                      part def Q {\n\tport p : ~P;\n}\n";
        let (mut ws, conjugate) = about(source, "~P");
        for seen in ["out", "_'in'"] {
            assert_eq!(
                ws.judge(
                    &format!(
                        "feature->select(f | directionOf(f) = FeatureDirectionKind::{seen})\
                         ->size() = 1"
                    ),
                    conjugate
                ),
                Some(true),
                "one feature of the conjugate is {seen}"
            );
        }
        // `Feature::directionFor(type) = type.directionOf(self)` is the
        // same question asked from the feature's side
        let (mut ws, taken) = about(source, "a");
        assert_eq!(
            ws.judge(
                "directionFor(owningType) = FeatureDirectionKind::_'in'",
                taken
            ),
            Some(true)
        );
    }

    /// A parameter membership fixes the direction of what it owns, and each
    /// names that one thing under a name of its own.
    ///
    /// `ParameterMembership::parameterDirection = FeatureDirectionKind::_'in'`,
    /// so a `subject` is what a requirement takes in -- `input->first() =
    /// subjectParameter` asks for a subject that is an input, and none was.
    #[test]
    fn a_parameter_membership_directs_and_names_what_it_owns() {
        let (mut ws, req) = about("requirement def R {\n\tsubject s;\n\tactor a;\n}\n", "R");
        assert_eq!(ws.judge("input->notEmpty()", req), Some(true));
        assert_eq!(
            ws.judge("input->first() = subjectParameter", req),
            Some(true)
        );
        // an actor is taken in the same way
        let (mut ws, actor) = about("requirement def R {\n\tsubject s;\n\tactor a;\n}\n", "a");
        assert_eq!(
            ws.judge("direction = FeatureDirectionKind::_'in'", actor),
            Some(true)
        );
        // and what is handed to something is not part of what it is
        // made of
        assert_eq!(ws.judge("isReference", actor), Some(true));
    }

    /// `direction` is written where it holds and nowhere else.
    ///
    /// `in`, `out` and `inout` are all the notation has to write, so a
    /// feature written without one has none -- the metamodel declares
    /// the property optional and states no default. Read as a property
    /// this model does not build, every constraint that counts a
    /// behaviour's input parameters was answered "cannot say".
    #[test]
    fn a_direction_the_source_did_not_write_is_none() {
        let (mut ws, w) = about("part def Car {\n\tin part w;\n}\n", "w");
        assert_eq!(
            ws.judge("direction = FeatureDirectionKind::_'in'", w),
            Some(true)
        );
        assert_eq!(ws.judge("direction = null", w), Some(false));
        let (mut ws, w) = about("part def Car {\n\tpart w;\n}\n", "w");
        assert_eq!(ws.judge("direction = null", w), Some(true));
        // and a metaclass that declares no direction at all still
        // cannot say
        let (mut ws, car) = about("part def Car;\n", "Car");
        assert_eq!(ws.judge("direction = null", car), None);
    }

    /// A constraint calls an operation of the abstract syntax as readily
    /// as it navigates a property, and the metamodel defines what each
    /// one answers in the same OCL.
    #[test]
    fn an_operation_answers_what_the_specification_says_it_answers() {
        let (mut ws, car) = about("part def Car;\n", "Car");
        // `Type::isCompatibleWith(other) = specializes(other)`, and
        // everything specializes itself
        assert_eq!(ws.judge("self.isCompatibleWith(self)", car), Some(true));
        // one nothing defines is still unknown
        assert_eq!(ws.judge("self.noSuchOperation() = 1", car), None);
        // and so is one asked of something that is not an element:
        // every operation the specification defines is of a metaclass
        assert_eq!(ws.judge("self.isAbstract.noSuchOperation()", car), None);
    }

    /// `assign v := 1;` refers to `v` without owning it, and the
    /// specification asks for exactly that: `An AssignmentActionUsage
    /// must have an ownedMembership that is not an OwningMembership and
    /// whose memberElement is a Feature.` Asking it needs the implicit
    /// iterator as well, since the constraint binds no variable to read
    /// the memberships of.
    ///
    /// The value is a name rather than a literal: with no library loaded
    /// here, a literal has no result to inherit, and the value assigned is
    /// in the model as the second argument.
    #[test]
    fn what_an_assignment_refers_to_is_there_to_be_asked_for() {
        let mut ws = Workspace::new();
        let file = ws.add_file(
            "test.sysml",
            "action def A {\n\tattribute v;\n\tattribute w;\n\taction x;\n\tassign v := w;\n}\n",
        );
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);

        assert!(checked.violations.is_empty(), "{checked:?}");
        assert!(
            checked
                .held
                .contains(&"validateAssignmentActionUsageReferent"),
            "{checked:?}"
        );
    }

    /// The standard owns every member through a `Membership`; this
    /// model owns it directly and keeps what the membership said on the
    /// member itself. Put back together the two are the same thing --
    /// which is what lets a constraint navigate `ownedMembership` at
    /// all, and half of them do.
    #[test]
    fn a_membership_the_model_keeps_as_containment_answers_like_one() {
        let (mut ws, car) = about(
            "part def W;\npart def Car {\n\tprivate part wheel : W;\n}\n",
            "Car",
        );
        let one = |what: &str| format!("ownedMembership->at(1).{what}");

        // the member it relates and the namespace it is owned by
        assert_eq!(ws.judge("ownedMembership->size() = 1", car), Some(true));
        assert_eq!(
            ws.judge(&one("memberElement.declaredName = 'wheel'"), car),
            Some(true)
        );
        assert_eq!(
            ws.judge(&one("ownedMemberFeature.declaredName = 'wheel'"), car),
            Some(true)
        );
        assert_eq!(
            ws.judge(&one("membershipOwningNamespace = self"), car),
            Some(true)
        );
        // and what the source wrote of the membership itself, which the
        // model keeps on the member
        assert_eq!(ws.judge(&one("memberName = 'wheel'"), car), Some(true));
        assert_eq!(
            ws.judge(&one("visibility = VisibilityKind::private"), car),
            Some(true)
        );
        // a feature of a type sits behind a `FeatureMembership`, so it
        // is one of those the type owns and not merely a membership
        assert_eq!(
            ws.judge("ownedFeatureMembership->size() = 1", car),
            Some(true)
        );
        // anything else about it is unknown rather than guessed at
        assert_eq!(ws.judge(&one("isImplied"), car), None);

        // Read from the member, the same membership stands for the same
        // containment. A typing is a relationship and nothing else, so
        // its owner owns it without one.
        let (mut ws, wheel) = about(
            "part def W;\npart def Car {\n\tprivate part wheel : W;\n}\n",
            "wheel",
        );
        assert_eq!(
            ws.judge("owningMembership.memberElement = self", wheel),
            Some(true)
        );
        assert_eq!(
            ws.judge("owningFeatureMembership <> null", wheel),
            Some(true)
        );
        assert_eq!(
            ws.judge("owningType.declaredName = 'Car'", wheel),
            Some(true)
        );
        let typing = ws
            .model()
            .ids()
            .find(|&id| ws.model().kind(id) == ElementKind::FeatureTyping)
            .expect("the typing is reified");
        assert_eq!(ws.judge("owningMembership = null", typing), Some(true));
        // a package member is owned plainly, so it is behind no feature
        // membership at all
        let (mut ws, package) = about("package P {\n\tpart def Q;\n}\n", "Q");
        assert_eq!(
            ws.judge("owningFeatureMembership = null", package),
            Some(true)
        );
        // and the root namespace is owned by nothing
        let root = ws.root();
        assert_eq!(ws.judge("owningMembership = null", root), Some(true));
        assert_eq!(ws.judge("owner = null", root), Some(true));

        // The visibility is the member's own and `public` where the
        // source wrote none, and a member with no name gives the
        // membership none either.
        let (mut ws, hub) = about(
            "part def W;\npart def Hub {\n\tprotected part guard : W;\n\
             \tpart plain : W;\n\tpart : W;\n}\n",
            "Hub",
        );
        let at = |n: usize, what: &str| format!("ownedMembership->at({n}).{what}");
        assert_eq!(
            ws.judge(&at(1, "visibility = VisibilityKind::protected"), hub),
            Some(true)
        );
        assert_eq!(
            ws.judge(&at(2, "visibility = VisibilityKind::public"), hub),
            Some(true)
        );
        assert_eq!(ws.judge(&at(3, "memberName = null"), hub), Some(true));

        // An alias is a membership the model does build, and it answers
        // the same way. Writing nothing means `public` of a member and
        // `private` of an import: what a namespace declares is visible
        // from outside it, and what it brings in is not passed on.
        let (mut ws, alias) = about("package P;\nalias Q for P;\n", "Q");
        assert_eq!(
            ws.judge("visibility = VisibilityKind::public", alias),
            Some(true)
        );
        let (mut ws, brought) = about(
            "package P {\n\tpart def X;\n}\npackage R {\n\
                                       \timport P::*;\n}\n",
            "R",
        );
        let import = ws
            .model()
            .owned(brought)
            .iter()
            .copied()
            .find(|&child| ws.model().kind(child).is_a(ElementKind::Import))
            .expect("the import is built");
        assert_eq!(
            ws.judge("visibility = VisibilityKind::private", import),
            Some(true)
        );
    }

    /// A model holds the redefining name -- a `Subclassification` says
    /// `superclassifier`, not `general` -- and a constraint may be
    /// written of the property it redefines. They are the same thing
    /// under two names, and half the constraints about specialization
    /// ask under the older one.
    #[test]
    fn a_property_that_redefines_another_answers_under_both_names() {
        let (mut ws, _) = about("part def A;\npart def B :> A;\n", "B");
        let model = ws.model();
        let subclassification = model
            .ids()
            .find(|&id| model.kind(id) == ElementKind::Subclassification)
            .expect("the specialization is reified");
        // the name the model holds, and the one it redefines
        assert_eq!(
            ws.judge("superclassifier.declaredName = 'A'", subclassification),
            Some(true)
        );
        assert_eq!(
            ws.judge("general.declaredName = 'A'", subclassification),
            Some(true)
        );
        assert_eq!(
            ws.judge("specific.declaredName = 'B'", subclassification),
            Some(true)
        );
        // Nothing implied this one: the source wrote it, and name
        // resolution marks every specialization it implies, so an
        // unmarked one is not implied rather than unknown.
        assert_eq!(ws.judge("isImplied", subclassification), Some(false));
        // A name the metamodel declares nowhere is not a property this
        // model fails to build, and saying so puts the fault where it
        // belongs -- `connectorEnds` is the specification's own OCL
        // asking for something that is not there.
        assert_eq!(
            ws.judge("connectorEnds->isEmpty()", subclassification),
            None
        );
    }

    /// `validateSubsettingFeaturingTypes`, as the pilot implementation runs
    /// it: a subsetted feature with a featuring type is one the subsetting
    /// feature, or what features it, can reach. `A::b::c` names the `c` of
    /// every `b`, featured by `b`, which no `D` is; `b.c` is the chain a
    /// `D` reaches through its own `b`.
    #[test]
    fn a_subsetted_feature_is_one_the_subsetting_feature_can_reach() {
        let mut ws = Workspace::new();
        ws.load_dir(std::path::Path::new("../sysml-stdlib/library"))
            .expect("the library is part of the workspace");
        let file = ws.add_file(
            "test.sysml",
            "package P {\n\
             \tpart def A { part b { part c; } }\n\
             \tpart def D :> A { part e :> A::b::c; }\n\
             \tpart def F :> A { part e :> b.c; }\n\
             \tpart def G { part e :> A::b; }\n\
             }\n",
        );
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);
        let reported: Vec<String> = checked
            .violations
            .iter()
            .filter(|it| it.rule == "validateSubsettingFeaturingTypes")
            .filter_map(|it| ws.model().get(it.element, "subsettingFeature")?.as_id())
            .map(|feature| ws.qualified_name_of(feature))
            .collect();
        // `G` is no `A`, so its `e` cannot reach the `b` of one either
        assert_eq!(reported, ["P::D::e", "P::G::e"], "{checked:?}");
        assert!(checked.held.contains(&"validateSubsettingFeaturingTypes"));
    }

    /// What the standard implies is not asked whether it may be: the pilot
    /// checks the subsettings a model writes, and a transition's accepted
    /// payload subsets the trigger's without anything writing it.
    #[test]
    fn an_implied_subsetting_is_not_asked_whether_it_reaches() {
        let mut ws = Workspace::new();
        let file = ws.add_file(
            "test.sysml",
            "attribute def S;\n\
             state def M { state a; state b; transition t first a accept s : S then b; }\n",
        );
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);
        assert!(
            checked
                .violations
                .iter()
                .all(|it| it.rule != "validateSubsettingFeaturingTypes"),
            "{checked:?}"
        );
    }

    /// What an expression comes to is read off whichever shape holds it:
    /// the membership naming what it refers to, and the expression it
    /// stands for, owned outright or by what it is handed.
    #[test]
    fn what_an_expression_comes_to_is_read_off_the_shape_it_has() {
        let mut ws = Workspace::new();
        let text = "package ScalarValues { attribute def Boolean; }\n\
                    package P { attribute yes : ScalarValues::Boolean; }\n";
        ws.add_file("test.sysml", text);
        ws.resolve_all();
        let boolean = ws.named_globally("ScalarValues::Boolean").unwrap();
        let yes = ws.named_globally("P::yes").unwrap();
        let model = &mut ws.model;
        let mut under = |owner: Option<ElementId>, kind: ElementKind| {
            let it = model.create(kind);
            if let Some(owner) = owner {
                model.add_owned(owner, it);
            }
            it
        };
        let wraps = under(None, ElementKind::Expression);
        let literal = under(Some(wraps), ElementKind::LiteralBoolean);
        let refers = under(None, ElementKind::FeatureReferenceExpression);
        let member = under(Some(refers), ElementKind::Membership);
        let asks = under(None, ElementKind::OperatorExpression);
        let handed = under(Some(asks), ElementKind::Feature);
        let held = under(Some(handed), ElementKind::LiteralBoolean);
        model.set(member, "memberElement", Value::Ref(yes));
        let present = HashSet::new();
        let mut scope = Scope {
            ws: &mut ws,
            bound: HashMap::new(),
            self_: Val::Elem(wraps),
            implicit: None,
            depth: 0,
            present: &present,
        };
        assert_eq!(scope.operands(wraps), [literal]);
        assert_eq!(scope.operands(asks), [held]);
        assert_eq!(scope.result_specializes(wraps, boolean), Some(true));
        assert_eq!(scope.result_specializes(refers, boolean), Some(true));
    }

    /// A derivation that leads to itself is given up on.
    #[test]
    fn what_is_derived_too_deep_is_not_said() {
        let mut ws = Workspace::new();
        ws.add_file("test.sysml", "part def A { part x; }\n");
        ws.resolve_all();
        let x = ws
            .named_elements()
            .find(|(_, name)| *name == "x")
            .map(|(id, _)| id)
            .unwrap();
        let mut scope = Scope {
            ws: &mut ws,
            bound: HashMap::new(),
            self_: Val::Elem(x),
            implicit: None,
            depth: DEPTH,
            present: &HashSet::new(),
        };
        assert!(matches!(scope.may_time_vary(x), Val::Unknown(_)));
    }

    /// A flow end written `from x.pub` reference-subsets `x`, which only the
    /// relationship it owns says, and a chain is one of the values of the
    /// feature it ends in: both are what a feature specializes.
    #[test]
    fn what_resolution_reified_is_specialized_too() {
        let mut ws = Workspace::new();
        ws.load_dir(std::path::Path::new("../sysml-stdlib/library"))
            .expect("the library is part of the workspace");
        let file = ws.add_file(
            "test.sysml",
            "package T {\n\
             \titem def Pub;\n\
             \tport def P { out item pub : Pub; }\n\
             \tpart def D { port m : P; }\n\
             \tpart ctx {\n\
             \t\tpart d : D; part e : D;\n\
             \t\tinterface i connect (x ::> d.m, y ::> e.m) {\n\
             \t\t\tflow of Pub from x.pub to y.pub;\n\
             \t\t\tflow of Pub from d.m.pub to e.m.pub;\n\
             \t\t}\n\
             \t}\n\
             }\n",
        );
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);
        assert!(
            checked
                .violations
                .iter()
                .all(|it| it.rule != "validateSubsettingFeaturingTypes"),
            "{checked:?}"
        );
        let held = checked.held.contains(&"validateSubsettingFeaturingTypes");
        assert!(held, "{:?}", checked.partly);
    }

    fn at(ws: &Workspace, qualified: &str) -> ElementId {
        ws.model()
            .ids()
            .find(|&id| ws.qualified_name_of(id) == qualified)
            .unwrap_or_else(|| panic!("{qualified} is declared"))
    }

    /// `checkUsageVariationDefinitionSpecialization` and
    /// `checkUsageVariationUsageSpecialization`: an enumerated value is one
    /// of its enumeration, and a variant of a variation usage subsets it.
    #[test]
    fn a_variant_specializes_its_variation() {
        let (mut ws, red) = about(
            "package E {\n\
             \tattribute def Color;\n\
             \tenum def ColorKind :> Color { enum red; }\n\
             \tpart def P;\n\
             \tvariation part v : P { variant part w; }\n\
             }\n",
            "red",
        );
        let kind = at(&ws, "E::ColorKind");
        assert!(ws.supertypes(red).contains(&kind));
        let (w, v) = (at(&ws, "E::v::w"), at(&ws, "E::v"));
        assert!(ws.supertypes(w).contains(&v));
    }

    /// `checkConstraintUsageRequirementConstraintSpecialization`: what a
    /// requirement requires is one of its `constraints`, what it assumes one
    /// of its `assumptions`.
    #[test]
    fn a_required_constraint_is_one_of_the_requirements_constraints() {
        let (mut ws, _) = about(
            "package Requirements {\n\
             \trequirement def RequirementCheck { constraint assumptions; constraint constraints; }\n\
             }\n\
             package R {\n\
             \tconstraint c;\n\
             \trequirement def Q { require c; assume constraint a; }\n\
             }\n",
            "Q",
        );
        let constraints = at(&ws, "Requirements::RequirementCheck::constraints");
        let assumptions = at(&ws, "Requirements::RequirementCheck::assumptions");
        let required = at(&ws, "R::Q::c");
        let assumed = at(&ws, "R::Q::a");
        assert!(ws.supertypes(required).contains(&constraints));
        assert!(ws.supertypes(assumed).contains(&assumptions));
    }

    /// The source of `then` after a flow is the step before the flow, as the
    /// pilot implementation's `getPreviousFeature` passes over a connector.
    #[test]
    fn a_then_after_a_flow_runs_from_the_step_before_it() {
        let mut ws = Workspace::new();
        ws.add_file(
            "test.sysml",
            "package A {\n\
             \titem def Image;\n\
             \taction def Shoot { in image : Image; }\n\
             \taction def Focus { out image : Image; }\n\
             \taction def T {\n\
             \t\taction focus : Focus { out item image; }\n\
             \t\tflow from focus.image to shoot.image;\n\
             \t\tthen action shoot : Shoot { in item; }\n\
             \t}\n\
             }\n",
        );
        ws.resolve_all();
        let focus = at(&ws, "A::T::focus");
        let model = ws.model();
        let succession = model
            .owned(at(&ws, "A::T"))
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::SuccessionAsUsage)
            .expect("`then` writes a succession");
        assert_eq!(
            model.maybe(succession, "relatedFeature"),
            Some(&Value::RefList(vec![focus, at(&ws, "A::T::shoot")]))
        );
    }

    /// `satisfy A::spec by v` has no naming feature, so it answers to no name,
    /// and a recursive import of what holds it brings in no second `spec`.
    #[test]
    fn a_satisfy_answers_to_no_name() {
        let mut ws = Workspace::new();
        ws.add_file(
            "test.sysml",
            "package A { requirement spec; }\n\
             package B { part v { satisfy A::spec by v; } }\n\
             package C { public import A::*; public import B::**; }\n",
        );
        ws.resolve_all();
        let c = at(&ws, "C");
        let found = ws.resolve_from(c, &["C".to_string(), "spec".to_string()]);
        assert_eq!(found, Some(at(&ws, "A::spec")));
    }

    /// What a declared end refers to is named where its connector is: the
    /// `thisOcc` beside the connector, not the one the end's type has.
    #[test]
    fn an_end_refers_to_what_is_named_beside_its_connector() {
        let mut ws = Workspace::new();
        ws.add_file(
            "test.kerml",
            "package O {\n\
             \tclassifier Occ { feature thisOcc; feature thatOcc; }\n\
             \tassoc H { end feature shorter : Occ; end feature longer : Occ; }\n\
             \tclassifier T {\n\
             \t\tfeature thisOcc; feature thatOcc;\n\
             \t\tconnector : H from shorter references thisOcc to longer references thatOcc;\n\
             \t}\n\
             }\n",
        );
        ws.resolve_all();
        let model = ws.model();
        let referenced: Vec<String> = model
            .ids()
            .filter(|&it| model.kind(it) == ElementKind::ReferenceSubsetting)
            .filter_map(|it| model.maybe(it, "referencedFeature").and_then(Value::as_id))
            .map(|it| ws.qualified_name_of(it))
            .collect();
        assert_eq!(referenced, ["O::T::thisOcc", "O::T::thatOcc"]);
    }

    /// A control node written at the top of a file is wrong in two ways
    /// the specification names: a control node is composite, and what
    /// owns one is an action. Both are asked of every element, and both
    /// are reported against the node itself.
    #[test]
    fn a_constraint_the_model_breaks_is_reported_against_the_element() {
        let mut ws = Workspace::new();
        let file = ws.add_file("test.sysml", "action a;\njoin j;\n");
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);

        let broken: Vec<&str> = checked.violations.iter().map(|it| it.rule).collect();
        assert_eq!(
            broken,
            [
                "validateControlNodeOwningType",
                "validateControlNodeIsComposite"
            ],
            "{checked:?}"
        );
        assert!(
            checked
                .violations
                .iter()
                .all(|violation| { ws.qualified_name_of(violation.element) == "j" }),
            "{checked:?}"
        );
        assert!(
            checked.violations[1].says.contains("composite"),
            "{checked:?}"
        );
        // and each is counted as one that was asked, since a rule that
        // answers of one element and not another still ran
        assert!(
            broken.iter().all(|rule| checked.held.contains(rule)),
            "{checked:?}"
        );
    }

    /// What [`MISREAD`] mends is written in the specification exactly
    /// where it says, once, and the rule reads either way -- otherwise the
    /// mending is a replacement of nothing, and the rule is the one that
    /// reported every variation.
    #[test]
    fn what_is_misread_is_where_the_specification_writes_it() {
        for (name, written, meant) in MISREAD {
            let rule = sysml_model::RULES
                .iter()
                .find(|it| it.name == name)
                .unwrap_or_else(|| panic!("`{name}` is one of the specification's rules"));
            assert_eq!(rule.ocl.matches(written).count(), 1, "`{name}`");
            let mended = closed(name, rule.ocl);
            assert!(
                mended.contains(meant) && !mended.contains(written),
                "`{name}`"
            );
            assert!(crate::ocl::parse(&mended).is_ok(), "`{name}`");
        }
    }

    /// Every constraint is asked of every element of its metaclass, and
    /// what cannot be asked is named rather than passed over.
    #[test]
    fn a_check_says_what_it_could_not_evaluate_and_why() {
        let mut ws = Workspace::new();
        let file = ws.add_file("test.sysml", "part def Car { part w : Car; }\n");
        ws.resolve_all();
        let checked = ws.check_rules(&[file]);

        assert!(checked.violations.is_empty(), "{checked:?}");
        // the ones the specification's own text defeats are among them,
        // carrying what they are rather than a model's answer
        let named: Vec<&str> = checked.unevaluated.iter().map(|(name, _)| *name).collect();
        assert!(
            named.contains(&"validateMergeNodeIncomingSuccessions"),
            "{named:?}"
        );
        // and every reason says what could not be answered
        assert!(checked.unevaluated.iter().all(|(_, why)| !why.is_empty()));
    }
}
