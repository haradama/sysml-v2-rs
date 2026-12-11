//! Models that are wrong, and the constraints that say so.
//!
//! The official corpus is the ground truth for the other direction: every
//! file the OMG publishes is well-formed, so a constraint that fires on
//! one is this checker being wrong. That proves the checker does not cry
//! wolf; it proves nothing about whether it barks -- a constraint that can
//! never fire passes the corpus perfectly.
//!
//! So each model below is meant to be rejected, and the test is which
//! constraints notice. Every one was checked against the specification
//! first: `verify` belongs inside an `objective`, as
//! `VerificationTest.sysml` writes it, and an `enum def` is a variation,
//! so what it owns must be variants.
//!
//! Breaking the corpus, next door, reaches far more of them than writing
//! models by hand -- but not all. A constraint the corpus asks of three
//! elements has nothing much to break, so some models here are aimed at
//! exactly those constraints.
//!
//! Another comes of asking why an aimed model did not work.
//! `validateSubjectMembershipOwningType` is answered of few subjects
//! and could not be false of any if misread: it asks whether the owning type
//! is one of four and writes the second as a metaclass that does not
//! exist. Read as the constraint's own words say, a subject under an
//! action definition is reported.
//!
//! Skipped when the submodule is not checked out: without the library the
//! constraints report what is missing rather than what is wrong.

use std::collections::BTreeSet;

use sysml_corpus::{library, vendor};
use sysml_semantics::Workspace;

/// One wrong model, and every constraint that is expected to fire on it.
/// The set is exact in both directions: a rule that stops noticing fails
/// here, and so does one that starts complaining about something else.
const REJECTED: &[(&str, &str, &[&str])] = &[
    // a variation specializes no variation: an enumeration is one, so
    // one enumeration cannot extend another
    (
        "an enumeration extending an enumeration",
        "package P {\n\tenum def E { enum a; }\n\tenum def F :> E { enum b; }\n}\n",
        &["validateDefinitionVariationSpecialization"],
    ),
    (
        "a variation usage typed by a variation",
        "package P {\n\tvariation part def V { variant part a; }\n\tvariation part w : V { variant part b; }\n}\n",
        &["validateUsageVariationSpecialization"],
    ),
    (
        "a variation of something that is not one",
        "package P {\n\tpart def V;\n\tvariation part def W :> V { variant part b; }\n}\n",
        &[],
    ),
    // `validateNamespaceDistinguishibility`: two members of one
    // namespace answer to one name, and nothing can tell which is meant
    (
        "two definitions of one name",
        "package P {\n\tpart def A;\n\tpart def A;\n}\n",
        &["validateNamespaceDistinguishibility"],
    ),
    (
        "two features of one name",
        "package P {\n\tpart def A {\n\t\tpart x;\n\t\tpart x;\n\t}\n}\n",
        &["validateNamespaceDistinguishibility"],
    ),
    (
        "an alias that takes a name already taken",
        "package P {\n\tpart def A;\n\tpart def B;\n\talias A for B;\n}\n",
        &["validateNamespaceDistinguishibility"],
    ),
    (
        "a short name that is another member's",
        "package P {\n\tpart def <s> A;\n\tpart def <s> B;\n}\n",
        &["validateNamespaceDistinguishibility"],
    ),
    // ... and where the metaclasses do not conform, the name is shared
    // and both are told apart: `isDistinguishableFrom`
    (
        "a definition and a usage may share a name",
        "package P {\n\tpart def A;\n\tpart A : A;\n}\n",
        &[],
    ),
    (
        "a member whose short name is its own name is one member",
        "package P {\n\tpart def <A> A;\n}\n",
        &[],
    ),
    // A type's memberships are its inherited ones too (KerML 7.3.2.2), so
    // a member of the name of an inherited one that does not redefine it
    // is a second `x`, and so are two unrelated `x`s from two supertypes
    (
        "an owned member of the name of an inherited one",
        "package P {\n\tpart def A { part x; }\n\tpart def B :> A { part x; }\n}\n",
        &["validateNamespaceDistinguishibility"],
    ),
    (
        "two inherited members of one name",
        "package P {\n\tpart def A { part x; }\n\tpart def E { part x; }\n\tpart def F :> A, E;\n}\n",
        &["validateNamespaceDistinguishibility"],
    ),
    // ... and not where one stands in the place of the other: redefined
    // by name, by position as a parameter, or inherited beside what it
    // redefines by another path, or where the metaclasses do not conform
    (
        "a redefinition, a parameter by position, a diamond",
        "package P {\n\tpart def A { part x; attribute q; }\n\
         \tpart def C :> A { attribute x; }\n\
         \tpart def D :> A { part x :>> x; }\n\
         \tpart def G :> A, D;\n\
         \taction def S { in a; in b; }\n\
         \taction def T :> S { in b; in a; }\n}\n",
        &[],
    ),
    // A transition's effect redefines `TransitionAction::effect` however it
    // is written (SysML 8.4.14.3), so what reaches the transition through a
    // chain has one `effect` and not the library's beside the
    // transition's own. Built without the redefinition, the chain in `C`
    // inherited both and was reported; the pilot implementation is silent.
    (
        "an effect that performs an action, reached through a chain",
        "package P {\n\titem def Ping;\n\
         \tcalc def fires { in step : Actions::TransitionAction [0..*]; return : ScalarValues::Boolean [1]; }\n\
         \tstate def LC {\n\t\taction notify;\n\t\tentry; then A;\n\t\tstate A;\n\t\tstate B;\n\
         \t\ttransition remind first A accept Ping do notify then B;\n\t}\n\
         \tstate def LD :> LC;\n\
         \tpart def L { exhibit state life : LC; }\n\
         \tconstraint def C { in l : L; fires(l.life.remind) }\n}\n",
        &[],
    ),
    (
        "an effect that sends, reached through a chain",
        "package P {\n\titem def Ping;\n\tport def Q;\n\
         \tcalc def fires { in step : Actions::TransitionAction [0..*]; return : ScalarValues::Boolean [1]; }\n\
         \tstate def LC {\n\t\tport q : Q;\n\t\tentry; then A;\n\t\tstate A;\n\t\tstate B;\n\
         \t\ttransition remind first A accept Ping do send new Ping() to q then B;\n\t}\n\
         \tstate def LD :> LC;\n\
         \tpart def L { exhibit state life : LC; }\n\
         \tconstraint def C { in l : L; fires(l.life.remind) }\n}\n",
        &[],
    ),
    (
        "an effect declared as an action of its own, reached through a chain",
        "package P {\n\titem def Ping;\n\
         \tcalc def fires { in step : Actions::TransitionAction [0..*]; return : ScalarValues::Boolean [1]; }\n\
         \tstate def LC {\n\t\taction notify;\n\t\tentry; then A;\n\t\tstate A;\n\t\tstate B;\n\
         \t\ttransition remind first A accept Ping do action other { } then B;\n\t}\n\
         \tstate def LD :> LC;\n\
         \tpart def L { exhibit state life : LC; }\n\
         \tconstraint def C { in l : L; fires(l.life.remind) }\n}\n",
        &[],
    ),
    (
        "an objective belongs to a case",
        "package P {\n\tpart def E {\n\t\tobjective o;\n\t}\n}\n",
        &["validateObjectiveMembershipOwningType"],
    ),
    (
        "and so does a subject",
        "package P {\n\tpart def E {\n\t\tsubject s;\n\t}\n}\n",
        &[
            "validateParameterMembershipOwningType",
            "validateSubjectMembershipOwningType",
        ],
    ),
    (
        "a requirement has one subject or none",
        "package P {\n\trequirement def R {\n\t\tsubject a;\n\t\tsubject b;\n\t}\n}\n",
        &["validateRequirementDefinitionOnlyOneSubject"],
    ),
    (
        "a calculation returns once",
        "package P {\n\tcalc def C {\n\t\treturn x;\n\t\treturn y;\n\t}\n}\n",
        &["validateFunctionResultParameterMembership"],
    ),
    (
        "a variant belongs to a variation",
        "package P {\n\tpart def Q;\n\tpart v : Q {\n\t\tvariant part w : Q;\n\t}\n}\n",
        &["validateVariantMembershipOwningNamespace"],
    ),
    (
        "an enumeration is a variation, so what it owns must be variants",
        "package P {\n\tenum def E {\n\t\tpart inside;\n\t}\n}\n",
        &["validateDefinitionVariationOwnedFeatureMembership"],
    ),
    (
        "an assumption belongs to a requirement",
        "package P {\n\tpart def E {\n\t\tassume constraint c;\n\t}\n}\n",
        &["validateRequirementConstraintMembershipOwningType"],
    ),
    (
        "and so does what it requires",
        "package P {\n\tpart def E {\n\t\trequire constraint c;\n\t}\n}\n",
        &["validateRequirementConstraintMembershipOwningType"],
    ),
    (
        "and the concern it frames",
        "package P {\n\tpart def E {\n\t\tframe concern c;\n\t}\n}\n",
        &["validateRequirementConstraintMembershipOwningType"],
    ),
    (
        "an actor belongs to a requirement or a case",
        "package P {\n\tpart def E {\n\t\tactor a;\n\t}\n}\n",
        &[
            "validateActorMembershipOwningType",
            "validateParameterMembershipOwningType",
        ],
    ),
    (
        "and so does a stakeholder",
        "package P {\n\tpart def E {\n\t\tstakeholder s;\n\t}\n}\n",
        &[
            "validateParameterMembershipOwningType",
            "validateStakeholderMembershipOwningType",
        ],
    ),
    (
        "only something that returns has a return parameter",
        "package P {\n\tpart def E {\n\t\treturn x;\n\t}\n}\n",
        &[
            "validateParameterMembershipOwningType",
            "validateReturnParameterMembershipOwningType",
        ],
    ),
    (
        "an expose belongs to a view",
        "package P {\n\tpart def Q;\n\texpose Q;\n}\n",
        &["validateExposeOwningNamespace"],
    ),
    (
        "a rendering belongs to a view",
        // `render` names a rendering the library declares; `asTree`, which
        // is not in the library, and goes unreported only for as long as
        // nothing looks the name up
        "package P {\n\tpart def Q;\n\tpart q : Q {\n\t\trender Views::asTreeDiagram;\n\t}\n}\n",
        &["validateViewRenderingMembershipOwningType"],
    ),
    (
        "a subject belongs to a requirement or a case, and this is an action",
        "package P {\n\tpart def Q;\n\taction def A {\n\t\tsubject s : Q;\n\t}\n}\n",
        &["validateSubjectMembershipOwningType"],
    ),
    // `render r : R` renders the `r` there is: `ViewRenderingUsage =
    // OwnedReferenceSubsetting FeatureSpecializationPart? ...`, and only
    // `render rendering r : R` declares one
    (
        "a view renders one way",
        "package P {\n\trendering def R;\n\tview def V {\n\t\trender rendering r1 : R;\n\t\trender rendering r2 : R;\n\t}\n}\n",
        &["validateViewDefinitionOnlyOneViewRendering"],
    ),
    (
        "and so does a use of one",
        "package P {\n\trendering def R;\n\tview def V;\n\tview v : V {\n\t\trender rendering r1 : R;\n\t\trender rendering r2 : R;\n\t}\n}\n",
        &["validateViewUsageOnlyOneViewRendering"],
    ),
    (
        "a decision is reached one way",
        "package P {\n\taction def A {\n\t\taction a;\n\t\taction b;\n\t\tdecide d;\n\t\taction c;\n\
         \t\tfirst a then d;\n\t\tfirst b then d;\n\t\tfirst d then c;\n\t}\n}\n",
        &["validateDecisionNodeIncomingSuccessions"],
    ),
    (
        "an expose is protected, whatever it says",
        "package P {\n\tpart def Q;\n\tview def V;\n\tview v : V {\n\t\tpublic expose Q;\n\t}\n}\n",
        &["validateExposeVisibility"],
    ),
    (
        "what an `at` waits for is a time, not a part",
        "package P {\n\tpart def Q;\n\tpart q : Q;\n\taction def A {\n\t\taccept at q;\n\t}\n}\n",
        &["validateTriggerInvocationExpressionAtArgument"],
    ),
    (
        "and what a `when` watches is a change",
        "package P {\n\tpart def Q;\n\tpart q : Q;\n\taction def A {\n\t\taccept when q;\n\t}\n}\n",
        &["validateTriggerInvocationExpressionWhenArgument"],
    ),
    // A model of SysML alone writes no `chains`, and a rule that reads
    // a `featureTarget` is asked of it all the same: which kinds this
    // toolchain builds is a question of the whole model, and not of
    // the files a check happens to be asked about.
    (
        "what is performed is an action, and this is a part",
        "package P {\n\tpart pp;\n\tpart def Perf {\n\t\tperform pp;\n\t}\n}\n",
        &["validatePerformActionUsageReference"],
    ),
    (
        "and what is exhibited is a state",
        "package P {\n\taction aa;\n\tpart def Exh {\n\t\texhibit aa;\n\t}\n}\n",
        &["validateExhibitStateUsageReference"],
    ),
    // `validateSatisfyRequirementUsageReference`: "if a
    // SatisfyRequirementUsage has an ownedReferenceSubsetting, then the
    // featureTarget of its referencedFeature must be a RequirementUsage".
    // A satisfaction is an asserted constraint too, and what that
    // asserts must be a constraint.
    (
        "what is satisfied is a requirement, and this is an attribute",
        "package P {\n\tpart host {\n\t\tattribute a;\n\t\tsatisfy a;\n\t}\n}\n",
        &[
            "validateAssertConstraintUsageReference",
            "validateSatisfyRequirementUsageReference",
        ],
    ),
    (
        "and a requirement satisfied by the part it is written in",
        "package P {\n\trequirement r;\n\tpart host {\n\t\tsatisfy r by host;\n\t}\n}\n",
        &[],
    ),
    // `validateStateDefinitionStateSubactionKind` and its usage twin:
    // "a StateDefinition must not have more than one owned
    // StateSubactionMembership of each kind", and the kind is the keyword
    (
        "two entry actions in one state definition",
        "package P {\n\tstate def S {\n\t\tentry action e1;\n\t\tentry action e2;\n\t}\n}\n",
        &["validateStateDefinitionStateSubactionKind"],
    ),
    (
        "two do actions in one state",
        "package P {\n\tstate s {\n\t\tdo action d1;\n\t\tdo action d2;\n\t}\n}\n",
        &["validateStateUsageStateSubactionKind"],
    ),
    (
        "one of each is what a state has",
        "package P {\n\tstate s {\n\t\tentry action e;\n\t\tdo action d;\n\t\texit action x;\n\t}\n}\n",
        &[],
    ),
    // `validateStateDefinitionParallelSubactions`: "if a StateDefinition
    // is parallel, then its ownedActions (which includes its substates)
    // must not have any incomingTransitions or outgoingTransitions"
    (
        "a transition between the regions of a parallel state definition",
        "package P {\n\tstate def S parallel {\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a then b;\n\t}\n}\n",
        &["validateStateDefinitionParallelSubactions"],
    ),
    (
        "and of a parallel state",
        "package P {\n\tstate s parallel {\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a then b;\n\t}\n}\n",
        &["validateStateUsageParallelSubactions"],
    ),
    (
        "the same transition where the states take turns",
        "package P {\n\tstate def S {\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a then b;\n\t}\n}\n",
        &[],
    ),
    // `validateTransitionUsageTriggerActions`: "if the source of a
    // TransitionUsage is not a StateUsage, then the TransitionUsage must
    // not have any triggerActions"
    (
        "a trigger on a transition that leaves an action",
        "package P {\n\titem def Sig;\n\taction def A {\n\t\taction a1;\n\t\taction a2;\n\
         \t\ttransition t first a1 accept Sig then a2;\n\t}\n}\n",
        &["validateTransitionUsageTriggerActions"],
    ),
    // `validateFlowDefinitionFlowEnds`: "a FlowDefinition may not have
    // more than two flowEnds", which are its association ends
    (
        "a flow definition with three ends",
        "package P {\n\tpart def Q;\n\tflow def F {\n\t\tend a : Q;\n\t\tend b : Q;\n\t\tend c : Q;\n\t}\n}\n",
        &["validateFlowDefinitionFlowEnds"],
    ),
    (
        "and with the two a flow has",
        "package P {\n\tpart def Q;\n\tflow def F {\n\t\tend a : Q;\n\t\tend b : Q;\n\t}\n}\n",
        &[],
    ),
    // `validateFeatureValueOverriding`: "all Features directly or
    // indirectly redefined by the featureWithValue of a FeatureValue
    // must have only default FeatureValues"
    (
        "a value given to a feature whose value is already bound",
        "package P {\n\tpart def Q {\n\t\tattribute n = 1;\n\t}\n\
         \tpart def R :> Q {\n\t\tattribute :>> n = 2;\n\t}\n}\n",
        &["validateFeatureValueOverriding"],
    ),
    (
        "and to one whose value was a default",
        "package P {\n\tpart def Q {\n\t\tattribute n default 1;\n\t}\n\
         \tpart def R :> Q {\n\t\tattribute :>> n = 2;\n\t}\n}\n",
        &[],
    ),
    // `validateClassSpecialization`: "a Class must not specialize a
    // DataType", which the OCL beside it lets through
    (
        "a part definition that specializes an attribute definition",
        "package P {\n\tattribute def D;\n\tpart def Q :> D;\n}\n",
        &["validateClassSpecialization"],
    ),
    // `validateMetadataFeatureBody`: "each ownedFeature of a
    // MetadataFeature must have no declared name, redefine a single
    // Feature ..."
    (
        "a feature of its own in the body of an annotation",
        "package P {\n\tmetadata def M {\n\t\tattribute tag default 0;\n\t}\n\
         \tpart q {\n\t\t@M {\n\t\t\tattribute extra = 2;\n\t\t}\n\t}\n}\n",
        &["validateMetadataFeatureBody"],
    ),
    (
        "and one that sets what the definition declares",
        "package P {\n\tmetadata def M {\n\t\tattribute tag default 0;\n\t}\n\
         \tpart q {\n\t\t@M {\n\t\t\t:>> tag = 2;\n\t\t}\n\t}\n}\n",
        &[],
    ),
    // "The subject of a case definition or usage is modeled as its first
    // parameter" (SysML 7.22.2), and a parameter redefines the one at its
    // position in what its owner specializes: an actor declared first
    // takes the place of `Case::subj`, which leaves the case with no
    // subject, so `input->first() = subjectParameter` is false. The pilot
    // implementation says the same, "Subject must be first parameter.",
    // and the corpus writes `subject;` before an actor wherever it has
    // nothing more to say of the subject.
    (
        "an actor where the subject goes",
        "package P {\n\tpart def Q;\n\tuse case def U {\n\t\tactor a : Q;\n\t}\n}\n",
        &["validateCaseDefinitionSubjectParameterPosition"],
    ),
    (
        "and the same actor after its subject",
        "package P {\n\tpart def Q;\n\tuse case def U {\n\t\tsubject;\n\t\tactor a : Q;\n\t}\n\
         \tuse case u : U {\n\t\tsubject;\n\t\tactor b : Q;\n\t}\n\
         \trequirement def R {\n\t\tsubject s : Q;\n\t\tstakeholder h : Q;\n\t}\n\
         \trequirement r : R;\n}\n",
        &[],
    ),
    (
        "a verification verifies inside its objective, not beside it",
        "package P {\n\trequirement def R;\n\tverification def V {\n\t\tverify requirement R;\n\t}\n}\n",
        &[
            "validateRequirementConstraintMembershipOwningType",
            "validateRequirementVerificationMembershipOwningType",
        ],
    ),
    // `crossFeature.type->asSet() = type->asSet()`: what an end is
    // reached across has the end's types. A `B` reached across where the
    // end is an `A` is not that; the same two types listed the other way
    // round are, because a set keeps no order -- compared as lists, the
    // second was reported as well.
    (
        "an end reached across a feature of another type",
        "package P {\n\tpart def A;\n\tpart def B;\n\tconnection def S {\n\
         \t\tend part ea : A crosses eb.fb;\n\t\tend part eb : B { part fb : B; }\n\t}\n}\n",
        &["validateFeatureCrossFeatureType"],
    ),
    (
        "and one reached across its own types in another order",
        "package P {\n\tpart def A;\n\tpart def B;\n\tpart def R {\n\
         \t\tend part ea : A, B crosses eb.fa;\n\t\tend part eb : B { part fa : B, A; }\n\t}\n}\n",
        &[],
    ),
    // `validateFeatureEndMultiplicity`: "if a Feature has isEnd = true,
    // then it must have multiplicity 1..1". The `[2]` after an end's
    // type is the end's own count; one written before the keyword is
    // how many at this end go with one at the other, and is no business
    // of the rule's. Asked only of an end that says how many it is: the
    // ends of the published examples' three-ended connections inherit a
    // count that is not one, and the reference implementation warns.
    (
        "an end that is two things",
        "package P {\n\tpart def A;\n\tconnection def C {\n\
         \t\tend part a : A [2];\n\t\tend part b : A;\n\t}\n}\n",
        &["validateFeatureEndMultiplicity"],
    ),
    (
        "an end that is one thing, and ends counted across",
        "package P {\n\tpart def A;\n\tconnection def D {\n\
         \t\tend part a : A [1];\n\t\tend [0..*] part b : A;\n\t}\n\
         \tpart x : A;\n\tpart y : A;\n\
         \tconnection c : D connect [2] x to [0..1] y;\n}\n",
        &[],
    ),
    // `validateTransitionFeatureMembershipGuardExpression`: "its
    // transitionFeature must be a kind of Expression whose result is a
    // Boolean value". The OCL binds the guard to `oclIsKindOf`, a truth
    // value, and could say nothing of it; read as the words say, a
    // number is no guard and neither is a feature typed by one.
    (
        "a guard that is a number",
        "package P {\n\tstate def S {\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a if 1 then b;\n\t}\n}\n",
        &["validateTransitionFeatureMembershipGuardExpression"],
    ),
    (
        "a guard that names a number",
        "package P {\n\tstate def S {\n\t\tattribute x : ScalarValues::Integer;\n\
         \t\tstate a;\n\t\tstate b;\n\t\ttransition first a if x then b;\n\
         \t\ttransition first b if x + 1 then a;\n\t}\n}\n",
        &["validateTransitionFeatureMembershipGuardExpression"],
    ),
    (
        "guards that are truth values",
        "package P {\n\tattribute def Sig;\n\tstate def S {\n\
         \t\tattribute x : ScalarValues::Integer;\n\
         \t\tattribute ok : ScalarValues::Boolean;\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a if x == 1 then b;\n\
         \t\ttransition first a accept Sig if ok then b;\n\
         \t\ttransition first a if ok and x > 2 then b;\n\
         \t\ttransition first a if not ok then b;\n\
         \t\ttransition first b if true then a;\n\t}\n}\n",
        &[],
    ),
    // A guard written with a dot is what the dot arrives at: `q.n` is a
    // `FeatureChainExpression`, and its result specializes its target.
    (
        "a guard that chains to a number",
        "package P {\n\tpart def Q {\n\t\tattribute n : ScalarValues::Integer;\n\
         \t\tattribute ok : ScalarValues::Boolean;\n\t}\n\tstate def S {\n\
         \t\tref part q : Q;\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a if q.n then b;\n\t}\n}\n",
        &["validateTransitionFeatureMembershipGuardExpression"],
    ),
    (
        "a guard that chains to a truth value",
        "package P {\n\tpart def Q {\n\t\tattribute n : ScalarValues::Integer;\n\
         \t\tattribute ok : ScalarValues::Boolean;\n\t}\n\tstate def S {\n\
         \t\tref part q : Q;\n\t\tstate a;\n\t\tstate b;\n\
         \t\ttransition first a if q.ok then b;\n\
         \t\ttransition first b if q.ok and q.n > 2 then a;\n\t}\n}\n",
        &[],
    ),
    // `validateElementFilterMembershipConditionIsBoolean` is the same
    // question of a filter. `@M | @N` is two truth values under an
    // operator whose library function returns a `DataValue`, and is one
    // all the same.
    (
        "a filter that is a number",
        "package P {\n\tmetadata def M;\n\tpackage Q {\n\
         \t\tprivate import P::*;\n\t\tfilter 1;\n\t}\n}\n",
        &["validateElementFilterMembershipConditionIsBoolean"],
    ),
    (
        "filters that are truth values",
        "package P {\n\tmetadata def M;\n\tmetadata def N;\n\
         \tpackage Q {\n\t\tprivate import P::*;\n\t\tfilter @M | @N;\n\t}\n\
         \tpackage R {\n\t\tprivate import P::*;\n\t\tfilter not (@M) and @N;\n\t}\n}\n",
        &[],
    ),
    // what a usage is typed by is of the kind the abstract syntax narrows
    // its types to; the reference implementation refuses each of these
    // ("An occurrence, item or part must be typed by occurrence
    // definitions", "A port must be typed by port definitions", ...).
    // A name resolves to the member of the namespace it is written in
    // before an outer one (KerML 8.2.3.5.4): `'thing'` below is the
    // attribute, not the part definition, and the part is typed by it.
    (
        "a part typed by an attribute that the name reaches first",
        "package P {\n\tattribute def ThingId;\n\tpart def 'thing';\n\tpart def Holder {\n\
         \t\tattribute thing : ThingId;\n\t\tref part station : 'thing';\n\t}\n}\n",
        &["OccurrenceUsage::occurrenceDefinition"],
    ),
    (
        "a part typed by an attribute definition",
        "package P {\n\tattribute def N;\n\tpart def Q {\n\t\tpart p : N;\n\t}\n}\n",
        &["OccurrenceUsage::occurrenceDefinition"],
    ),
    (
        "an attribute typed by a part definition",
        "package P {\n\tpart def R;\n\tpart def Q {\n\t\tattribute r : R;\n\t}\n}\n",
        &["AttributeUsage::attributeDefinition", "validateAttributeUsageFeatures"],
    ),
    (
        "a port typed by a part definition",
        "package P {\n\tpart def R;\n\tpart def Q {\n\t\tport p : R;\n\t}\n}\n",
        &["PortUsage::portDefinition"],
    ),
    (
        "an action typed by a part definition",
        "package P {\n\tpart def R;\n\tpart def Q {\n\t\taction a : R;\n\t}\n}\n",
        &["ActionUsage::actionDefinition"],
    ),
    (
        "a calculation typed by a part definition",
        "package P {\n\tpart def R;\n\tpart def Q {\n\t\tcalc c : R;\n\t}\n}\n",
        &["CalculationUsage::calculationDefinition"],
    ),
    (
        "a reference typed by a feature",
        "package P {\n\tattribute def N;\n\tpart def Q {\n\t\tattribute n : N;\n\t\tref r : n;\n\t}\n}\n",
        &["Usage::definition"],
    ),
    (
        "a constraint with a result expression beside the one it inherits",
        "package P {\n\tconstraint def C { in x; x == 1 }\n\tconstraint c : C { x == 2 }\n\tcalc def F { 1 }\n\tcalc def G :> F { 2 }\n}\n",
        &["validateExpressionResultExpressionMembership", "validateFunctionResultExpressionMembership"],
    ),
    (
        "a feature redefining one of the type that has it",
        "package P {\n\tpart def A { part x; part y :>> A::x; }\n}\n",
        &["validateRedefinitionFeaturingTypes"],
    ),
    (
        "a feature redefining one of a type its own specializes",
        "package P {\n\tpart def A { part x; }\n\tpart def B :> A { part y :>> x; }\n}\n",
        &[],
    ),
    (
        "a wait for no duration",
        "package P {\n\taction def A { accept after true; }\n}\n",
        &["validateTriggerInvocationExpressionAfterArgument"],
    ),
    (
        "a wait for a duration",
        "package P {\n\tprivate import SI::*;\n\taction def A { accept after 10 [s]; }\n}\n",
        &[],
    ),
    (
        "a filter by a function of the model's own",
        "package P {\n\tcalc def F { return : ScalarValues::Boolean; }\n\tfilter F();\n}\n",
        &["validateElementFilterMembershipConditionIsModelLevelEvaluable"],
    ),
    (
        "a construction that gives one feature two values",
        "package P {\n\tattribute def S { attribute a; attribute b; }\n\tattribute s = new S(a = 1, a = 2);\n\tattribute t = new S(a = 1, b = 2);\n}\n",
        &["validateConstructorExpressionNoDuplicateFeatureRedefinition"],
    ),
    (
        "an end crossing a chain of three",
        "package P {\n\tpart def D;\n\tpart def C { part q : D { part r : D; } }\n\tconnection def A { end x : D crosses y.q.r; end y : C; }\n}\n",
        &["validateCrossSubsettingCrossedFeature"],
    ),
    (
        "a calculation typed by two",
        "package P {\n\tcalc def A;\n\tcalc def B;\n\tpart x { calc c : A, B; }\n}\n",
        &["CalculationUsage::calculationDefinition"],
    ),
    (
        "a calculation typed by one and what it specializes",
        "package P {\n\tcalc def A;\n\tcalc def B :> A;\n\tpart x { calc c : A, B; calc d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a case typed by two",
        "package P {\n\tcase def A;\n\tcase def B;\n\tpart x { case c : A, B; }\n}\n",
        &["CaseUsage::caseDefinition"],
    ),
    (
        "a case typed by one and what it specializes",
        "package P {\n\tcase def A;\n\tcase def B :> A;\n\tpart x { case c : A, B; case d :> c : A; }\n}\n",
        &[],
    ),
    (
        "an analysis case typed by two",
        "package P {\n\tanalysis def A;\n\tanalysis def B;\n\tpart x { analysis c : A, B; }\n}\n",
        &["AnalysisCaseUsage::analysisCaseDefinition"],
    ),
    (
        "an analysis case typed by one and what it specializes",
        "package P {\n\tanalysis def A;\n\tanalysis def B :> A;\n\tpart x { analysis c : A, B; analysis d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a use case typed by two",
        "package P {\n\tuse case def A;\n\tuse case def B;\n\tpart x { use case c : A, B; }\n}\n",
        &["UseCaseUsage::useCaseDefinition"],
    ),
    (
        "a use case typed by one and what it specializes",
        "package P {\n\tuse case def A;\n\tuse case def B :> A;\n\tpart x { use case c : A, B; use case d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a verification case typed by two",
        "package P {\n\tverification def A;\n\tverification def B;\n\tpart x { verification c : A, B; }\n}\n",
        &["VerificationCaseUsage::verificationCaseDefinition"],
    ),
    (
        "a verification case typed by one and what it specializes",
        "package P {\n\tverification def A;\n\tverification def B :> A;\n\tpart x { verification c : A, B; verification d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a requirement typed by two",
        "package P {\n\trequirement def A;\n\trequirement def B;\n\tpart x { requirement c : A, B; }\n}\n",
        &["RequirementUsage::requirementDefinition"],
    ),
    (
        "a requirement typed by one and what it specializes",
        "package P {\n\trequirement def A;\n\trequirement def B :> A;\n\tpart x { requirement c : A, B; requirement d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a concern typed by two",
        "package P {\n\tconcern def A;\n\tconcern def B;\n\tpart x { concern c : A, B; }\n}\n",
        &["ConcernUsage::concernDefinition"],
    ),
    (
        "a concern typed by one and what it specializes",
        "package P {\n\tconcern def A;\n\tconcern def B :> A;\n\tpart x { concern c : A, B; concern d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a viewpoint typed by two",
        "package P {\n\tviewpoint def A;\n\tviewpoint def B;\n\tpart x { viewpoint c : A, B; }\n}\n",
        &["ViewpointUsage::viewpointDefinition"],
    ),
    (
        "a viewpoint typed by one and what it specializes",
        "package P {\n\tviewpoint def A;\n\tviewpoint def B :> A;\n\tpart x { viewpoint c : A, B; viewpoint d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a constraint typed by two",
        "package P {\n\tconstraint def A;\n\tconstraint def B;\n\tpart x { constraint c : A, B; }\n}\n",
        &["ConstraintUsage::constraintDefinition"],
    ),
    (
        "a constraint typed by one and what it specializes",
        "package P {\n\tconstraint def A;\n\tconstraint def B :> A;\n\tpart x { constraint c : A, B; constraint d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a view typed by two",
        "package P {\n\tview def A;\n\tview def B;\n\tpart x { view c : A, B; }\n}\n",
        &["ViewUsage::viewDefinition"],
    ),
    (
        "a view typed by one and what it specializes",
        "package P {\n\tview def A;\n\tview def B :> A;\n\tpart x { view c : A, B; view d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a rendering typed by two",
        "package P {\n\trendering def A;\n\trendering def B;\n\tpart x { rendering c : A, B; }\n}\n",
        &["RenderingUsage::renderingDefinition"],
    ),
    (
        "a rendering typed by one and what it specializes",
        "package P {\n\trendering def A;\n\trendering def B :> A;\n\tpart x { rendering c : A, B; rendering d :> c : A; }\n}\n",
        &[],
    ),
    (
        "a requirement typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { requirement c : A; }\n}\n",
        &["RequirementUsage::requirementDefinition"],
    ),
    (
        "a concern typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { concern c : A; }\n}\n",
        &["ConcernUsage::concernDefinition"],
    ),
    (
        "a viewpoint typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { viewpoint c : A; }\n}\n",
        &["ViewpointUsage::viewpointDefinition"],
    ),
    (
        "a constraint typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { constraint c : A; }\n}\n",
        &["ConstraintUsage::constraintDefinition"],
    ),
    (
        "a view typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { view c : A; }\n}\n",
        &["ViewUsage::viewDefinition"],
    ),
    (
        "a rendering typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { rendering c : A; }\n}\n",
        &["RenderingUsage::renderingDefinition"],
    ),
    (
        "an enumeration typed by two",
        "package P {\n\tenum def A { a; }\n\tenum def B { b; }\n\tpart x { enum c : A, B; }\n}\n",
        &["EnumerationUsage::enumerationDefinition"],
    ),
    (
        "a connection typed by a part definition",
        "package P {\n\tpart def A;\n\tpart x { part a; part b; connection c : A connect a to b; }\n}\n",
        &["ConnectionUsage::connectionDefinition"],
    ),
    (
        "a flow typed by an action definition",
        "package P {\n\taction def A;\n\tpart x { part a; part b; flow f : A from a to b; }\n}\n",
        &["FlowUsage::flowDefinition"],
    ),
    (
        "an interface between parts",
        "package P {\n\tinterface def I { end part a; end port b; }\n\tpart x { port q; interface { end c ::> q; end part d ::> q; } }\n}\n",
        &["InterfaceDefinition::interfaceEnd", "InterfaceUsage::interfaceEnd"],
    ),
    (
        "a part that a port is made of",
        "package P {\n\tport def D { part a; ref part b; port c; in item d; attribute e; }\n\tport p { part a; ref part b; port c; }\n}\n",
        &["validatePortDefinitionOwnedUsagesNotComposite", "validatePortUsageNestedUsagesNotComposite"],
    ),
    (
        "what happens in a port in order",
        "package P {\n\tport p { event occurrence a; then event occurrence b; }\n}\n",
        &[],
    ),
    (
        "a then in a parallel state",
        "package P {\n\tstate def D parallel { state a; then b; state b; }\n\tstate s parallel { state a; then b; state b; }\n}\n",
        &["validateStateDefinitionParallelSubactions", "validateStateUsageParallelSubactions"],
    ),
];

#[test]
fn a_model_the_standard_rejects_is_reported_as_rejected() {
    let library = library();
    // The library is resolved once and every model is asked against it:
    // asking costs about a millisecond, and this is the second the whole
    // file spends.
    let mut ws = Workspace::new();
    ws.load_dir(&library).expect("the library loads");
    ws.resolve_all();

    for (says, source, expected) in REJECTED {
        let file = ws.add_file("wrong.sysml", source);
        ws.resolve_files(&[file]);
        let found = ws.findings(&[file]);
        assert!(found.syntax.is_empty(), "{says}: does not parse {found:?}");
        assert!(found.names.is_empty(), "{says}: does not resolve {found:?}");

        let fired: BTreeSet<&str> = ws
            .check_rules(&[file])
            .violations
            .iter()
            .map(|violation| violation.rule)
            .collect();
        let wanted: BTreeSet<&str> = expected.iter().copied().collect();
        assert_eq!(fired, wanted, "{says}");
    }
}

/// A name declared twice in one namespace is said at each repeat, with
/// the first declaration beside it, and is certain: the text says it twice,
/// whatever the toolchain builds of it. A namespace whose members are told
/// apart only through what it inherits is said of the namespace, as before.
#[test]
fn a_name_declared_again_is_said_where_it_is_repeated() {
    let mut ws = Workspace::new();
    let file = ws.add_file(
        "twice.sysml",
        "package P {\n\
         \tpart def A;\n\
         \tpart def B;\n\
         \tpart def A;\n\
         \tpart def A;\n\
         \tattribute def B;\n\
         }\n",
    );
    ws.resolve_all();
    let checked = ws.check_rules(&[file]);
    let repeats: Vec<_> = checked
        .violations
        .iter()
        .filter(|it| it.rule == "validateNamespaceDistinguishibility")
        .collect();
    let line = |elem| {
        let (_, range) = ws.element_place(elem).unwrap();
        let text = ws.file_parse(file).syntax().text().to_string();
        sysml_syntax::line_col(&text, usize::from(range.start())).0
    };
    // the second and third `A`, each pointing back at the first; `B` is a
    // part definition and an attribute definition, neither of which is
    // the other, and is not a repeat
    let said: Vec<(usize, usize)> = repeats
        .iter()
        .map(|it| (line(it.element), line(it.also.expect("the first"))))
        .collect();
    assert_eq!(said, [(4, 2), (5, 2)], "{repeats:?}");
    for repeat in &repeats {
        assert!(repeat.certain(), "{repeat:?}");
        let detail = repeat.detail.as_deref().unwrap();
        assert!(detail.contains("`A`") && detail.contains("`P`"), "{detail}");
    }
}

/// The same question asked of the corpus, by breaking it on purpose.
///
/// Writing a wrong model by hand reaches the constraints one at a time,
/// and only the ones whose shape is already understood. The corpus is
/// many files of rich, correct SysML: change one thing in one of them and it is
/// still a model, still parses, still resolves -- and is now wrong in a
/// way somebody's editor could be wrong.
///
/// Several kinds of sweep reach them. Keyword swaps over every file
/// trip many constraints, and can find a panic: `connector ps : P
/// ([0..*] myCart, ...)` must not count the `*` of the bound as a step of
/// the name beside it. Swaps past the definition keywords reach more;
/// so does breaking one place at a time, taking whole lines out and putting
/// them in twice. Reordering neighbouring lines and breaking two places
/// at once reach little that is new. Breaking the standard library
/// rather than a model reaches a few more, next door.
///
/// Each row is one break, the file it is made in, and constraints that
/// must notice. Others may notice too -- one keyword can be wrong several
/// ways at once -- so the named ones must be among what fires rather than
/// all of it.
#[derive(Clone, Copy)]
enum Break {
    /// every occurrence of the first, written as the second
    Swap(&'static str, &'static str),
    /// only the occurrence at that index, counted from zero
    SwapNth(&'static str, &'static str, usize),
    /// one line taken out, counted from one
    Drop(usize),
    /// one line written twice
    Repeat(usize),
}

use Break::{Drop, Repeat, Swap, SwapNth};

const MUTATED: &[(&str, Break, &[&str])] = &[
    (
        "UseCaseTest.sysml",
        Swap("use case def ", "part def "),
        &["validateActorMembershipOwningType"],
    ),
    (
        "CauseAndEffectExample.sysml",
        Swap("end ", ""),
        &[
            "validateAssociationRelatedTypes",
            "validateConnectorRelatedFeatures",
        ],
    ),
    (
        "EnumerationTest.sysml",
        Swap("attribute def ", "part def "),
        &[
            "validateAttributeDefinitionFeatures",
            "validateDataTypeSpecialization",
        ],
    ),
    (
        "Vehicle Analysis Demo.sysml",
        Swap("attribute def ", "part def "),
        &["validateAttributeUsageFeatures"],
    ),
    (
        "Connectors.kerml",
        Swap("end ", ""),
        &["validateBindingConnectorIsBinary"],
    ),
    (
        "Model Library Example.sysml",
        Swap("connection def ", "part def "),
        &["validateClassSpecialization"],
    ),
    (
        "ConnectionTest.sysml",
        Swap("then ", "; //"),
        &["validateConnectorBinarySpecialization"],
    ),
    (
        "ControlNodeTest.sysml",
        Swap("action def ", "part def "),
        &["validateControlNodeOwningType"],
    ),
    (
        "Features.kerml",
        Swap("composite ", "portion "),
        &["validateFeaturePortionNotVariable"],
    ),
    (
        "Conditional Succession Example-2.sysml",
        Swap("then ", "; //"),
        &["validateIfActionUsageParameters"],
    ),
    (
        "RootPackageTest.sysml",
        Swap("private ", "public "),
        &["validateImportTopLevelVisibility"],
    ),
    (
        "Dynamics.sysml",
        Swap("calc def ", "part def "),
        &[
            "validateInvocationExpressionInstantiatedType",
            "validateParameterMembershipOwningType",
            "validateReturnParameterMembershipOwningType",
        ],
    ),
    (
        "Dynamics.sysml",
        Swap("\n\t\tin ", "\n\t\tout "),
        &["validateInvocationExpressionParameterRedefinition"],
    ),
    (
        "ActionTest.sysml",
        Swap("first ", ""),
        &["validateMergeNodeOutgoingSuccessions"],
    ),
    (
        "Vehicle Analysis Demo.sysml",
        Swap("analysis def ", "part def "),
        &["validateObjectiveMembershipOwningType"],
    ),
    (
        "A-3-8-ChangingFeatureValues.kerml",
        Swap("\n\t\tin ", "\n\t\tout "),
        &["validateRedefinitionDirectionConformance"],
    ),
    (
        "Vehicle Analysis Demo.sysml",
        Swap("requirement def ", "part def "),
        &["validateRequirementConstraintMembershipOwningType"],
    ),
    (
        "Turbojet Stage Analysis.sysml",
        Swap("calc def ", "part def "),
        &["validateResultExpressionMembershipOwningType"],
    ),
    (
        "ViewTest.sysml",
        Swap("concern def ", "part def "),
        &["validateStakeholderMembershipOwningType"],
    ),
    (
        "AssignmentTest.sysml",
        Swap("state def ", "part def "),
        &["validateStateSubactionMembershipOwningType"],
    ),
    (
        "VariabilityTest.sysml",
        Swap("variation ", ""),
        &["validateVariantMembershipOwningNamespace"],
    ),
    (
        "ViewTest.sysml",
        Swap("view def ", "part def "),
        &["validateViewRenderingMembershipOwningType"],
    ),
    (
        "CarWithShapeAndCSG.sysml",
        Swap("part def ", "action def "),
        &["validateBehaviorSpecialization"],
    ),
    (
        "A-3-7-DecisionsAndMerges.kerml",
        Swap("behavior ", "struct "),
        &["validateStructureSpecialization"],
    ),
    (
        "ProductSelection_N_ary.kerml",
        Swap("member ", ""),
        &["validateFeatureCrossFeatureSpecialization"],
    ),
    (
        "AnalysisIndividualExample.sysml",
        // an initial value where nothing may vary: `:=` makes no usage
        // variable (`deriveUsageMayTimeVary` says which are), so it is
        // the value that is reported
        Swap(" = ", " := "),
        &["validateFeatureValueIsInitial"],
    ),
    (
        "AnalysisIndividualExample.sysml",
        // `individual part :>> engine : Engine_1` of an `Engine_1` that
        // is no longer an individual. (`individual attribute def` is not
        // a break of this kind: the grammar has no such definition, and
        // it is the parser that says so.)
        Swap("individual part def ", "part def "),
        &["validateOccurrenceUsageIndividualUsage"],
    ),
    (
        "JohnIndividualExample.sysml",
        Swap("individual ", ""),
        &["validateOccurrenceUsagePortionKind"],
    ),
    (
        "StructuredControlTest.sysml",
        Swap("in ", "inout "),
        &["validateForLoopActionUsageParameters"],
    ),
    (
        "ControlNodeTest.sysml",
        Swap("join", "fork"),
        &["validateForkNodeIncomingSuccessions"],
    ),
    (
        "ActionTest.sysml",
        Swap("if ", "while "),
        &["validateWhileLoopActionUsage"],
    ),
    (
        // Both restrictions on `annotatedElement` become
        // `PartDefinition`, and every element the metadata is about is a
        // part usage. (Turning the typing into a subsetting instead --
        // `:> annotatedElement :> SysML::PartDefinition` -- breaks the
        // name rather than the model: what a feature subsets is a
        // feature, and a metadata definition is not one.)
        "Metadata Example-1.sysml",
        SwapNth("SysML::PartUsage", "SysML::PartDefinition", 0),
        &["validateMetadataFeatureAnnotatedElement"],
    ),
    (
        "Classifiers.kerml",
        // where `subclassifier C` says what it specializes as well
        Swap("\tclassifier C specializes ", "\tclassifier C conjugates "),
        &["validateSpecificationSpecificNotConjugated"],
    ),
    (
        "JohnIndividualExample.kerml",
        Swap("specializes ", "conjugates "),
        &["validateTypeAtMostOneConjugator"],
    ),
    (
        "ProductSelection_UnownedEnds.kerml",
        SwapNth("end ", "", 0),
        &["validateCrossSubsettingCrossingFeature"],
    ),
    (
        "FeatureChains.kerml",
        SwapNth("chains ", "subsets ", 1),
        &["validateFeatureChainingFeatureNotOne"],
    ),
    (
        "A-3-6-Sequences.kerml",
        Repeat(37),
        &["validateAssociationBinarySpecialization"],
    ),
    (
        "VerificationTest.sysml",
        Repeat(16),
        &["validateCaseDefinitionOnlyOneSubject"],
    ),
    (
        "10c-Fuel Economy Analysis.sysml",
        Drop(79),
        &["validateCaseDefinitionSubjectParameterPosition"],
    ),
    (
        "Trade Study Analysis Example.sysml",
        Repeat(25),
        &["validateCaseUsageOnlyOneObjective"],
    ),
    (
        "10c-Fuel Economy Analysis.sysml",
        Repeat(148),
        &["validateCaseUsageOnlyOneSubject"],
    ),
    (
        "10c-Fuel Economy Analysis.sysml",
        Drop(148),
        &["validateCaseUsageSubjectParameterPosition"],
    ),
    (
        "ExtendedOccurrences.kerml",
        Repeat(19),
        &["validateExpressionResultParameterMembership"],
    ),
    (
        "SysML v2 Spec Annex A SimpleVehicleModel.sysml",
        Drop(817),
        &["validateFlowPayloadFeature"],
    ),
    (
        // `then done;` twice: the join has two successions out of it
        "Fork Join Example.sysml",
        Repeat(39),
        &["validateJoinNodeOutgoingSuccessions"],
    ),
    (
        "ViewTest.sysml",
        Drop(10),
        &["validateRequirementDefinitionSubjectParameterPosition"],
    ),
    (
        "VehicleRequirementDerivation.sysml",
        Repeat(31),
        &["validateRequirementUsageOnlyOneSubject"],
    ),
    (
        "Viewpoint Example.sysml",
        Drop(22),
        &["validateRequirementUsageSubjectParameterPosition"],
    ),
];

impl Break {
    /// The model this break makes of that text, or nothing where the
    /// text does not have what it breaks -- which is a corpus that has
    /// moved under the test, and is reported as such.
    fn made_of(self, text: &str) -> Option<String> {
        match self {
            Swap(from, to) => text.contains(from).then(|| text.replace(from, to)),
            SwapNth(from, to, nth) => {
                let mut at = 0;
                for _ in 0..nth {
                    at += text[at..].find(from)? + from.len();
                }
                let found = at + text[at..].find(from)?;
                Some(format!(
                    "{}{to}{}",
                    &text[..found],
                    &text[found + from.len()..]
                ))
            }
            Drop(line) => {
                let mut lines: Vec<&str> = text.lines().collect();
                (line <= lines.len()).then(|| {
                    lines.remove(line - 1);
                    lines.join("\n")
                })
            }
            Repeat(line) => {
                let mut lines: Vec<&str> = text.lines().collect();
                (line <= lines.len()).then(|| {
                    lines.insert(line - 1, lines[line - 1]);
                    lines.join("\n")
                })
            }
        }
    }
}

#[test]
fn a_corpus_file_broken_on_purpose_is_reported_as_broken() {
    // the library is `sysml-stdlib`'s and the examples are the
    // release's, so each is asked for where it lives
    let library = library();
    let Some(root) = vendor() else { return };
    let mut corpus = sysml_semantics::model_files(&root.join("sysml/src"));
    corpus.extend(sysml_semantics::model_files(&root.join("kerml/src")));

    let mut base = Workspace::new();
    base.load_dir(&library).expect("the library loads");
    base.resolve_all();
    let named = |kerml: bool| {
        if kerml {
            "mutated.kerml"
        } else {
            "mutated.sysml"
        }
    };

    for (name, broken, expected) in MUTATED {
        let path = corpus
            .iter()
            .find(|it| it.file_name().is_some_and(|it| it == *name))
            .unwrap_or_else(|| panic!("{name} is in the corpus"));
        let text = std::fs::read_to_string(path).expect("the corpus reads");
        let mutated = broken
            .made_of(&text)
            .unwrap_or_else(|| panic!("{name} no longer has what this breaks"));

        // one break at a time, each against a library that was resolved
        // once: cloning it costs a tenth of what loading it does
        let mut ws = base.clone();
        let kerml = path.extension().is_some_and(|it| it == "kerml");
        let file = ws.add_file(named(kerml), &mutated);
        ws.resolve_files(&[file]);
        let found = ws.findings(&[file]);
        assert!(found.syntax.is_empty(), "{name}: does not parse");
        // A corpus file may be one of several a model is spread over,
        // and the names its neighbours declare are not here -- `import
        // Atoms::*;` names a package another file in the same directory
        // declares. So what counts is that breaking the file leaves
        // nothing unresolved that the file did not already leave
        // unresolved standing on its own, which is only worth the
        // second resolve when there is something to explain.
        if !found.names.is_empty() {
            let mut whole = base.clone();
            let unbroken = whole.add_file(named(kerml), &text);
            whole.resolve_files(&[unbroken]);
            let already: BTreeSet<String> = whole
                .findings(&[unbroken])
                .names
                .into_iter()
                .map(|it| it.what)
                .collect();
            for missing in &found.names {
                assert!(
                    already.contains(&missing.what),
                    "{name}: does not resolve {missing:?}"
                );
            }
        }

        let fired: BTreeSet<&str> = ws
            .check_rules(&[file])
            .violations
            .iter()
            .map(|violation| violation.rule)
            .collect();
        for rule in *expected {
            assert!(fired.contains(rule), "{name}: {fired:?}");
        }
    }
}

/// And the same of the standard library, which is the only way to reach
/// some of them.
///
/// `validatePartUsagePartDefinition` asks that at least one of a part's
/// definitions be a `PartDefinition`, and no model of its own can fail it:
/// `deriveFeatureType` says the types of a feature are those of its
/// typings *and of its subsettings*, so the implicit `Parts::parts` always
/// brings `Parts::Part` in. Make `Parts::Part` an item definition and the
/// constraint fires at once.
///
/// A break here means loading the library again with one file changed, so
/// these cost about a second each. There are four.
const LIBRARY_BROKEN: &[(&str, Break, &[&str])] = &[
    (
        "Parts.sysml",
        Swap("part def ", "item def "),
        &["validatePartUsagePartDefinition"],
    ),
    (
        "Occurrences.kerml",
        Repeat(941),
        &["validateFeatureCrossFeatureType"],
    ),
    (
        "FeatureReferencingPerformances.kerml",
        Swap("nonunique ", ""),
        &["validateSubsettingUniquenessConformance"],
    ),
];

#[test]
fn a_library_broken_on_purpose_is_reported_as_broken() {
    let library = library();
    let files = sysml_semantics::model_files(&library);

    for (name, broken, expected) in LIBRARY_BROKEN {
        let target = files
            .iter()
            .find(|it| it.file_name().is_some_and(|it| it == *name))
            .unwrap_or_else(|| panic!("{name} is in the library"));
        let mutated = broken
            .made_of(&std::fs::read_to_string(target).expect("the library reads"))
            .unwrap_or_else(|| panic!("{name} no longer has what this breaks"));

        // the whole library, with that one file saying something else
        let mut ws = Workspace::new();
        let mut which = 0;
        for path in &files {
            let text = match path == target {
                true => mutated.clone(),
                false => std::fs::read_to_string(path).expect("the library reads"),
            };
            let file = ws.add_file(path.to_string_lossy(), &text);
            if path == target {
                which = file;
            }
        }
        ws.resolve_all();
        let found = ws.findings(&[which]);
        assert!(found.syntax.is_empty(), "{name}: does not parse");
        assert!(found.names.is_empty(), "{name}: does not resolve {found:?}");

        let fired: BTreeSet<&str> = ws
            .check_rules(&[which])
            .violations
            .iter()
            .map(|violation| violation.rule)
            .collect();
        for rule in *expected {
            assert!(fired.contains(rule), "{name}: {fired:?}");
        }
    }
}
